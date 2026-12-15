//! The Properties window's facts, loaded on a worker: for a disk (usage, filesystem, mount point, device, model,
//! connection, SSD/HDD, read-only, label, UUID) or for files and folders (kind, size, contents counted in the
//! background, location, link target, dates, permissions and owner, MIME type).
use crate::lang::{tr, trf, trn};
use crate::devices::DiskInfo;
use crate::places::human_size;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// A disk as the sidebar shows it: its mount point (empty when it is not mounted), its sidebar name, and UDisks'
    /// volume when UDisks knows it.
    Disk { mount: PathBuf, name: String, volume: Option<Box<crate::udisks::Volume>> },
    Paths(Vec<PathBuf>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fact {
    pub label: &'static str,
    pub value: String,
    /// Paths and ids: monospaced.
    pub mono: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Props {
    pub target: Target,
    pub title: String,
    pub subtitle: String,
    /// (used, total) bytes: the disk's usage bar.
    pub usage: Option<(u64, u64)>,
    pub facts: Vec<Fact>,
    /// Folder sizes are still being counted (a second `Props` follows).
    pub counting: bool,
    /// The first path's kind (the dialog's tile).
    pub kind: crate::kind::Kind,
    pub is_dir: bool,
}

fn fact(label: &'static str, value: impl Into<String>) -> Fact {
    Fact { label, value: value.into(), mono: false }
}

fn mono(label: &'static str, value: impl Into<String>) -> Fact {
    Fact { label, value: value.into(), mono: true }
}

/// "1.2 GB used · 830 GB free · 1 TB total"
pub fn usage_line(used: u64, total: u64) -> String {
    trf("{used} used \u{b7} {free} free \u{b7} {total} total", &[("used", &human_size(used)), ("free", &human_size(total.saturating_sub(used))), ("total", &human_size(total))])
}

pub fn disk_props(info: &DiskInfo, name: &str, vol: Option<&crate::udisks::Volume>) -> Props {
    let used = info.total.saturating_sub(info.free);
    let mut facts = Vec::new();
    if info.total > 0 {
        let pct = (used as f64 / info.total as f64 * 100.0).round();
        facts.push(fact(tr("Used"), format!("{} ({pct:.0} %)", human_size(used))));
        facts.push(fact(tr("Free"), human_size(info.free)));
        facts.push(fact(tr("Capacity"), human_size(info.total)));
    }
    facts.push(fact(tr("Filesystem"), info.fstype.clone()));
    facts.push(mono(tr("Mount point"), info.mount.to_string_lossy()));
    facts.push(mono(tr("Device"), info.device.clone()));
    if let Some(m) = &info.model {
        facts.push(fact(tr("Model"), m.clone()));
    }
    let conn = match (info.connection, info.media) {
        (Some(c), Some(m)) => Some(format!("{c} \u{b7} {m}")),
        (Some(c), None) => Some(c.to_string()),
        (None, Some(m)) => Some(m.to_string()),
        (None, None) => None,
    };
    if let Some(c) = conn {
        facts.push(fact(tr("Connection"), c));
    }
    facts.push(fact(tr("Access"), if info.read_only { tr("Read only") } else { tr("Read and write") }));
    if let Some(e) = vol.and_then(|v| v.encryption_line()) {
        facts.push(fact(tr("Encryption"), e));
    }
    if let Some(l) = &info.label {
        facts.push(fact(tr("Label"), l.clone()));
    }
    if let Some(u) = &info.uuid {
        facts.push(mono("UUID", u.clone()));
    }
    let subtitle = match (info.removable || vol.is_some_and(|v| v.removable), info.connection) {
        (true, _) => tr("Removable disk").to_string(),
        (false, Some("Network")) => tr("Network disk").to_string(),
        _ => tr("Disk").to_string(),
    };
    Props {
        target: Target::Disk { mount: info.mount.clone(), name: name.to_string(), volume: vol.cloned().map(Box::new) },
        title: name.to_string(),
        subtitle,
        usage: (info.total > 0).then_some((used, info.total)),
        facts,
        counting: false,
        kind: crate::kind::Kind::Disk,
        is_dir: true,
    }
}

/// A disk the kernel's mount table does not show (not mounted, locked, or mounted where mountinfo is not read):
/// what UDisks knows, without usage.
pub fn volume_props(v: &crate::udisks::Volume, name: &str) -> Props {
    let mut facts = Vec::new();
    if let Some(e) = v.encryption_line() {
        facts.push(fact(tr("Encryption"), e));
    }
    if v.state != crate::udisks::VolState::Locked {
        facts.push(fact(tr("Filesystem"), v.fstype.clone()));
    }
    facts.push(fact(tr("Capacity"), human_size(v.size)));
    match &v.state {
        crate::udisks::VolState::Mounted(m) => facts.push(mono(tr("Mount point"), m.to_string_lossy())),
        crate::udisks::VolState::Locked => facts.push(fact(tr("Mount point"), tr("Not mounted (locked)"))),
        crate::udisks::VolState::Unmounted => facts.push(fact(tr("Mount point"), tr("Not mounted"))),
    }
    facts.push(mono(tr("Device"), v.device.clone()));
    if let Some(m) = v.model() {
        facts.push(fact(tr("Model"), m));
    }
    if let Some(c) = v.connection() {
        facts.push(fact(tr("Connection"), c));
    }
    if !v.label.is_empty() {
        facts.push(fact(tr("Label"), v.label.clone()));
    }
    if !v.uuid.is_empty() {
        facts.push(mono("UUID", v.uuid.clone()));
    }
    Props {
        target: Target::Disk { mount: PathBuf::new(), name: name.to_string(), volume: Some(Box::new(v.clone())) },
        title: name.to_string(),
        subtitle: if v.removable { tr("Removable disk").into() } else { tr("Disk").into() },
        usage: None,
        facts,
        counting: false,
        kind: crate::kind::Kind::Disk,
        is_dir: true,
    }
}

/// "rwxr-xr-x"
pub fn mode_string(mode: u32) -> String {
    let mut s = String::with_capacity(9);
    for (shift, chars) in [(6, b"rwx"), (3, b"rwx"), (0, b"rwx")] {
        for (i, c) in chars.iter().enumerate() {
            s.push(if mode >> (shift + 2 - i) & 1 == 1 { *c as char } else { '-' });
        }
    }
    s
}

fn user_name(uid: u32) -> String {
    // /etc/passwd is enough for local users (no NSS in a file manager's Properties)
    std::fs::read_to_string("/etc/passwd")
        .ok()
        .and_then(|p| p.lines().find_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            (f.len() > 2 && f[2] == uid.to_string()).then(|| f[0].to_string())
        }))
        .unwrap_or_else(|| uid.to_string())
}

