//! What Files knows about a mounted disk, for its Properties and its menu: the mount's source and filesystem from
//! `/proc/self/mountinfo`, size from statvfs, label and UUID from `/dev/disk/by-*`, model, connection (NVMe, SATA,
//! USB, SD card) and SSD/HDD from sysfs. All plain file reads, done on a worker.
//!
//! Unmount and Eject go through UDisks2 (`udisksctl`, which asks polkit like the desktop's own device menu does)
//! behind [`DiskControl`], so tests drive a mock and never touch a real disk.
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DiskInfo {
    pub mount: PathBuf,
    /// The mount's source, e.g. `/dev/nvme0n1p3` (or `server:/export` for a network mount).
    pub device: String,
    pub fstype: String,
    pub read_only: bool,
    pub label: Option<String>,
    pub uuid: Option<String>,
    /// The whole disk the device is on, e.g. `/dev/nvme0n1`.
    pub disk: Option<String>,
    pub model: Option<String>,
    pub connection: Option<&'static str>,
    pub media: Option<&'static str>,
    pub removable: bool,
    pub free: u64,
    pub total: u64,
}

/// The mountinfo line for `mount`: (source, fstype, read-only).
pub fn mount_entry(mountinfo: &str, mount: &Path) -> Option<(String, String, bool)> {
    let want = mount.to_string_lossy();
    let mut found = None;
    for line in mountinfo.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let Some(sep) = f.iter().position(|x| *x == "-") else { continue };
        if f.len() < sep + 4 || f.len() < 6 || crate::places::unescape(f[4]) != want {
            continue;
        }
        let ro = f[5].split(',').any(|o| o == "ro") || f[sep + 3].split(',').any(|o| o == "ro");
        // the last line for a mount point is the one on top
        found = Some((crate::places::unescape(f[sep + 2]), f[sep + 1].to_string(), ro));
    }
    found
}

/// How a disk is attached, from its resolved sysfs path.
pub fn connection_of(sys_path: &str) -> Option<&'static str> {
    if sys_path.contains("/usb") {
        Some("USB")
    } else if sys_path.contains("/nvme/") {
        Some("NVMe")
    } else if sys_path.contains("/mmc") {
        Some("SD card")
    } else if sys_path.contains("/ata") {
        Some("SATA")
    } else if sys_path.contains("/virtio") {
        Some("Virtual")
    } else {
        None
    }
}

/// The whole disk's name for a block device name (`nvme0n1p3` -> `nvme0n1`, `sdb` -> `sdb`; a device-mapper or
/// LUKS volume -> the disk under it), read from `sys` (`/sys` in the app).
pub fn whole_disk(sys: &Path, dev: &str) -> Option<String> {
    let class = sys.join("class/block").join(dev);
    if !class.exists() {
        return None;
    }
    // a device-mapper volume (LUKS, LVM): follow its first slave
    if let Some(slave) = std::fs::read_dir(class.join("slaves")).ok().and_then(|mut rd| rd.next()).and_then(|e| e.ok()) {
        return whole_disk(sys, &slave.file_name().to_string_lossy());
    }
    if class.join("partition").exists() {
        let real = std::fs::canonicalize(&class).ok()?;
        return real.parent()?.file_name().map(|n| n.to_string_lossy().into_owned());
    }
    Some(dev.to_string())
}

/// The by-label / by-uuid name that points at `dev` (`/dev/disk/by-label/data -> ../../sda1`).
fn by_link(dir: &Path, dev: &str) -> Option<String> {
    let rd = std::fs::read_dir(dir).ok()?;
    for e in rd.flatten() {
        let target = std::fs::read_link(e.path()).ok()?;
        if target.file_name().is_some_and(|n| n == dev) {
            // udev escapes spaces and slashes as \x20 / \x2f
            return Some(e.file_name().to_string_lossy().replace("\\x20", " ").replace("\\x2f", "/"));
        }
    }
    None
}

