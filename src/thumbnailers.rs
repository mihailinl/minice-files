//! Thumbnails made by other programs, the way GNOME and KDE's GTK side do it: the freedesktop thumbnailer files
//! (`$XDG_DATA_DIRS/thumbnailers/*.thumbnailer`: a MIME type list and an `Exec` line, e.g. ffmpegthumbnailer for
//! videos and audio covers, glycin for AVIF/HEIF/SVG, which runs its decoders in a sandbox, gsf for office files), and
//! poppler's `pdftoppm` for PDFs when no thumbnailer claims them. The MIME type comes from the file name through
//! shared-mime-info's `globs2`.
//!
//! Runs on the thumbnail workers only (low CPU and I/O priority, which the child inherits). A thumbnailer gets
//! argv, never a shell, a fresh output path, no stdin, and 15 s before it is killed.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq)]
pub struct Thumbnailer {
    pub mimes: Vec<String>,
    pub exec: String,
}

/// The `.thumbnailer` file's `[Thumbnailer Entry]`, or `None` when its `TryExec` program is not installed.
pub fn parse_thumbnailer(text: &str, have: impl Fn(&str) -> bool) -> Option<Thumbnailer> {
    let (mut exec, mut try_exec, mut mimes, mut in_entry) = (None, None, Vec::new(), false);
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Thumbnailer Entry]";
            continue;
        }
        let Some((k, v)) = line.split_once('=').filter(|_| in_entry) else { continue };
        match k.trim() {
            "Exec" => exec = Some(v.trim().to_owned()),
            "TryExec" => try_exec = Some(v.trim().to_owned()),
            "MimeType" => mimes = v.split(';').map(|m| m.trim().to_ascii_lowercase()).filter(|m| !m.is_empty()).collect(),
            _ => {}
        }
    }
    let exec = exec?;
    let program = try_exec.unwrap_or_else(|| exec.split_whitespace().next().unwrap_or_default().to_owned());
    (!mimes.is_empty() && have(&program)).then_some(Thumbnailer { mimes, exec })
}

/// Whether `program` (a path or a name on `$PATH`) is an executable file.
fn installed(program: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let exe = |p: &Path| std::fs::metadata(p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false);
    if program.contains('/') {
        return exe(Path::new(program));
    }
    std::env::var_os("PATH").map(|p| std::env::split_paths(&p).any(|d| exe(&d.join(program)))).unwrap_or(false)
}

fn data_dirs() -> Vec<PathBuf> {
    minice_glass::icons::data_dirs()
}

/// Every installed thumbnailer, the user's first (read once).
pub fn all() -> &'static [Thumbnailer] {
    static T: OnceLock<Vec<Thumbnailer>> = OnceLock::new();
    T.get_or_init(|| {
        let mut out = Vec::new();
        for d in data_dirs() {
            let Ok(rd) = std::fs::read_dir(d.join("thumbnailers")) else { continue };
            let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "thumbnailer")).collect();
            files.sort();
            for f in files {
                if let Some(t) = std::fs::read_to_string(&f).ok().and_then(|s| parse_thumbnailer(&s, installed)) {
                    out.push(t);
                }
            }
        }
        out
    })
}

pub fn for_mime<'a>(list: &'a [Thumbnailer], mime: &str) -> Option<&'a Thumbnailer> {
    list.iter().find(|t| t.mimes.iter().any(|m| m == mime))
}

/// `*.ext` globs of shared-mime-info's `globs2` (`weight:type:glob`), lowercased extension -> type, the highest
/// weight winning.
pub fn parse_globs2(text: &str) -> HashMap<String, String> {
    let mut best: HashMap<String, (u32, String)> = HashMap::new();
    for line in text.lines() {
        if line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(4, ':');
        let (Some(w), Some(mime), Some(glob)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let Some(ext) = glob.strip_prefix("*.") else { continue };
        if ext.contains(['*', '?', '[']) {
            continue;
        }
        let w = w.parse::<u32>().unwrap_or(50);
        let e = best.entry(ext.to_ascii_lowercase()).or_insert((0, String::new()));
        if w > e.0 {
            *e = (w, mime.to_owned());
        }
    }
    best.into_iter().map(|(k, (_, m))| (k, m)).collect()
}

/// The MIME type of a file name by its extension (`photo.AVIF` -> `image/avif`).
pub fn mime_for(name: &str) -> Option<&'static str> {
    static G: OnceLock<HashMap<String, String>> = OnceLock::new();
    let globs = G.get_or_init(|| {
        let mut m = HashMap::new();
        for d in data_dirs().into_iter().rev() {
            if let Ok(t) = std::fs::read_to_string(d.join("mime/globs2")) {
                m.extend(parse_globs2(&t));
            }
        }
        m
    });
    let ext = crate::kind::ext_of(name)?.to_ascii_lowercase();
    globs.get(&ext).map(String::as_str)
}

