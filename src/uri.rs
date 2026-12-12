//! `file://` URIs and local paths, byte-exact both ways (a non-UTF-8 name survives the round trip). One place for drag
//! and drop, the clipboard, thumbnails (whose cache key is this URI), FileManager1, the command line and the file
//! chooser portal.
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC};
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

/// Everything but unreserved characters and `/` is escaped (what GLib and the thumbnail spec produce).
const URI_SET: &AsciiSet = &NON_ALPHANUMERIC.remove(b'/').remove(b'-').remove(b'_').remove(b'.').remove(b'~');

/// The `file://` URI of a path, from its raw bytes.
pub fn from_path(path: &Path) -> String {
    format!("file://{}", percent_encoding::percent_encode(path.as_os_str().as_bytes(), URI_SET))
}

/// The local path of a `file://` URI (empty host or `localhost` only); anything else is `None`.
pub fn to_path(u: &str) -> Option<PathBuf> {
    let rest = u.trim().strip_prefix("file://")?;
    let path = if rest.starts_with('/') { rest } else { rest.strip_prefix("localhost")? };
    Some(PathBuf::from(OsString::from_vec(percent_encoding::percent_decode_str(path).collect())))
}

/// A URI as plain text for the clipboard's text flavour: a `file://` URI's path (lossy UTF-8), anything else as is.
pub fn to_text(u: &str) -> String {
    match u.strip_prefix("file://") {
        Some(p) => String::from_utf8_lossy(&percent_encoding::percent_decode_str(p).collect::<Vec<u8>>()).into_owned(),
        None => u.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_uris_round_trip() {
        assert_eq!(to_path("file:///home/u/My%20File.txt"), Some(PathBuf::from("/home/u/My File.txt")));
        assert_eq!(to_path("file://localhost/etc/x"), Some(PathBuf::from("/etc/x")));
        assert_eq!(to_path("file://otherhost/etc/x"), None);
        assert_eq!(to_path("https://example.com/a"), None);
        assert_eq!(from_path(Path::new("/home/u/My Pics/a#1.png")), "file:///home/u/My%20Pics/a%231.png");
        let p = PathBuf::from("/tmp/a b#c");
        assert_eq!(to_path(&from_path(&p)), Some(p));
        let raw = PathBuf::from(OsString::from_vec(b"/tmp/caf\xe9.txt".to_vec()));
        assert_eq!(from_path(&raw), "file:///tmp/caf%E9.txt");
        assert_eq!(to_path(&from_path(&raw)), Some(raw));
    }

    #[test]
    fn text_of_a_uri() {
        assert_eq!(to_text("file:///a%20b/c"), "/a b/c");
        assert_eq!(to_text("https://x.org/%20"), "https://x.org/%20");
        // a bad escape stays as it is
        assert_eq!(to_text("file:///a%zzb"), "/a%zzb");
    }
}
