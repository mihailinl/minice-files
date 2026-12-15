//! Kind detection: the extension first (shared-mime-info's globs2 when installed, else a built-in table),
//! then content magic (`infer`) for files without a known extension. Runs on the lister thread.
use crate::lang::{tr, trf, trk};
use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Folder,
    Text,
    Image,
    Video,
    Audio,
    Archive,
    Code,
    Pdf,
    Executable,
    Disk,
    Document,
    Font,
    Generic,
}

impl Kind {
    /// The "Kind" column text, e.g. "PNG image", "Folder", "Rust source".
    pub fn label_for(&self, name: &str, is_dir: bool) -> String {
        if is_dir {
            return tr("Folder").into();
        }
        let ext = ext_of(name).map(|e| e.to_ascii_uppercase());
        let e = ext.as_deref().unwrap_or("");
        if is_3d_model(e) {
            return trf("{e} model", &[("e", e)]);
        }
        if e == "DESKTOP" {
            return tr("App launcher").into();
        }
        match self {
            Kind::Folder => tr("Folder").into(),
            Kind::Image => with_ext(trk!("{e} image"), e),
            Kind::Video => with_ext(trk!("{e} video"), e),
            Kind::Audio => with_ext(trk!("{e} audio"), e),
            Kind::Archive => match e {
                "7Z" => tr("7-Zip archive").into(),
                "GZ" | "TGZ" => tr("Gzip archive").into(),
                "ZST" => tr("Zstandard archive").into(),
                "DEB" => tr("Debian package").into(),
                "APK" => tr("Android app").into(),
                _ => with_ext(trk!("{e} archive"), e),
            },
            Kind::Pdf => tr("PDF document").into(),
            Kind::Executable => tr("Executable").into(),
            Kind::Disk => tr("Disk image").into(),
            Kind::Font => tr("Font").into(),
            Kind::Document => with_ext(trk!("{e} document"), e),
            Kind::Text => match e {
                "MD" => tr("Markdown").into(),
                "" | "TXT" => tr("Plain text").into(),
                "LOG" => tr("Log file").into(),
                "CSV" => tr("CSV table").into(),
                _ => trf("{e} text", &[("e", e)]),
            },
            Kind::Code => code_label(e),
            Kind::Generic => {
                if e.is_empty() {
                    tr("Document").into()
                } else {
                    trf("{e} file", &[("e", e)])
                }
            }
        }
    }
}

/// A kind named by its extension, `key` like "{e} image": without an extension just the word ("image"; Russian's
/// "{e}-изображение" loses its hyphen too).
fn with_ext(key: &'static str, e: &str) -> String {
    trf(key, &[("e", e)]).trim().trim_start_matches('-').to_string()
}

/// 3D model formats (by upper-case extension), whatever their content looks like to the mime database.
pub fn is_3d_model(ext_upper: &str) -> bool {
    matches!(ext_upper, "VRM" | "GLB" | "GLTF" | "OBJ" | "FBX" | "BLEND" | "STL" | "3MF")
}

fn code_label(e: &str) -> String {
    match e {
        "RS" => tr("Rust source").into(),
        "PY" => tr("Python script").into(),
        "JS" | "MJS" => tr("JavaScript").into(),
        "TS" => tr("TypeScript").into(),
        "C" | "H" => tr("C source").into(),
        "CPP" | "CC" | "HPP" => tr("C++ source").into(),
        "SH" | "BASH" | "FISH" => tr("Shell script").into(),
        "TOML" | "YAML" | "YML" | "JSON" | "INI" | "CONF" => trf("{e} config", &[("e", e)]),
        "HTML" | "HTM" => tr("HTML page").into(),
        "CSS" => tr("Stylesheet").into(),
        _ => trf("{e} source", &[("e", e)]),
    }
}

