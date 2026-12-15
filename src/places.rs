//! Sidebar places: home, the XDG user dirs and ~/Projects (Places), mounted volumes with free space (Devices) and
//! network mounts (Network).
//! Read on a worker thread (statvfs on a dead network mount can hang; the UI never waits for it).
use crate::lang::{tr, trn};
use minice_glass::i18n;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceIcon {
    /// the file chooser's Recent place (`crate::recent`)
    Recent,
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
    /// the disk behind a Devices row, as UDisks sees it (not mounted, locked, encrypted, ejectable)
    pub volume: Option<Box<crate::udisks::Volume>>,
}

impl Place {
    /// A Devices row whose disk is not mounted (a click mounts or unlocks it).
    pub fn needs_mount(&self) -> bool {
        self.volume.as_ref().is_some_and(|v| v.mount_point().is_none())
    }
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
    let mut v = vec![Place { name: tr("Home").into(), path: home.to_path_buf(), icon: PlaceIcon::Home, space: None, volume: None }];
    for (key, def, name, icon) in [
        // (user-dirs key, the folder when the key is missing, the name shown)
        ("DESKTOP", "Desktop", tr("Desktop"), PlaceIcon::Desktop),
        ("DOCUMENTS", "Documents", tr("Documents"), PlaceIcon::Documents),
        ("DOWNLOAD", "Downloads", tr("Downloads"), PlaceIcon::Downloads),
        ("PICTURES", "Pictures", tr("Pictures"), PlaceIcon::Pictures),
        ("MUSIC", "Music", tr("Music"), PlaceIcon::Music),
        ("VIDEOS", "Videos", tr("Videos"), PlaceIcon::Videos),
    ] {
        let p = get(key, def);
        if p.is_dir() {
            v.push(Place { name: name.into(), path: p, icon, space: None, volume: None });
        }
    }
    let projects = home.join("Projects");
    if projects.is_dir() {
        v.push(Place { name: tr("Projects").into(), path: projects, icon: PlaceIcon::Projects, space: None, volume: None });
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

/// A mount the sidebar shows (Devices or Network).
#[derive(Clone, Debug, PartialEq)]
pub struct Mount {
    pub path: PathBuf,
    /// "System" for `/`, else the mount point's folder name (replaced by the filesystem label when there is one)
    pub name: String,
    pub fstype: String,
    /// `/dev/sda1`, `server:/export`
    pub source: String,
}

/// Mount points that are the system's own, not a disk: the ESP and anything under the kernel's and services' trees.
fn system_mount_point(mp: &str) -> bool {
    matches!(mp, "/boot" | "/efi" | "/boot/efi")
        || ["/proc", "/sys", "/dev", "/snap", "/var/lib/snapd", "/var/lib/docker", "/var/lib/containers"].iter().any(|p| mp == *p || mp.starts_with(&format!("{p}/")))
        || (mp.starts_with("/run/") && !mp.starts_with("/run/media/"))
}

/// Disks and network mounts the way Dolphin shows them (Devices, Network), in mountinfo order:
/// - every real filesystem partition (a `/dev/...` source), wherever it is mounted, once: `/` is "System", and the root
///   device's other mounts (btrfs subvolumes such as /home, /var/log, /srv, /root, /swap; binds) belong to it;
/// - not the ESP (/boot, /efi), loop, zram, swap, squashfs or snap mounts, nor a bind of a folder of another disk;
/// - network filesystems (and other non-device sources) mounted under /mnt, /media or /run/media.
pub fn parse_mounts(mountinfo: &str) -> Vec<Mount> {
    let mut v: Vec<Mount> = Vec::new();
    let mut seen_src = std::collections::HashSet::new();
    let mut root_src: Option<String> = None;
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
        if mp == "/" {
            root_src = Some(src.clone());
        }
        let user_facing = mp.starts_with("/run/media/") || mp.starts_with("/media/") || mp.starts_with("/mnt/") || mp == "/mnt";
        let dev = src.strip_prefix("/dev/").unwrap_or("");
        if is_network_fs(fstype) || dev.is_empty() {
            // network mounts and other sources (FUSE pools and the like) only where people mount disks
            if !user_facing || matches!(fstype, "tmpfs" | "devtmpfs" | "proc" | "sysfs" | "overlay" | "squashfs" | "autofs" | "cgroup2" | "ramfs") {
                continue;
            }
        } else {
            if ["loop", "zram", "ram"].iter().any(|p| dev.starts_with(p)) || matches!(fstype, "squashfs" | "swap" | "erofs") {
                continue;
            }
            if mp != "/" && (system_mount_point(&mp) || root_src.as_deref() == Some(src.as_str())) {
                continue;
            }
            // a bind of a folder inside another disk (btrfs subvolumes have their own roots and stay)
            if root != "/" && fstype != "btrfs" {
                continue;
            }
        }
        if !seen_src.insert((src.clone(), root.to_string())) && mp != "/" {
            continue;
        }
        let name = if mp == "/" { tr("System").to_string() } else { Path::new(&mp).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| mp.clone()) };
        if !v.iter().any(|m| m.path == Path::new(&mp)) {
            v.push(Mount { path: PathBuf::from(mp), name, fstype: fstype.to_string(), source: src });
        }
    }
    v
}

