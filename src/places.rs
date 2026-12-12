//! Sidebar places: home, the XDG user dirs and ~/Projects (Places), mounted volumes with free space (Devices) and
//! network mounts (Network).
//! Read on a worker thread (statvfs on a dead network mount can hang; the UI never waits for it).
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceIcon {
    Home,
    Desktop,
    Documents,
    Downloads,
    Pictures,
    Music,
    Videos,
    Projects,
    Root,
    Drive,
    Removable,
    Network,
    Trash,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    pub path: PathBuf,
    pub icon: PlaceIcon,
    /// (free, total) bytes for volumes.
    pub space: Option<(u64, u64)>,
}

/// Parse `user-dirs.dirs` lines like `XDG_DOCUMENTS_DIR="$HOME/Documents"`.
pub fn parse_user_dirs(s: &str, home: &Path) -> Vec<(String, PathBuf)> {
    let mut v = Vec::new();
    for line in s.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((k, val)) = line.split_once('=') else { continue };
        let Some(key) = k.strip_prefix("XDG_").and_then(|k| k.strip_suffix("_DIR")) else { continue };
        let val = val.trim().trim_matches('"');
        let p = if let Some(rest) = val.strip_prefix("$HOME") { home.join(rest.trim_start_matches('/')) } else { PathBuf::from(val) };
        if p.is_absolute() && p != home {
            v.push((key.to_string(), p));
        }
    }
    v
}

pub fn favorites(home: &Path, config: &Path) -> Vec<Place> {
    let parsed = std::fs::read_to_string(config.join("user-dirs.dirs")).map(|s| parse_user_dirs(&s, home)).unwrap_or_default();
    let get = |key: &str, default: &str| parsed.iter().find(|(k, _)| k == key).map(|(_, p)| p.clone()).unwrap_or_else(|| home.join(default));
    let mut v = vec![Place { name: "Home".into(), path: home.to_path_buf(), icon: PlaceIcon::Home, space: None }];
    for (key, def, name, icon) in [
        ("DESKTOP", "Desktop", "Desktop", PlaceIcon::Desktop),
        ("DOCUMENTS", "Documents", "Documents", PlaceIcon::Documents),
        ("DOWNLOAD", "Downloads", "Downloads", PlaceIcon::Downloads),
        ("PICTURES", "Pictures", "Pictures", PlaceIcon::Pictures),
        ("MUSIC", "Music", "Music", PlaceIcon::Music),
        ("VIDEOS", "Videos", "Videos", PlaceIcon::Videos),
    ] {
        let p = get(key, def);
        if p.is_dir() {
            v.push(Place { name: name.into(), path: p, icon, space: None });
        }
    }
    let projects = home.join("Projects");
    if projects.is_dir() {
        v.push(Place { name: "Projects".into(), path: projects, icon: PlaceIcon::Projects, space: None });
    }
    v
}

/// Unescape mountinfo's octal escapes (`\040` = space).
pub(crate) fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
            out.push((b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0'));
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Network filesystems (shown under Network).
pub fn is_network_fs(fstype: &str) -> bool {
    matches!(fstype, "nfs" | "nfs4" | "cifs" | "smb3" | "smbfs" | "fuse.sshfs" | "sshfs" | "fuse.rclone" | "9p" | "afs" | "ceph" | "fuse.gvfsd-fuse" | "davfs" | "fuse.davfs2")
}

/// Mount points shown under Devices and Network: `/` plus user-facing mounts under /run/media, /media and /mnt
/// (with real filesystems; no bind duplicates of the same source): (mount point, name, fstype).
pub fn parse_mounts(mountinfo: &str) -> Vec<(PathBuf, String, String)> {
    let mut v: Vec<(PathBuf, String, String)> = Vec::new();
    let mut seen_src = std::collections::HashSet::new();
    for line in mountinfo.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let Some(sep) = f.iter().position(|x| *x == "-") else { continue };
        if f.len() < sep + 3 || f.len() < 5 {
            continue;
        }
        let root = f[3];
        let mp = unescape(f[4]);
        let fstype = f[sep + 1];
        let src = unescape(f[sep + 2]);
        let user_facing = mp == "/" || mp.starts_with("/run/media/") || mp.starts_with("/media/") || mp.starts_with("/mnt/") || mp == "/mnt";
        if !user_facing || matches!(fstype, "tmpfs" | "devtmpfs" | "proc" | "sysfs" | "overlay" | "squashfs" | "autofs" | "cgroup2" | "ramfs") {
            continue;
        }
        // btrfs subvolume mounts of the same device under /mnt are still separate places; skip exact
        // duplicates of (source, root)
        if !seen_src.insert((src.clone(), root.to_string())) && mp != "/" {
            continue;
        }
        let name = if mp == "/" { "System".to_string() } else { Path::new(&mp).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| mp.clone()) };
        if !v.iter().any(|(p, _, _)| p == Path::new(&mp)) {
            v.push((PathBuf::from(mp), name, fstype.to_string()));
        }
    }
    v
}

