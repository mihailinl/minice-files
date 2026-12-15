//! Names for "Keep both", duplicates and new folders, and rename validation.
use crate::lang::{tr, trf};
use std::path::{Path, PathBuf};

/// Split "photo.tar.gz" into ("photo", ".tar.gz") and "notes.txt" into ("notes", ".txt"). Dot files and
/// folders keep their whole name as the stem.
pub fn split_ext(name: &str, is_dir: bool) -> (&str, &str) {
    if is_dir {
        return (name, "");
    }
    let body = name.strip_prefix('.').unwrap_or(name);
    let off = name.len() - body.len();
    for double in [".tar.gz", ".tar.xz", ".tar.bz2", ".tar.zst"] {
        if body.len() > double.len() && body.to_ascii_lowercase().ends_with(double) {
            let cut = name.len() - double.len();
            return (&name[..cut], &name[cut..]);
        }
    }
    match body.rfind('.') {
        Some(i) if i > 0 && i + 1 < body.len() => (&name[..off + i], &name[off + i..]),
        _ => (name, ""),
    }
}

/// Strip a trailing " N" (number) so "report 2" keeps counting as "report 3", not "report 2 2".
fn base_of(stem: &str) -> (&str, u32) {
    if let Some((b, n)) = stem.rsplit_once(' ') {
        if let Ok(n) = n.parse::<u32>() {
            if !b.is_empty() && n >= 2 {
                return (b, n);
            }
        }
    }
    (stem, 1)
}

/// First free "name N.ext" in `dir` (N from 2), Finder style.
pub fn keep_both_name(dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    let (stem, ext) = split_ext(name, is_dir);
    let (base, n) = base_of(stem);
    let mut i = n.max(1) + 1;
    loop {
        let cand = dir.join(format!("{base} {i}{ext}"));
        if std::fs::symlink_metadata(&cand).is_err() {
            return cand;
        }
        i += 1;
    }
}

/// "name copy.ext", then "name copy 2.ext", ...
pub fn duplicate_name(dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    let (stem, ext) = split_ext(name, is_dir);
    let first = dir.join(trf("{stem} copy{ext}", &[("stem", stem), ("ext", ext)]));
    if std::fs::symlink_metadata(&first).is_err() {
        return first;
    }
    let mut i = 2;
    loop {
        let cand = dir.join(trf("{stem} copy {i}{ext}", &[("stem", stem), ("ext", ext), ("i", &i.to_string())]));
        if std::fs::symlink_metadata(&cand).is_err() {
            return cand;
        }
        i += 1;
    }
}

/// "untitled folder", "untitled folder 2", ...
pub fn new_folder_name(dir: &Path) -> PathBuf {
    let name = tr("untitled folder");
    let first = dir.join(name);
    if std::fs::symlink_metadata(&first).is_err() {
        return first;
    }
    keep_both_name(dir, name, true)
}

/// A name the user typed for rename / new folder: not empty, no '/', no NUL, not "." or "..".
pub fn validate(name: &str) -> Result<(), &'static str> {
    if name.trim().is_empty() {
        return Err(tr("the name can't be empty"));
    }
    if name == "." || name == ".." {
        return Err(tr("that name is reserved"));
    }
    if name.contains('/') || name.contains('\0') {
        return Err(tr("names can't contain \u{201C}/\u{201D}"));
    }
    if name.len() > 255 {
        return Err(tr("the name is too long"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::testutil::tempdir;

    #[test]
    fn split() {
        assert_eq!(split_ext("a.txt", false), ("a", ".txt"));
        assert_eq!(split_ext("a.tar.gz", false), ("a", ".tar.gz"));
        assert_eq!(split_ext(".bashrc", false), (".bashrc", ""));
        assert_eq!(split_ext(".config.toml", false), (".config", ".toml"));
        assert_eq!(split_ext("dir.d", true), ("dir.d", ""));
        assert_eq!(split_ext("noext", false), ("noext", ""));
        assert_eq!(split_ext("trailing.", false), ("trailing.", ""));
    }

    #[test]
    fn keep_both_counts() {
        let d = tempdir("naming");
        std::fs::write(d.join("a.txt"), "").unwrap();
        assert_eq!(keep_both_name(&d, "a.txt", false), d.join("a 2.txt"));
        std::fs::write(d.join("a 2.txt"), "").unwrap();
        assert_eq!(keep_both_name(&d, "a.txt", false), d.join("a 3.txt"));
        assert_eq!(keep_both_name(&d, "a 2.txt", false), d.join("a 3.txt"));
        assert_eq!(duplicate_name(&d, "a.txt", false), d.join("a copy.txt"));
        std::fs::write(d.join("a copy.txt"), "").unwrap();
        assert_eq!(duplicate_name(&d, "a.txt", false), d.join("a copy 2.txt"));
        assert_eq!(new_folder_name(&d), d.join("untitled folder"));
        std::fs::create_dir(d.join("untitled folder")).unwrap();
        assert_eq!(new_folder_name(&d), d.join("untitled folder 2"));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn validation() {
        assert!(validate("ok name").is_ok());
        assert!(validate("").is_err());
        assert!(validate("  ").is_err());
        assert!(validate("a/b").is_err());
        assert!(validate("..").is_err());
    }
}
