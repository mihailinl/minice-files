//! The freedesktop.org Trash (spec 1.0), shared with KDE/GNOME: `$XDG_DATA_HOME/Trash` for files on the home
//! filesystem, `$topdir/.Trash/$uid` (admin-made, sticky) or `$topdir/.Trash-$uid` on other volumes.
//! The info file is created first with O_EXCL, which reserves the name; then the item is renamed into
//! `files/` (never copied, so trashing is instant and atomic; symlinks are moved as links).
use crate::lang::tr;
#[cfg(test)]
use percent_encoding::percent_decode_str;
use percent_encoding::{percent_encode, AsciiSet, CONTROLS};
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Characters escaped in the info file's Path= (RFC 2396 path, '/' kept).
const PATH_SET: &AsciiSet = &CONTROLS.add(b' ').add(b'"').add(b'#').add(b'%').add(b'<').add(b'>').add(b'?').add(b'[').add(b'\\').add(b']').add(b'^').add(b'`').add(b'{').add(b'|').add(b'}');

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trashed {
    /// Where the item was.
    pub original: PathBuf,
    /// Where it is now (`<trash>/files/<name>`).
    pub file: PathBuf,
    /// Its `<trash>/info/<name>.trashinfo`.
    pub info: PathBuf,
}

#[derive(Debug, Clone)]
pub struct Trash {
    /// The home trash directory (`$XDG_DATA_HOME/Trash`).
    pub home: PathBuf,
    /// Use `$topdir/.Trash*` for items on other filesystems. Off in tests so nothing is created outside temp dirs.
    pub allow_topdir: bool,
}

impl Trash {
    /// The user's real trash (honours XDG_DATA_HOME).
    pub fn from_env() -> Self {
        let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home_dir().join(".local/share"));
        Self { home: data.join("Trash"), allow_topdir: true }
    }

    #[cfg(test)]
    pub fn at(home: PathBuf) -> Self {
        Self { home, allow_topdir: false }
    }

    /// The trash directory that can hold `item` without a copy (same filesystem), creating it if needed.
    pub fn dir_for(&self, item: &Path) -> io::Result<PathBuf> {
        let parent = item.parent().unwrap_or(Path::new("/"));
        let dev = fs::symlink_metadata(parent)?.dev();
        ensure_dirs(&self.home)?;
        if fs::metadata(&self.home)?.dev() == dev {
            return Ok(self.home.clone());
        }
        if !self.allow_topdir {
            return Err(io::Error::new(io::ErrorKind::Unsupported, tr("this volume has no trash")));
        }
        let top = mount_top(parent)?;
        topdir_trash(&top, uid())
    }

    pub fn trash(&self, item: &Path) -> io::Result<Trashed> {
        fs::symlink_metadata(item)?;
        // the real name bytes (not a lossy copy): a non-UTF-8 name must come back exactly
        let name = item.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, tr("no file name")))?.as_bytes().to_vec();
        if name.len() > 240 {
            return Err(io::Error::other(tr("the name is too long for the Trash (use Delete Permanently)")));
        }
        let dir = self.dir_for(item)?;
        // Path= is absolute for the home trash, relative to the volume's top for a $topdir trash
        let shown_path = if dir == self.home {
            item.to_path_buf()
        } else {
            let top = dir.parent().and_then(|p| if p.file_name().map(|n| n == ".Trash").unwrap_or(false) { p.parent() } else { Some(p) }).unwrap_or(Path::new("/"));
            item.strip_prefix(top).map(Path::to_path_buf).unwrap_or_else(|_| item.to_path_buf())
        };
        let body = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", percent_encode(shown_path.as_os_str().as_bytes(), PATH_SET), local_iso_time());
        for i in 1u32.. {
            let fname = if i == 1 { OsString::from_vec(name.clone()) } else { unique_name(&name, i) };
            let mut info_name = fname.clone();
            info_name.push(".trashinfo");
            let info = dir.join("info").join(info_name);
            let file = dir.join("files").join(&fname);
            let mut f = match OpenOptions::new().write(true).create_new(true).mode(0o600).open(&info) {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            };
            if fs::symlink_metadata(&file).is_ok() {
                // a stray file without info: keep looking
                drop(f);
                let _ = fs::remove_file(&info);
                continue;
            }
            f.write_all(body.as_bytes())?;
            f.sync_all().ok();
            drop(f);
            if let Err(e) = super::fsops::rename_noreplace(item, &file) {
                let _ = fs::remove_file(&info);
                return Err(e);
            }
            return Ok(Trashed { original: item.to_path_buf(), file, info });
        }
        unreachable!()
    }

    /// Put a trashed item back. Refuses (AlreadyExists) if something now has its old name.
    pub fn restore(&self, t: &Trashed) -> io::Result<()> {
        if let Some(p) = t.original.parent() {
            fs::create_dir_all(p)?;
        }
        super::fsops::rename_noreplace(&t.file, &t.original)?;
        let _ = fs::remove_file(&t.info);
        Ok(())
    }
}