pub fn space(p: &Path) -> Option<(u64, u64)> {
    let c = std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: valid C string and out pointer.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let f = s.f_frsize as u64;
    Some((s.f_bavail as u64 * f, s.f_blocks as u64 * f))
}

pub fn locations() -> Vec<Place> {
    let mi = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    parse_mounts(&mi)
        .into_iter()
        .map(|(path, name, fstype)| {
            let icon = if path == Path::new("/") {
                PlaceIcon::Root
            } else if is_network_fs(&fstype) {
                PlaceIcon::Network
            } else if path.starts_with("/run/media") || path.starts_with("/media") {
                PlaceIcon::Removable
            } else {
                PlaceIcon::Drive
            };
            // statvfs on a dead network mount can hang this worker for minutes: no free space for those
            let space = if icon == PlaceIcon::Network { None } else { space(&path) };
            Place { name, path, icon, space }
        })
        .filter(|p| p.icon == PlaceIcon::Network || p.space.map(|(_, t)| t > 0).unwrap_or(false))
        .collect()
}

pub fn trash_place(trash_home: &Path) -> Place {
    Place { name: "Trash".into(), path: trash_home.join("files"), icon: PlaceIcon::Trash, space: None }
}

pub fn human_size(b: u64) -> String {
    const U: [&str; 6] = ["bytes", "KB", "MB", "GB", "TB", "PB"];
    if b < 1000 {
        return if b == 1 { "1 byte".into() } else { format!("{b} bytes") };
    }
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1000.0 && i < U.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    // the mockup's "12.7 MB", "3.1 GB", "152 KB": one decimal below 100, none when it is 0
    let s = if v < 100.0 { format!("{v:.1}") } else { format!("{v:.0}") };
    format!("{} {}", s.strip_suffix(".0").unwrap_or(&s), U[i])
}

/// Free space in the status bar: whole units ("99 GB free").
pub fn human_size_round(b: u64) -> String {
    let s = human_size(b);
    match s.split_once(' ') {
        Some((n, u)) if n.contains('.') => format!("{:.0} {u}", n.parse::<f64>().unwrap_or(0.0)),
        _ => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_dirs() {
        let s = "# comment\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_DOWNLOAD_DIR=\"$HOME/Загрузки\"\nXDG_MUSIC_DIR=\"/data/music\"\nXDG_TEMPLATES_DIR=\"$HOME/\"\n";
        let v = parse_user_dirs(s, Path::new("/home/u"));
        assert_eq!(v, vec![("DESKTOP".into(), "/home/u/Desktop".into()), ("DOWNLOAD".into(), "/home/u/Загрузки".into()), ("MUSIC".into(), "/data/music".into())]);
    }

    #[test]
    fn mounts() {
        let mi = "\
22 1 0:21 / / rw,relatime shared:1 - btrfs /dev/nvme0n1p2 rw,subvol=/@
23 22 0:5 / /dev rw - devtmpfs devtmpfs rw
30 22 259:3 / /home/u/buildfs rw - ext4 /dev/nvme0n1p3 rw
31 22 8:1 / /mnt/Storage rw - ext4 /dev/sda1 rw
32 22 8:17 / /run/media/u/My\\040Stick rw - vfat /dev/sdb1 rw
33 22 0:40 / /mnt/tmp rw - tmpfs tmpfs rw
34 22 0:41 / /mnt/server rw - nfs4 srv:/export rw
";
        let v = parse_mounts(mi);
        let names: Vec<&str> = v.iter().map(|(_, n, _)| n.as_str()).collect();
        assert_eq!(names, vec!["System", "Storage", "My Stick", "server"]);
        assert!(is_network_fs(&v[3].2) && !is_network_fs(&v[1].2));
        assert_eq!(v[2].0, PathBuf::from("/run/media/u/My Stick"));
    }

    #[test]
    fn sizes() {
        assert_eq!(human_size(1), "1 byte");
        assert_eq!(human_size(999), "999 bytes");
        assert_eq!(human_size(1500), "1.5 KB");
        assert_eq!(human_size(25_000_000), "25 MB");
        assert_eq!(human_size(12_700_000), "12.7 MB");
        assert_eq!(human_size(3_100_000_000), "3.1 GB");
        assert_eq!(human_size(152_000), "152 KB");
        assert_eq!(human_size_round(99_400_000_000), "99 GB");
        assert_eq!(human_size_round(500), "500 bytes");
    }
}