/// Everything above for a mount point. `sys` and `dev_disk` are `/sys` and `/dev/disk` in the app.
pub fn disk_info_in(mountinfo: &str, sys: &Path, dev_disk: &Path, mount: &Path) -> Option<DiskInfo> {
    let (device, fstype, read_only) = mount_entry(mountinfo, mount)?;
    let mut info = DiskInfo { mount: mount.to_path_buf(), device: device.clone(), fstype, read_only, ..Default::default() };
    if let Some((free, total)) = crate::places::space(mount) {
        (info.free, info.total) = (free, total);
    }
    let Some(dev) = device.strip_prefix("/dev/") else { return Some(info) };
    // /dev/mapper/name -> dm-N
    let dev = std::fs::canonicalize(&device).ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| dev.to_string());
    info.label = by_link(&dev_disk.join("by-label"), &dev);
    info.uuid = by_link(&dev_disk.join("by-uuid"), &dev);
    if let Some(disk) = whole_disk(sys, &dev) {
        let block = sys.join("block").join(&disk);
        let read = |p: &str| std::fs::read_to_string(block.join(p)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        info.model = read("device/model").or_else(|| read("device/name"));
        let real = std::fs::canonicalize(&block).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        info.connection = connection_of(&real);
        info.media = read("queue/rotational").map(|r| if r == "1" { "HDD" } else { "SSD" });
        info.removable = read("removable").as_deref() == Some("1") || info.connection == Some("USB");
        info.disk = Some(format!("/dev/{disk}"));
    }
    Some(info)
}

pub fn disk_info(mount: &Path) -> Option<DiskInfo> {
    let mi = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
    disk_info_in(&mi, Path::new("/sys"), Path::new("/dev/disk"), mount)
}

/// Unmounting and powering off, so tests can stand in for UDisks2.
pub trait DiskControl: Send + Sync {
    fn unmount(&self, device: &str) -> Result<(), String>;
    fn power_off(&self, disk: &str) -> Result<(), String>;
}

/// The real one: `udisksctl` (UDisks2; polkit decides, as for the desktop's own device menu).
pub struct Udisks;

impl Udisks {
    fn run(args: &[&str]) -> Result<(), String> {
        let out = std::process::Command::new("udisksctl").args(args).stdin(std::process::Stdio::null()).output().map_err(|e| format!("udisksctl: {e}"))?;
        if out.status.success() {
            return Ok(());
        }
        let err = String::from_utf8_lossy(&out.stderr);
        // "Error unmounting /dev/sdb1: GDBus.Error:org.freedesktop.UDisks2.Error.DeviceBusy: target is busy" -> the tail
        let msg = err.lines().find(|l| !l.trim().is_empty()).unwrap_or("failed").rsplit(": ").next().unwrap_or("failed").trim().to_string();
        Err(msg)
    }
}

impl DiskControl for Udisks {
    fn unmount(&self, device: &str) -> Result<(), String> {
        Self::run(&["unmount", "--no-user-interaction", "-b", device])
    }
    fn power_off(&self, disk: &str) -> Result<(), String> {
        Self::run(&["power-off", "--no-user-interaction", "-b", disk])
    }
}