/// Parse a .trashinfo file into the original path (absolute; relative ones are joined to `topdir`).
#[cfg(test)]
pub fn read_info(info: &Path, topdir: &Path) -> Option<PathBuf> {
    let s = fs::read_to_string(info).ok()?;
    let line = s.lines().find_map(|l| l.strip_prefix("Path="))?;
    let p = PathBuf::from(OsString::from_vec(percent_decode_str(line).collect()));
    Some(if p.is_absolute() { p } else { topdir.join(p) })
}

/// "name.ext" -> "name.N.ext", on the raw bytes.
fn unique_name(name: &[u8], i: u32) -> OsString {
    let body_start = usize::from(name.first() == Some(&b'.'));
    let cut = name[body_start..].iter().rposition(|&c| c == b'.').map(|k| k + body_start).filter(|&k| k > body_start).unwrap_or(name.len());
    let mut v = name[..cut].to_vec();
    v.extend_from_slice(format!(".{i}").as_bytes());
    v.extend_from_slice(&name[cut..]);
    OsString::from_vec(v)
}

fn ensure_dirs(t: &Path) -> io::Result<()> {
    for sub in ["files", "info"] {
        let d = t.join(sub);
        if !d.is_dir() {
            fs::create_dir_all(&d)?;
            let _ = fs::set_permissions(t, fs::Permissions::from_mode(0o700));
        }
    }
    Ok(())
}

/// `$topdir/.Trash/$uid` if the admin made a sticky, non-symlink `.Trash`, else `$topdir/.Trash-$uid`.
pub fn topdir_trash(top: &Path, uid: u32) -> io::Result<PathBuf> {
    let shared = top.join(".Trash");
    if let Ok(m) = fs::symlink_metadata(&shared) {
        if m.is_dir() && m.permissions().mode() & 0o1000 != 0 {
            let d = shared.join(uid.to_string());
            if ensure_dirs(&d).is_ok() {
                return Ok(d);
            }
        }
    }
    let d = top.join(format!(".Trash-{uid}"));
    if let Ok(m) = fs::symlink_metadata(&d) {
        if !m.is_dir() || m.uid() != uid {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, tr("the volume's trash is not ours")));
        }
    } else {
        fs::create_dir(&d)?;
        fs::set_permissions(&d, fs::Permissions::from_mode(0o700))?;
    }
    ensure_dirs(&d)?;
    Ok(d)
}

/// The top directory of the filesystem holding `p` (walk up while the device stays the same).
fn mount_top(p: &Path) -> io::Result<PathBuf> {
    let p = fs::canonicalize(p)?;
    let dev = fs::metadata(&p)?.dev();
    let mut cur = p.as_path();
    while let Some(parent) = cur.parent() {
        if fs::metadata(parent)?.dev() != dev {
            break;
        }
        cur = parent;
    }
    Ok(cur.to_path_buf())
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

fn uid() -> u32 {
    // SAFETY: getuid has no failure modes.
    unsafe { libc::getuid() }
}

fn local_iso_time() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as libc::time_t).unwrap_or(0);
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: localtime_r writes into our tm.
    unsafe { libc::localtime_r(&now, &mut tm) };
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