/// Filesystem labels by device name (`sda1` -> `data`) from a `/dev/disk/by-label`-style folder of links.
pub fn labels_in(dir: &Path) -> std::collections::HashMap<String, String> {
    let mut m = std::collections::HashMap::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if let Some(dev) = std::fs::read_link(e.path()).ok().and_then(|t| t.file_name().map(|n| n.to_string_lossy().into_owned())) {
            // udev escapes spaces and slashes as \x20 / \x2f
            m.insert(dev, e.file_name().to_string_lossy().replace("\\x20", " ").replace("\\x2f", "/"));
        }
    }
    m
}

/// A disk's sidebar name is its filesystem label (`/` stays "System"); `dev_name` resolves `/dev/mapper/x` to `dm-N`.
pub fn label_mounts(mounts: &mut [Mount], labels: &std::collections::HashMap<String, String>, dev_name: impl Fn(&str) -> String) {
    for m in mounts.iter_mut().filter(|m| m.path != Path::new("/")) {
        if let Some(l) = m.source.strip_prefix("/dev/").and_then(|_| labels.get(&dev_name(&m.source))) {
            m.name = l.clone();
        }
    }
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
    let mut mounts = parse_mounts(&mi);
    let dev_name = |src: &str| std::fs::canonicalize(src).ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| src.trim_start_matches("/dev/").to_string());
    label_mounts(&mut mounts, &labels_in(Path::new("/dev/disk/by-label")), dev_name);
    mounts
        .into_iter()
        .map(|Mount { path, name, fstype, .. }| {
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
            Place { name, path, icon, space, volume: None }
        })
        .filter(|p| p.icon == PlaceIcon::Network || p.space.map(|(_, t)| t > 0).unwrap_or(false))
        .collect()
}

/// The Devices rows: mountinfo's disks with their UDisks volume attached (by mount point), then the volumes it does
/// not show (removable drives that are not mounted, locked LUKS containers). System partitions only ever come from
/// mountinfo. An unmounted volume's row has an empty path: a click mounts (or unlocks) it first.
pub fn merge_devices(mounted: &[Place], vols: &[crate::udisks::Volume]) -> Vec<Place> {
    let mut used = vec![false; vols.len()];
    let mut out: Vec<Place> = mounted
        .iter()
        .map(|p| {
            let mut p = p.clone();
            if let Some(i) = vols.iter().position(|v| v.mount_point() == Some(p.path.as_path())) {
                used[i] = true;
                let v = &vols[i];
                if v.removable && p.icon == PlaceIcon::Drive {
                    p.icon = PlaceIcon::Removable;
                }
                p.volume = Some(Box::new(v.clone()));
            }
            p
        })
        .collect();
    for (v, _) in vols.iter().zip(&used).filter(|(v, used)| !**used && !v.system) {
        let path = v.mount_point().map(Path::to_path_buf).unwrap_or_default();
        out.push(Place { name: v.name.clone(), path, icon: if v.removable { PlaceIcon::Removable } else { PlaceIcon::Drive }, space: None, volume: Some(Box::new(v.clone())) });
    }
    out
}