/// The argv for an `Exec` line: `%i` input path, `%u` input URI, `%o` output path, `%s` size, `%%` a percent sign.
/// Words are split on spaces (thumbnailer lines have no quoting in practice); a word that is one field code becomes
/// exactly that argument, so a path with spaces stays one argument.
pub fn argv(exec: &str, input: &Path, uri: &str, output: &Path, size: u32) -> Vec<std::ffi::OsString> {
    exec.split_whitespace()
        .map(|w| match w {
            "%i" => input.as_os_str().to_owned(),
            "%o" => output.as_os_str().to_owned(),
            "%u" => uri.into(),
            "%s" => size.to_string().into(),
            w => w.replace("%%", "%").into(),
        })
        .collect()
}

fn run(argv: &[std::ffi::OsString]) -> bool {
    run_for(argv, TIMEOUT)
}

/// Run `argv` with no stdin or output, killed after `timeout`. True when it exited 0 in time.
fn run_for(argv: &[std::ffi::OsString], timeout: Duration) -> bool {
    let Some((prog, args)) = argv.split_first() else { return false };
    let Ok(mut child) = Command::new(prog).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
    let t0 = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return st.success(),
            Ok(None) if t0.elapsed() < timeout => std::thread::sleep(Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// A PNG of `input` at most `size` px from a thumbnailer for its type (or `pdftoppm` for a PDF), written to `out`.
pub fn make(input: &Path, uri: &str, out: &Path, size: u32) -> bool {
    let name = input.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mime = mime_for(&name);
    if let Some(t) = mime.and_then(|m| for_mime(all(), m)) {
        return run(&argv(&t.exec, input, uri, out, size)) && out.is_file();
    }
    if mime == Some("application/pdf") && installed("pdftoppm") {
        // pdftoppm adds ".png" to the prefix it is given
        let prefix = out.with_extension("");
        let mut a: Vec<std::ffi::OsString> = ["pdftoppm", "-png", "-f", "1", "-l", "1", "-singlefile", "-scale-to"].map(Into::into).to_vec();
        a.push(size.to_string().into());
        a.push(input.as_os_str().to_owned());
        a.push(prefix.as_os_str().to_owned());
        return run(&a) && out.is_file();
    }
    false
}

/// Whether any way to make a thumbnail exists for this file name (so a miss is worth a fail marker).
pub fn can_make(name: &str) -> bool {
    match mime_for(name) {
        Some(m) => for_mime(all(), m).is_some() || (m == "application/pdf" && installed("pdftoppm")),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_thumbnailer_files() {
        let text = "[Thumbnailer Entry]\nTryExec=ffmpegthumbnailer\nExec=ffmpegthumbnailer -i %i -o %o -s %s -f\nMimeType=video/mp4;video/Matroska;\n";
        let t = parse_thumbnailer(text, |p| p == "ffmpegthumbnailer").unwrap();
        assert_eq!(t.mimes, ["video/mp4", "video/matroska"]);
        assert!(parse_thumbnailer(text, |_| false).is_none(), "TryExec missing: skipped");
        // without TryExec the Exec program is checked
        let t = parse_thumbnailer("[Thumbnailer Entry]\nExec=/usr/bin/glycin-thumbnailer --input %u --output %o --size %s\nMimeType=image/avif;\n", |p| p == "/usr/bin/glycin-thumbnailer");
        assert!(t.is_some());
        assert!(parse_thumbnailer("[Other]\nExec=x\nMimeType=a/b;\n", |_| true).is_none());
    }

    #[test]
    fn argv_substitutes_field_codes_as_whole_arguments() {
        let a = argv("glycin --input %u --output %o --size %s --pct 100%%", Path::new("/m y/p.avif"), "file:///m%20y/p.avif", Path::new("/c/o.png"), 128);
        let a: Vec<String> = a.into_iter().map(|s| s.into_string().unwrap()).collect();
        assert_eq!(a, ["glycin", "--input", "file:///m%20y/p.avif", "--output", "/c/o.png", "--size", "128", "--pct", "100%"]);
        let b = argv("t -i %i -o %o", Path::new("/a b/c.mp4"), "", Path::new("/o"), 1);
        assert_eq!(b[2], std::ffi::OsString::from("/a b/c.mp4"), "a path with a space is one argument");
    }

    #[test]
    fn globs2_by_extension_highest_weight() {
        let g = parse_globs2("# comment\n50:image/avif:*.avif\n50:application/pdf:*.pdf\n40:text/x-weird:*.pdf\n50:text/x-makefile:makefile\n50:a/b:*.[ch]\n");
        assert_eq!(g.get("avif").map(String::as_str), Some("image/avif"));
        assert_eq!(g.get("pdf").map(String::as_str), Some("application/pdf"));
        assert!(!g.contains_key("makefile") && !g.contains_key("[ch]"));
    }

    #[test]
    fn a_hung_thumbnailer_is_killed_and_a_failing_one_is_false() {
        let t0 = Instant::now();
        assert!(!run_for(&["sleep".into(), "5".into()], Duration::from_millis(200)));
        assert!(t0.elapsed() < Duration::from_secs(2), "killed at the timeout");
        assert!(!run(&["false".into()]));
        assert!(run(&["true".into()]));
        assert!(!run(&["/nonexistent/thumbnailer".into()]));
    }
}