/// Unmount a removable disk's volume, and for Eject also power its drive off (safe to pull out). Refuses anything
/// that is not removable: the menu offers these only for removable disks, and this keeps it so.
pub fn unmount(ctl: &dyn DiskControl, info: &DiskInfo, eject: bool) -> Result<String, String> {
    if !info.removable || !info.device.starts_with("/dev/") {
        return Err("Only removable disks can be unmounted here".into());
    }
    ctl.unmount(&info.device)?;
    let name = info.label.clone().unwrap_or_else(|| info.mount.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    if eject {
        if let Some(disk) = &info.disk {
            ctl.power_off(disk)?;
        }
        return Ok(format!("\u{201C}{name}\u{201D} can be removed"));
    }
    Ok(format!("\u{201C}{name}\u{201D} unmounted"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn mount_lines() {
        let mi = "44 1 0:38 /@ / rw,noatime shared:1 - btrfs /dev/nvme0n1p2 rw,compress=zstd:3\n\
                  90 44 8:17 / /run/media/u/My\\040Stick rw,nosuid - vfat /dev/sdb1 rw,uid=1000\n\
                  91 44 8:33 / /mnt/cd ro,nosuid - iso9660 /dev/sr0 ro\n";
        assert_eq!(mount_entry(mi, Path::new("/")), Some(("/dev/nvme0n1p2".into(), "btrfs".into(), false)));
        assert_eq!(mount_entry(mi, Path::new("/run/media/u/My Stick")), Some(("/dev/sdb1".into(), "vfat".into(), false)));
        assert_eq!(mount_entry(mi, Path::new("/mnt/cd")).map(|m| m.2), Some(true));
        assert_eq!(mount_entry(mi, Path::new("/nowhere")), None);
    }

    #[test]
    fn connections() {
        assert_eq!(connection_of("/sys/devices/pci0000:00/0000:00:02.2/0000:0f:00.0/nvme/nvme0/nvme0n1"), Some("NVMe"));
        assert_eq!(connection_of("/sys/devices/pci0000:00/0000:0e:00.0/ata1/host0/target0:0:0/0:0:0:0/block/sda"), Some("SATA"));
        assert_eq!(connection_of("/sys/devices/pci0000:00/0000:00:14.0/usb2/2-1/2-1:1.0/host6/target6:0:0/6:0:0:0/block/sdb"), Some("USB"));
        assert_eq!(connection_of("/sys/devices/platform/mmc0/mmc0:0001/block/mmcblk0"), Some("SD card"));
    }

    #[test]
    fn whole_disk_of_a_partition_and_of_a_luks_volume() {
        let d = crate::ops::testutil::tempdir("sysfs");
        let real = d.join("devices/pci/usb1/block/sdb");
        std::fs::create_dir_all(real.join("sdb1")).unwrap();
        std::fs::write(real.join("sdb1/partition"), "1").unwrap();
        std::fs::create_dir_all(d.join("devices/virtual/block/dm-0/slaves")).unwrap();
        std::fs::create_dir_all(d.join("class/block")).unwrap();
        std::os::unix::fs::symlink(&real, d.join("class/block/sdb")).unwrap();
        std::os::unix::fs::symlink(real.join("sdb1"), d.join("class/block/sdb1")).unwrap();
        std::os::unix::fs::symlink(d.join("devices/virtual/block/dm-0"), d.join("class/block/dm-0")).unwrap();
        std::os::unix::fs::symlink(real.join("sdb1"), d.join("devices/virtual/block/dm-0/slaves/sdb1")).unwrap();
        assert_eq!(whole_disk(&d, "sdb1").as_deref(), Some("sdb"));
        assert_eq!(whole_disk(&d, "sdb").as_deref(), Some("sdb"));
        assert_eq!(whole_disk(&d, "dm-0").as_deref(), Some("sdb"));
        assert_eq!(whole_disk(&d, "nope"), None);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[derive(Default)]
    struct Mock {
        calls: Mutex<Vec<String>>,
        busy: bool,
    }
    impl DiskControl for Mock {
        fn unmount(&self, device: &str) -> Result<(), String> {
            self.calls.lock().unwrap().push(format!("unmount {device}"));
            if self.busy { Err("target is busy".into()) } else { Ok(()) }
        }
        fn power_off(&self, disk: &str) -> Result<(), String> {
            self.calls.lock().unwrap().push(format!("power-off {disk}"));
            Ok(())
        }
    }

    #[test]
    fn unmount_and_eject_through_the_control() {
        let stick = DiskInfo { mount: "/run/media/u/STICK".into(), device: "/dev/sdb1".into(), disk: Some("/dev/sdb".into()), removable: true, label: Some("STICK".into()), ..Default::default() };
        let m = Mock::default();
        assert_eq!(unmount(&m, &stick, false).unwrap(), "\u{201C}STICK\u{201D} unmounted");
        assert_eq!(unmount(&m, &stick, true).unwrap(), "\u{201C}STICK\u{201D} can be removed");
        assert_eq!(*m.calls.lock().unwrap(), ["unmount /dev/sdb1", "unmount /dev/sdb1", "power-off /dev/sdb"]);
        // busy: the error comes back, nothing is powered off
        let busy = Mock { busy: true, ..Default::default() };
        assert_eq!(unmount(&busy, &stick, true), Err("target is busy".into()));
        assert_eq!(*busy.calls.lock().unwrap(), ["unmount /dev/sdb1"]);
        // a fixed disk is refused before any call
        let fixed = DiskInfo { removable: false, ..stick.clone() };
        let m = Mock::default();
        assert!(unmount(&m, &fixed, false).is_err());
        assert!(m.calls.lock().unwrap().is_empty());
    }
}