/// A nearly full disk: 90 % used or more (its meter turns the danger colour). An empty or unknown size never is.
pub fn nearly_full(used: u64, total: u64) -> bool {
    total > 0 && used as u128 * 10 >= total as u128 * 9
}

pub fn trash_place(trash_home: &Path) -> Place {
    Place { name: tr("Trash").into(), path: trash_home.join("files"), icon: PlaceIcon::Trash, space: None, volume: None }
}

/// (value, power of 1000) for a size of 1000 bytes or more: 12_700_000 -> (12.7, 2).
fn scaled(b: u64) -> (f64, usize) {
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1000.0 && i < 5 {
        v /= 1000.0;
        i += 1;
    }
    (v, i)
}

pub fn human_size(b: u64) -> String {
    if b < 1000 {
        return trn("{n} byte|{n} bytes", b);
    }
    let (v, i) = scaled(b);
    // the mockup's "12.7 MB", "3.1 GB", "152 KB": one decimal below 100, none when it is 0
    let s = if v < 100.0 { format!("{v:.1}") } else { format!("{v:.0}") };
    let s = s.strip_suffix(".0").unwrap_or(&s).to_string();
    format!("{} {}", crate::lang::decimal(s), i18n::bytes_unit(crate::lang::lang(), i))
}

/// Free space in the status bar: whole units ("99 GB free").
pub fn human_size_round(b: u64) -> String {
    if b < 1000 {
        return human_size(b);
    }
    let (v, i) = scaled(b);
    format!("{v:.0} {}", i18n::bytes_unit(crate::lang::lang(), i))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_in_russian() {
        minice_glass::i18n::scoped(minice_glass::i18n::Lang::Ru, || {
            assert_eq!(human_size(1), "1 байт");
            assert_eq!(human_size(3), "3 байта");
            assert_eq!(human_size(5), "5 байт");
            assert_eq!(human_size(1500), "1,5 КБ");
            assert_eq!(human_size(12_700_000), "12,7 МБ");
            assert_eq!(human_size(3_100_000_000), "3,1 ГБ");
            assert_eq!(human_size(25_000_000), "25 МБ");
            assert_eq!(human_size_round(99_400_000_000), "99 ГБ");
        });
    }

    #[test]
    fn user_dirs() {
        let s = "# comment\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_DOWNLOAD_DIR=\"$HOME/Загрузки\"\nXDG_MUSIC_DIR=\"/data/music\"\nXDG_TEMPLATES_DIR=\"$HOME/\"\n";
        let v = parse_user_dirs(s, Path::new("/home/u"));
        assert_eq!(v, vec![("DESKTOP".into(), "/home/u/Desktop".into()), ("DOWNLOAD".into(), "/home/u/Загрузки".into()), ("MUSIC".into(), "/data/music".into())]);
    }

    #[test]
    fn mounts() {
        let mi = "\
22 1 0:21 /@ / rw,relatime shared:1 - btrfs /dev/nvme0n1p2 rw,subvol=/@
23 22 0:5 / /dev rw - devtmpfs devtmpfs rw
30 22 259:3 / /home/u/buildfs rw - ext4 /dev/nvme0n1p3 rw
31 22 8:1 / /mnt/Storage rw - ext4 /dev/sda1 rw
32 22 8:17 / /run/media/u/My\\040Stick rw - vfat /dev/sdb1 rw
33 22 0:40 / /mnt/tmp rw - tmpfs tmpfs rw
34 22 0:41 / /mnt/server rw - nfs4 srv:/export rw
35 22 8:1 /projects /srv/projects rw - ext4 /dev/sda1 rw
36 22 7:0 / /snap/core/1 ro - squashfs /dev/loop0 ro
37 22 0:42 / /mnt/pool rw - fuse.mergerfs pool rw
";
        let v = parse_mounts(mi);
        let names: Vec<&str> = v.iter().map(|m| m.name.as_str()).collect();
        // a bind of a folder of sda1 is not a second disk; snaps are not disks; a FUSE pool under /mnt is
        assert_eq!(names, vec!["System", "buildfs", "Storage", "My Stick", "server", "pool"]);
        assert!(is_network_fs(&v[4].fstype) && !is_network_fs(&v[2].fstype));
        assert_eq!(v[3].path, PathBuf::from("/run/media/u/My Stick"));
        assert_eq!(v[3].source, "/dev/sdb1");
    }

    /// The owner's machine (mountinfo of 2026-12-11, home and server renamed): every real partition once, named by
    /// its label; the root btrfs's subvolumes (/home, /var/*, /srv, /root, /swap) are "System"; no ESP, zram,
    /// docker overlays, portals or gvfs.
    #[test]
    fn the_owners_mounts() {
        let mi = include_str!("udisks/testdata/mountinfo-owner.txt");
        let mut v = parse_mounts(mi);
        let labels: std::collections::HashMap<String, String> =
            [("nvme0n1p1", "ESP"), ("nvme0n1p2", "cachyos"), ("nvme0n1p3", "buildfs"), ("sda1", "data"), ("sdb1", "storage2t"), ("zram0", "zram0"), ("sdc", "MINICE-KEYS-LUKS")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        label_mounts(&mut v, &labels, |s| s.trim_start_matches("/dev/").to_string());
        let rows: Vec<(&str, &str)> = v.iter().map(|m| (m.name.as_str(), m.path.to_str().unwrap())).collect();
        assert_eq!(rows, [("System", "/"), ("buildfs", "/home/u/buildfs"), ("data", "/mnt/data"), ("storage2t", "/mnt/Storage"), ("server", "/mnt/server")]);
    }

    fn vol(name: &str, state: crate::udisks::VolState, system: bool, removable: bool) -> crate::udisks::Volume {
        crate::udisks::Volume {
            name: name.into(),
            fs_object: format!("/o/{name}"),
            device: format!("/dev/{name}"),
            crypto: None,
            state,
            drive: None,
            system,
            removable,
            fstype: "ext4".into(),
            label: name.into(),
            uuid: String::new(),
            size: 1,
            read_only: false,
        }
    }

    #[test]
    fn devices_merge_mountinfo_with_udisks() {
        use crate::udisks::VolState::*;
        let place = |name: &str, path: &str, icon| Place { name: name.into(), path: path.into(), icon, space: Some((1, 2)), volume: None };
        let mounted = vec![place("System", "/", PlaceIcon::Root), place("buildfs", "/home/u/buildfs", PlaceIcon::Drive), place("CARD", "/mnt/card", PlaceIcon::Drive)];
        let vols = vec![
            vol("cachyos", Mounted("/".into()), true, false),
            vol("buildfs", Mounted("/home/u/buildfs".into()), true, false),
            vol("CARD", Mounted("/mnt/card".into()), false, true),
            vol("old", Unmounted, true, false),
            vol("STICK", Locked, false, true),
            vol("SD", Unmounted, false, true),
        ];
        let d = merge_devices(&mounted, &vols);
        let rows: Vec<(&str, &str, PlaceIcon, bool)> = d.iter().map(|p| (p.name.as_str(), p.path.to_str().unwrap(), p.icon, p.needs_mount())).collect();
        assert_eq!(
            rows,
            [
                ("System", "/", PlaceIcon::Root, false),
                ("buildfs", "/home/u/buildfs", PlaceIcon::Drive, false),
                ("CARD", "/mnt/card", PlaceIcon::Removable, false),
                ("STICK", "", PlaceIcon::Removable, true),
                ("SD", "", PlaceIcon::Removable, true),
            ]
        );
        assert_eq!(d[1].volume.as_ref().map(|v| v.name.as_str()), Some("buildfs"));
        // without UDisks the mountinfo rows stay as they are
        assert_eq!(merge_devices(&mounted, &[]), mounted);
    }

    #[test]
    fn nearly_full_is_ninety_percent() {
        assert!(!nearly_full(89, 100));
        assert!(nearly_full(90, 100));
        assert!(nearly_full(100, 100));
        assert!(!nearly_full(0, 0), "a 0-byte disk is not full");
        assert!(nearly_full(u64::MAX, u64::MAX));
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