pub fn ext_of(name: &str) -> Option<&str> {
    let body = name.strip_prefix('.').unwrap_or(name);
    let i = body.rfind('.')?;
    let e = &body[i + 1..];
    (!e.is_empty() && e.len() <= 10).then_some(e)
}

fn builtin(ext: &str) -> Option<Kind> {
    Some(match ext {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "tif" | "tiff" | "heic" | "avif" | "ico" | "xcf" | "psd" | "kra" | "raw" | "cr2" | "nef" | "jxl" => Kind::Image,
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "wmv" | "flv" | "mpg" | "mpeg" | "ts" | "3gp" => Kind::Video,
        "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" | "aac" | "wma" | "aiff" | "mid" | "midi" => Kind::Audio,
        "zip" | "tar" | "gz" | "tgz" | "xz" | "bz2" | "zst" | "7z" | "rar" | "deb" | "rpm" | "pkg" | "jar" | "apk" | "lz4" | "lzma" | "cab" => Kind::Archive,
        "pdf" => Kind::Pdf,
        "iso" | "img" | "qcow2" | "vdi" | "vmdk" | "dmg" | "ext4" | "raw-img" => Kind::Disk,
        "txt" | "md" | "log" | "csv" | "tsv" | "nfo" | "rst" | "org" | "tex" => Kind::Text,
        "rs" | "py" | "js" | "mjs" | "c" | "h" | "cpp" | "cc" | "hpp" | "go" | "java" | "kt" | "swift" | "rb" | "php" | "lua" | "sh" | "bash" | "fish" | "zsh" | "toml" | "yaml" | "yml"
        | "json" | "xml" | "html" | "htm" | "css" | "scss" | "sql" | "ini" | "conf" | "cfg" | "nix" | "zig" | "hs" | "ml" | "ex" | "exs" | "cs" | "dart" | "vue" | "tsx" | "jsx"
        | "mk" | "cmake" | "gradle" | "lock" | "diff" | "patch" | "glsl" | "wgsl" => Kind::Code,
        "doc" | "docx" | "odt" | "rtf" | "xls" | "xlsx" | "ods" | "ppt" | "pptx" | "odp" | "pages" | "numbers" | "key" | "epub" | "djvu" => Kind::Document,
        "ttf" | "otf" | "woff" | "woff2" | "ttc" => Kind::Font,
        "appimage" | "exe" | "msi" | "run" | "bin" | "flatpakref" => Kind::Executable,
        _ => return None,
    })
}

fn from_mime(m: &str) -> Kind {
    let (top, sub) = m.split_once('/').unwrap_or((m, ""));
    match top {
        "image" => Kind::Image,
        "video" => Kind::Video,
        "audio" => Kind::Audio,
        "font" => Kind::Font,
        "text" => {
            if sub == "plain" || sub == "markdown" || sub == "csv" {
                Kind::Text
            } else {
                Kind::Code
            }
        }
        _ => match sub {
            "pdf" => Kind::Pdf,
            "zip" | "gzip" | "x-tar" | "x-xz" | "x-bzip2" | "zstd" | "x-7z-compressed" | "vnd.rar" | "x-rar" | "vnd.debian.binary-package" | "x-rpm" | "java-archive" | "x-compressed-tar" | "vnd.android.package-archive" => Kind::Archive,
            "x-executable" | "x-sharedlib" | "x-pie-executable" | "vnd.appimage" | "x-msdownload" => Kind::Executable,
            "x-iso9660-image" | "x-cd-image" | "x-raw-disk-image" | "x-qemu-disk" => Kind::Disk,
            s if s.starts_with("vnd.oasis") || s.starts_with("vnd.openxmlformats") || s == "msword" || s == "rtf" || s == "epub+zip" => Kind::Document,
            "json" | "xml" | "javascript" | "x-shellscript" | "toml" | "x-yaml" | "sql" => Kind::Code,
            _ => Kind::Generic,
        },
    }
}