fn when(t: std::io::Result<std::time::SystemTime>) -> Option<String> {
    let secs = t.ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    Some(crate::ui::file_view::date_text(secs))
}

/// Counted contents of folders: (folders, files, bytes, complete). Stops after `budget` (time) so a huge tree does
/// not keep a worker busy for minutes; symlinks are not followed.
pub fn count(paths: &[PathBuf], budget: Duration) -> (u64, u64, u64, bool) {
    let t0 = Instant::now();
    let (mut dirs, mut files, mut bytes) = (0u64, 0u64, 0u64);
    let mut stack: Vec<PathBuf> = paths.to_vec();
    while let Some(p) = stack.pop() {
        if t0.elapsed() > budget {
            return (dirs, files, bytes, false);
        }
        let Ok(rd) = std::fs::read_dir(&p) else { continue };
        for e in rd.flatten() {
            let Ok(m) = e.path().symlink_metadata() else { continue };
            if m.is_dir() {
                dirs += 1;
                stack.push(e.path());
            } else {
                files += 1;
                bytes += m.len();
            }
        }
    }
    (dirs, files, bytes, true)
}

fn contents_line(dirs: u64, files: u64) -> String {
    let folders_text = || trn("{n} folder|{n} folders", dirs);
    let files_text = || trn("{n} file|{n} files", files);
    match (dirs, files) {
        (0, _) => files_text(),
        (_, 0) => folders_text(),
        _ => format!("{}, {}", folders_text(), files_text()),
    }
}

fn size_value(bytes: u64) -> String {
    if bytes < 1000 {
        return human_size(bytes);
    }
    trf("{size} ({bytes} bytes)", &[("size", &human_size(bytes)), ("bytes", &group_digits(bytes))])
}