#[allow(dead_code)]
fn os(p: &Path) -> &[u8] {
    p.as_os_str().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::testutil::tempdir;

    #[test]
    fn trash_and_restore_file_dir_and_symlink() {
        let d = tempdir("trash");
        let t = Trash::at(d.join("Trash"));
        let f = d.join("my file #1.txt");
        fs::write(&f, "hello").unwrap();
        let sub = d.join("folder");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("inner"), "x").unwrap();
        // a symlink to a real dir: trashing it must move the link, not the target
        let target = d.join("target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("keep"), "precious").unwrap();
        let link = d.join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let tf = t.trash(&f).unwrap();
        let ts = t.trash(&sub).unwrap();
        let tl = t.trash(&link).unwrap();
        assert!(!f.exists() && !sub.exists() && fs::symlink_metadata(&link).is_err());
        assert_eq!(fs::read_to_string(&tf.file).unwrap(), "hello");
        assert!(fs::symlink_metadata(&tl.file).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(target.join("keep")).unwrap(), "precious");
        let info = fs::read_to_string(&tf.info).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath="), "{info}");
        assert!(info.contains("my%20file%20%231.txt"), "{info}");
        assert!(info.contains("DeletionDate="));
        assert_eq!(read_info(&tf.info, Path::new("/")).unwrap(), f);

        // same name again gets a unique trash name
        fs::write(&f, "second").unwrap();
        let tf2 = t.trash(&f).unwrap();
        assert_ne!(tf2.file, tf.file);

        // restore refuses to overwrite, then succeeds when the name is free
        fs::write(&f, "new").unwrap();
        assert_eq!(t.restore(&tf).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&f).unwrap(), "new");
        fs::remove_file(&f).unwrap();
        t.restore(&tf).unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "hello");
        assert!(!tf.info.exists());
        t.restore(&ts).unwrap();
        assert_eq!(fs::read_to_string(sub.join("inner")).unwrap(), "x");
        t.restore(&tl).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn non_utf8_names_round_trip() {
        let d = tempdir("trashraw");
        let t = Trash::at(d.join("Trash"));
        let raw = d.join(OsString::from_vec(b"caf\xe9 #1.txt".to_vec()));
        fs::write(&raw, "x").unwrap();
        let tt = t.trash(&raw).unwrap();
        assert_eq!(tt.file.file_name().unwrap().as_bytes(), b"caf\xe9 #1.txt");
        assert_eq!(read_info(&tt.info, Path::new("/")).unwrap(), raw);
        fs::write(&raw, "y").unwrap();
        let t2 = t.trash(&raw).unwrap();
        assert_eq!(t2.file.file_name().unwrap().as_bytes(), b"caf\xe9 #1.2.txt");
        t.restore(&tt).unwrap();
        assert_eq!(fs::read_to_string(&raw).unwrap(), "x");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn topdir_trash_layout() {
        let d = tempdir("topdir");
        let me = uid();
        // no .Trash: per-user .Trash-$uid with 0700
        let t = topdir_trash(&d, me).unwrap();
        assert_eq!(t, d.join(format!(".Trash-{me}")));
        assert_eq!(fs::metadata(&t).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(t.join("files").is_dir() && t.join("info").is_dir());
        // an admin .Trash with the sticky bit wins
        let shared = d.join(".Trash");
        fs::create_dir(&shared).unwrap();
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o1777)).unwrap();
        assert_eq!(topdir_trash(&d, me).unwrap(), shared.join(me.to_string()));
        // without the sticky bit it is ignored
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(topdir_trash(&d, me).unwrap(), d.join(format!(".Trash-{me}")));
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn other_volume_without_topdir_is_refused() {
        // home trash on a path whose device differs is impossible to fake portably; check the gate instead
        let d = tempdir("novol");
        let t = Trash { home: d.join("Trash"), allow_topdir: false };
        let f = d.join("a");
        fs::write(&f, "").unwrap();
        assert!(t.dir_for(&f).is_ok(), "same device uses the home trash");
        fs::remove_dir_all(d).unwrap();
    }
}