/// `*.ext` patterns from shared-mime-info's globs2 (lowercase ext → kind), loaded once.
fn globs() -> &'static HashMap<String, Kind> {
    static G: OnceLock<HashMap<String, Kind>> = OnceLock::new();
    G.get_or_init(|| {
        let mut m = HashMap::new();
        let dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
        for d in dirs.split(':').rev() {
            let Ok(s) = std::fs::read_to_string(Path::new(d).join("mime/globs2")) else { continue };
            for line in s.lines() {
                // weight:mime:glob[:flags]
                let mut it = line.split(':');
                let (Some(_w), Some(mime), Some(glob)) = (it.next(), it.next(), it.next()) else { continue };
                if let Some(ext) = glob.strip_prefix("*.") {
                    if !ext.contains(['*', '?', '[']) {
                        m.entry(ext.to_ascii_lowercase()).or_insert_with(|| from_mime(mime));
                    }
                }
            }
        }
        m
    })
}

/// Kind from the name alone (cheap).
pub fn from_name(name: &str) -> Option<Kind> {
    let ext = ext_of(name)?.to_ascii_lowercase();
    builtin(&ext).or_else(|| globs().get(&ext).copied().filter(|k| *k != Kind::Generic))
}

/// Kind from the first bytes of a file (for names without a known extension).
pub fn sniff(path: &Path) -> Option<Kind> {
    use std::io::Read;
    let mut buf = [0u8; 512];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut buf)).ok()?;
    let b = &buf[..n];
    if n == 0 {
        return None;
    }
    if let Some(t) = infer::get(b) {
        return Some(from_mime(t.mime_type()));
    }
    if b.starts_with(b"#!") {
        return Some(Kind::Code);
    }
    if std::str::from_utf8(b).is_ok() || b.iter().all(|&c| c >= 0x09 && c != 0x7f) {
        return Some(Kind::Text);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::testutil::tempdir;

    #[test]
    fn kinds_in_russian() {
        minice_glass::i18n::scoped(minice_glass::i18n::Lang::Ru, || {
            assert_eq!(Kind::Image.label_for("a.png", false), "PNG-изображение");
            assert_eq!(Kind::Folder.label_for("x", true), "Папка");
            assert_eq!(Kind::Image.label_for("noext", false), "изображение", "no extension: no hyphen, like English \"image\"");
            assert_eq!(Kind::Code.label_for("main.rs", false), "Исходный код Rust");
        });
    }

    #[test]
    fn names() {
        assert_eq!(from_name("a.PNG"), Some(Kind::Image));
        assert_eq!(from_name("main.rs"), Some(Kind::Code));
        assert_eq!(from_name("x.tar.gz"), Some(Kind::Archive));
        assert_eq!(from_name("README"), None);
        assert_eq!(Kind::Image.label_for("a.png", false), "PNG image");
        assert_eq!(Kind::Code.label_for("a.rs", false), "Rust source");
        assert_eq!(Kind::Folder.label_for("x", true), "Folder");
        assert_eq!(Kind::Archive.label_for("F-Droid.apk", false), "Android app");
        assert_eq!(from_mime("application/vnd.android.package-archive"), Kind::Archive);
    }

    #[test]
    fn magic() {
        let d = tempdir("kind");
        std::fs::write(d.join("png"), b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap();
        std::fs::write(d.join("script"), b"#!/bin/sh\necho hi\n").unwrap();
        std::fs::write(d.join("notes"), b"just some text\n").unwrap();
        std::fs::write(d.join("pdf"), b"%PDF-1.7\n").unwrap();
        assert_eq!(sniff(&d.join("png")), Some(Kind::Image));
        assert_eq!(sniff(&d.join("script")), Some(Kind::Code));
        assert_eq!(sniff(&d.join("notes")), Some(Kind::Text));
        assert_eq!(sniff(&d.join("pdf")), Some(Kind::Pdf));
        std::fs::remove_dir_all(d).unwrap();
    }
}