/// 1234567 -> "1,234,567" ("1 234 567" in Russian)
pub fn group_digits(n: u64) -> String {
    minice_glass::i18n::group_thousands(crate::lang::lang(), n)
}

/// Facts for files and folders. With `counted` (folders' contents) the sizes are final, else they say "Counting…".
pub fn path_props(paths: &[PathBuf], home: &Path, counted: Option<(u64, u64, u64, bool)>) -> Props {
    let target = Target::Paths(paths.to_vec());
    let first = paths.first().cloned().unwrap_or_default();
    let tilde = |p: &Path| crate::info::tilde(p, home);
    let any_dir = paths.iter().any(|p| p.symlink_metadata().map(|m| m.is_dir()).unwrap_or(false));
    let mut facts = Vec::new();
    let file_bytes: u64 = paths.iter().filter_map(|p| p.symlink_metadata().ok()).filter(|m| !m.is_dir()).map(|m| m.len()).sum();
    let size = |facts: &mut Vec<Fact>| match counted {
        Some((d, f, b, done)) => {
            let total = b + file_bytes;
            facts.push(fact(tr("Size"), if done { size_value(total) } else { trf("at least {size}", &[("size", &human_size(total))]) }));
            if any_dir {
                facts.push(fact(tr("Contents"), if done { contents_line(d, f) } else { trf("at least {count}", &[("count", &contents_line(d, f))]) }));
            }
        }
        None if any_dir => facts.push(fact(tr("Size"), tr("Counting\u{2026}"))),
        None => facts.push(fact(tr("Size"), size_value(file_bytes))),
    };
    if paths.len() > 1 {
        let title = trn("{n} item|{n} items", paths.len() as u64);
        size(&mut facts);
        if let Some(parent) = first.parent() {
            facts.push(mono(tr("Location"), tilde(parent)));
        }
        return Props { target, title, subtitle: tr("Selection").into(), usage: None, facts, counting: any_dir && counted.is_none(), kind: crate::kind::Kind::Generic, is_dir: false };
    }
    let name = first.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| first.display().to_string());
    let lm = first.symlink_metadata().ok();
    let is_dir = first.is_dir();
    let kind = if is_dir { crate::kind::Kind::Folder } else { crate::kind::from_name(&name).unwrap_or(crate::kind::Kind::Generic) };
    let subtitle = kind.label_for(&name, is_dir);
    size(&mut facts);
    if let Some(parent) = first.parent() {
        facts.push(mono(tr("Location"), tilde(parent)));
    }
    if lm.as_ref().is_some_and(|m| m.file_type().is_symlink()) {
        if let Ok(t) = std::fs::read_link(&first) {
            facts.push(mono(tr("Link to"), t.display().to_string()));
        }
    }
    if let Some(m) = &lm {
        if let Some(v) = when(m.modified()) {
            facts.push(fact(tr("Modified"), v));
        }
        if let Some(v) = when(m.created()) {
            facts.push(fact(tr("Created"), v));
        }
        if let Some(v) = when(m.accessed()) {
            facts.push(fact(tr("Opened"), v));
        }
        facts.push(mono(tr("Permissions"), format!("{}  {}", mode_string(m.permissions().mode()), user_name(m.uid()))));
    }
    if !is_dir {
        if let Some(mime) = crate::thumbnailers::mime_for(&name) {
            facts.push(mono(tr("Type"), mime));
        }
    }
    Props { target, title: name, subtitle, usage: None, facts, counting: any_dir && counted.is_none(), kind, is_dir }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_digits_and_usage() {
        assert_eq!(mode_string(0o755), "rwxr-xr-x");
        assert_eq!(mode_string(0o640), "rw-r-----");
        assert_eq!(group_digits(1234567), "1,234,567");
        assert_eq!(group_digits(999), "999");
        assert_eq!(usage_line(400_000_000_000, 1_000_000_000_000), "400 GB used \u{b7} 600 GB free \u{b7} 1 TB total");
    }

    #[test]
    fn disk_facts() {
        let info = DiskInfo {
            mount: "/run/media/u/STICK".into(),
            device: "/dev/sdb1".into(),
            fstype: "vfat".into(),
            label: Some("STICK".into()),
            model: Some("Cruzer Blade".into()),
            connection: Some("USB"),
            media: Some("SSD"),
            removable: true,
            free: 6_000_000_000,
            total: 16_000_000_000,
            ..Default::default()
        };
        let p = disk_props(&info, "STICK", None);
        assert_eq!(p.subtitle, "Removable disk");
        assert!(!p.facts.iter().any(|f| f.label == "Encryption"));
        assert_eq!(p.usage, Some((10_000_000_000, 16_000_000_000)));
        let get = |l: &str| p.facts.iter().find(|f| f.label == l).map(|f| f.value.clone());
        assert_eq!(get("Used").as_deref(), Some("10 GB (63 %)"));
        assert_eq!(get("Connection").as_deref(), Some("USB \u{b7} SSD"));
        assert_eq!(get("Access").as_deref(), Some("Read and write"));
        assert!(p.facts.iter().find(|f| f.label == "Device").unwrap().mono);
    }

    #[test]
    fn encrypted_disks_say_so() {
        let (mut blocks, drives) = crate::udisks::tests::owner_blocks();
        let locked = crate::udisks::volumes(&blocks, &drives).pop().unwrap();
        let p = volume_props(&locked, &locked.name);
        let get = |p: &Props, l: &str| p.facts.iter().find(|f| f.label == l).map(|f| f.value.clone());
        assert_eq!(get(&p, "Encryption").as_deref(), Some("Encrypted (LUKS2), locked"));
        assert_eq!(get(&p, "Mount point").as_deref(), Some("Not mounted (locked)"));
        assert_eq!(get(&p, "Model").as_deref(), Some("SanDisk Ultra Trek"));
        assert_eq!((p.subtitle.as_str(), p.usage), ("Removable disk", None));
        crate::udisks::tests::unlock_stick(&mut blocks, Some("/run/media/u/KEYS"));
        let open = crate::udisks::volumes(&blocks, &drives).into_iter().find(|v| v.crypto.is_some()).unwrap();
        let info = DiskInfo { mount: "/run/media/u/KEYS".into(), device: "/dev/dm-0".into(), fstype: "ext4".into(), total: 10, free: 5, ..Default::default() };
        let p = disk_props(&info, "KEYS", Some(&open));
        assert_eq!(get(&p, "Encryption").as_deref(), Some("Encrypted (LUKS2), unlocked"));
        assert_eq!(p.subtitle, "Removable disk", "the volume knows the stick is removable though dm-0 does not");
    }

    #[test]
    fn file_and_folder_facts() {
        let d = crate::ops::testutil::tempdir("props");
        std::fs::create_dir_all(d.join("dir/sub")).unwrap();
        std::fs::write(d.join("dir/a.txt"), "12345").unwrap();
        std::fs::write(d.join("dir/sub/b.bin"), vec![0u8; 2000]).unwrap();
        std::fs::write(d.join("photo.png"), vec![0u8; 1500]).unwrap();
        let home = d.clone();
        let p = path_props(&[d.join("photo.png")], &home, None);
        let get = |p: &Props, l: &str| p.facts.iter().find(|f| f.label == l).map(|f| f.value.clone());
        assert_eq!(p.title, "photo.png");
        assert_eq!(get(&p, "Size").as_deref(), Some("1.5 KB (1,500 bytes)"));
        assert_eq!(get(&p, "Location").as_deref(), Some("~"));
        assert!(!p.counting);
        // a folder: counting first, then the counted contents
        let p = path_props(&[d.join("dir")], &home, None);
        assert!(p.counting && get(&p, "Size").as_deref() == Some("Counting\u{2026}"));
        let c = count(&[d.join("dir")], Duration::from_secs(5));
        assert_eq!(c, (1, 2, 2005, true));
        let p = path_props(&[d.join("dir")], &home, Some(c));
        assert_eq!(get(&p, "Contents").as_deref(), Some("1 folder, 2 files"));
        assert_eq!(get(&p, "Size").as_deref(), Some("2 KB (2,005 bytes)"));
        // two items
        let p = path_props(&[d.join("dir"), d.join("photo.png")], &home, Some(c));
        assert_eq!(p.title, "2 items");
        assert_eq!(get(&p, "Size").as_deref(), Some("3.5 KB (3,505 bytes)"));
        std::fs::remove_dir_all(d).unwrap();
    }
}
