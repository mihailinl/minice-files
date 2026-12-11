//! The information panel's data (handoff §4): what is selected, or the shown folder. Read on a worker thread: item
//! count, image size and a picture, the first lines of a text file, the git branch and changed count of a repository.
use crate::kind::Kind;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The preview area is 250 x 168 logical px; pictures are made at twice that for HiDPI screens.
pub const PREVIEW_W: u32 = 500;
pub const PREVIEW_H: u32 = 336;
const TEXT_LINES: usize = 12;
const TEXT_COLS: usize = 64;

#[derive(Clone, Debug)]
pub enum Preview {
    /// the big tile
    Tile,
    Text(Vec<String>),
    /// RGBA, PREVIEW_W x PREVIEW_H, cropped to fill
    Image(iced::advanced::image::Handle),
}

#[derive(Clone, Debug)]
pub struct Info {
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: Option<u64>,
    pub items: Option<usize>,
    pub dims: Option<(u32, u32)>,
    pub mtime: i64,
    /// branch, changed files
    pub git: Option<(String, usize)>,
    pub preview: Preview,
}

/// Read everything the panel shows about `path` (blocking: call on a worker).
pub fn load(path: &Path, kind: Kind) -> Info {
    let md = std::fs::metadata(path).ok();
    let is_dir = md.as_ref().map(|m| m.is_dir()).unwrap_or(false);
    let mtime = md.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
    let mut info = Info { path: path.to_path_buf(), is_dir, size: None, items: None, dims: None, mtime, git: None, preview: Preview::Tile };
    if is_dir {
        // what the folder shows: hidden entries do not count
        info.items = std::fs::read_dir(path).ok().map(|r| r.take(1_000_000).flatten().filter(|e| !e.file_name().as_encoded_bytes().starts_with(b".")).count());
        info.git = git_info(path);
        return info;
    }
    info.size = md.as_ref().map(|m| m.len());
    let size = info.size.unwrap_or(0);
    match kind {
        Kind::Image if size < 96 << 20 => {
            if let Ok(img) = image::open(path) {
                info.dims = Some((img.width(), img.height()));
                let rgba = img.resize_to_fill(PREVIEW_W, PREVIEW_H, image::imageops::FilterType::Triangle).to_rgba8();
                info.preview = Preview::Image(iced::advanced::image::Handle::from_rgba(PREVIEW_W, PREVIEW_H, rgba.into_raw()));
            } else {
                info.dims = image::image_dimensions(path).ok();
            }
        }
        Kind::Text | Kind::Code | Kind::Generic if size < 8 << 20 => {
            if let Some(lines) = text_head(path) {
                info.preview = Preview::Text(lines);
            }
        }
        _ => {}
    }
    info
}

/// The first lines of a text file (tabs as four spaces, long lines cut), or None for binary content.
pub fn text_head(path: &Path) -> Option<Vec<String>> {
    let mut buf = vec![0u8; 8192];
    let n = std::fs::File::open(path).ok()?.read(&mut buf).ok()?;
    buf.truncate(n);
    text_lines(&buf)
}

pub fn text_lines(buf: &[u8]) -> Option<Vec<String>> {
    if buf.contains(&0) {
        return None;
    }
    // a cut multi-byte character at the end is fine; invalid UTF-8 elsewhere means it is not text
    let s = match std::str::from_utf8(buf) {
        Ok(s) => s,
        Err(e) if buf.len() - e.valid_up_to() < 4 => std::str::from_utf8(&buf[..e.valid_up_to()]).ok()?,
        Err(_) => return None,
    };
    Some(s.lines().take(TEXT_LINES).map(|l| l.replace('\t', "    ").chars().take(TEXT_COLS).collect()).collect())
}

/// Branch (or short commit when detached) and the number of changed files, for a repository root.
pub fn git_info(dir: &Path) -> Option<(String, usize)> {
    let head = std::fs::read_to_string(dir.join(".git/HEAD")).ok()?;
    let branch = branch_of(&head)?;
    Some((branch, git_changed(dir).unwrap_or(0)))
}

pub fn branch_of(head: &str) -> Option<String> {
    let head = head.trim();
    if let Some(r) = head.strip_prefix("ref: ") {
        return Some(r.trim_start_matches("refs/heads/").to_string());
    }
    (head.len() >= 7 && head.chars().all(|c| c.is_ascii_hexdigit())).then(|| head[..7].to_string())
}

/// `git status --porcelain` line count, given up after two seconds (a huge repository must not hold the panel).
fn git_changed(dir: &Path) -> Option<usize> {
    let mut child = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["status", "--porcelain", "--untracked-files=normal"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    let t0 = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                let s = reader.join().ok()?;
                return st.success().then(|| s.lines().filter(|l| !l.is_empty()).count());
            }
            Ok(None) if t0.elapsed() < Duration::from_secs(2) => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// A path for people: `~/Projects/astra` under home.
pub fn tilde(p: &Path, home: &Path) -> String {
    match p.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_and_binary() {
        assert_eq!(text_lines(b"[workspace]\n\tresolver = \"2\"\n").unwrap(), vec!["[workspace]".to_string(), "    resolver = \"2\"".to_string()]);
        assert!(text_lines(b"\x7fELF\x00\x01").is_none());
        // a multi-byte character cut by the 8 KiB read is still text
        let mut b = "ok \u{00e9}".as_bytes().to_vec();
        b.pop();
        assert_eq!(text_lines(&b).unwrap(), vec!["ok ".to_string()]);
        assert!(text_lines(&[0xff, 0xfe, b'a', b'b', b'c', b'd', b'e']).is_none());
        let long = "x".repeat(200);
        assert_eq!(text_lines(long.as_bytes()).unwrap()[0].len(), TEXT_COLS);
    }

    #[test]
    fn branches() {
        assert_eq!(branch_of("ref: refs/heads/main\n").as_deref(), Some("main"));
        assert_eq!(branch_of("ref: refs/heads/feat/x").as_deref(), Some("feat/x"));
        assert_eq!(branch_of("0123456789abcdef0123").as_deref(), Some("0123456"));
        assert_eq!(branch_of("garbage"), None);
    }

    #[test]
    fn tildes() {
        let h = Path::new("/home/u");
        assert_eq!(tilde(Path::new("/home/u/Projects/astra"), h), "~/Projects/astra");
        assert_eq!(tilde(h, h), "~");
        assert_eq!(tilde(Path::new("/mnt/x"), h), "/mnt/x");
    }

    #[test]
    fn folder_info_counts_items_and_reads_git() {
        let d = crate::ops::testutil::tempdir("info");
        std::fs::create_dir_all(d.join(".git")).unwrap();
        std::fs::write(d.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(d.join("a.txt"), "hello\nworld\n").unwrap();
        let i = load(&d, Kind::Folder);
        assert!(i.is_dir);
        assert_eq!(i.items, Some(1), "hidden entries (.git) do not count");
        assert_eq!(i.git.as_ref().map(|g| g.0.as_str()), Some("main"));
        let f = load(&d.join("a.txt"), Kind::Text);
        assert_eq!(f.size, Some(12));
        assert!(matches!(&f.preview, Preview::Text(l) if l == &vec!["hello".to_string(), "world".to_string()]));
        std::fs::remove_dir_all(d).unwrap();
    }
}
