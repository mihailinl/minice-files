//! Disks the way the desktop's own device list sees them: UDisks2 over D-Bus. Gives the sidebar what
//! `/proc/self/mountinfo` cannot: removable drives that are not mounted and locked LUKS containers, plus the volume
//! behind every mounted disk (encryption, drive, whether it can be ejected).
//!
//! - [`Block`] / [`Drive`]: the UDisks objects' properties Files reads (`bus` fills them from GetManagedObjects).
//! - [`volumes`]: which of them the sidebar shows, as [`Volume`]s (hides what Dolphin hides: system partitions that
//!   are not mounted, swap, loop, zram, the ESP, partition tables).
//! - [`DiskBus`]: Mount, Unmount, Unlock, Lock, PowerOff, Eject. The real one is `bus::Bus`; tests use a mock or a
//!   fake UDisks2 on a private bus (`fake`), never the system bus.
//! - [`open`], [`unmount`], [`lock`], [`eject`]: the steps a click or a menu item takes, over any [`DiskBus`].
//!
//! The passphrase is a [`Secret`]: zeroed when dropped, never printed.
pub mod bus;
#[cfg(test)]
mod fake;

use crate::lang::{tr, trf, trk};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const ROOT: &str = "/";
/// GPT type of an EFI system partition; MBR uses type 0xef.
const ESP_GPT: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";

/// A passphrase: the bytes are overwritten with zeros when it is dropped (every clone too), and `Debug` never shows
/// them. What it cannot reach: the copy D-Bus serialises into its message buffer, and the text field's own
/// grapheme copy while the dialog is open.
#[derive(Clone, Default)]
pub struct Secret(zeroize::Zeroizing<String>);

impl Secret {
    pub fn new(s: String) -> Self {
        Self(zeroize::Zeroizing::new(s))
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// One `org.freedesktop.UDisks2.Block` object with the interfaces beside it that matter here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Block {
    pub object: String,
    pub device: String,
    pub label: String,
    pub uuid: String,
    pub id_type: String,
    pub id_usage: String,
    pub id_version: String,
    pub hint_ignore: bool,
    pub hint_system: bool,
    pub hint_name: String,
    /// the drive object, `/` for none (device-mapper, zram)
    pub drive: String,
    /// for a LUKS cleartext device: its container's object
    pub crypto_backing: String,
    pub size: u64,
    pub read_only: bool,
    /// `Filesystem` interface: its mount points
    pub filesystem: Option<Vec<PathBuf>>,
    /// `Encrypted` interface: the cleartext device's object (`/` while locked)
    pub encrypted: Option<String>,
    /// `Partition` interface: its type (GPT GUID or MBR `0x..`)
    pub partition_type: Option<String>,
    pub swap: bool,
    pub is_loop: bool,
}

/// One `org.freedesktop.UDisks2.Drive`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drive {
    pub object: String,
    pub vendor: String,
    pub model: String,
    pub connection_bus: String,
    pub removable: bool,
    pub media_removable: bool,
    pub ejectable: bool,
    pub can_power_off: bool,
    pub sort_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VolState {
    Mounted(PathBuf),
    Unmounted,
    Locked,
}

/// A LUKS container behind a volume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crypto {
    pub container: String,
    pub device: String,
    /// "LUKS2"
    pub version: String,
}

/// Something the sidebar shows as a disk.
#[derive(Debug, Clone, PartialEq)]
pub struct Volume {
    pub name: String,
    /// the block with the filesystem (the cleartext block of an unlocked LUKS volume); empty while locked
    pub fs_object: String,
    /// that block's device (the container's while locked)
    pub device: String,
    pub crypto: Option<Crypto>,
    pub state: VolState,
    pub drive: Option<Drive>,
    /// a system partition: shown only when mountinfo shows its mount; never unmounted, locked or ejected from here
    pub system: bool,
    pub removable: bool,
    pub fstype: String,
    pub label: String,
    pub uuid: String,
    pub size: u64,
    pub read_only: bool,
}

impl Volume {
    pub fn mount_point(&self) -> Option<&Path> {
        match &self.state {
            VolState::Mounted(p) => Some(p),
            _ => None,
        }
    }
    /// Unmount / Lock / Eject are offered (never for system partitions).
    pub fn can_control(&self) -> bool {
        !self.system
    }
    pub fn can_eject(&self) -> bool {
        self.can_control() && self.drive.as_ref().is_some_and(|d| d.can_power_off || d.ejectable)
    }
    /// Locked or unlocked LUKS: "Encrypted (LUKS2), unlocked".
    pub fn encryption_line(&self) -> Option<String> {
        let c = self.crypto.as_ref()?;
        let v = if c.version.is_empty() { "LUKS".to_string() } else { format!("LUKS{}", c.version.trim_start_matches("LUKS")) };
        Some(if self.state == VolState::Locked { trf("Encrypted ({v}), locked", &[("v", &v)]) } else { trf("Encrypted ({v}), unlocked", &[("v", &v)]) })
    }
    /// "Ultra Trek" or "SanDisk Ultra Trek".
    pub fn model(&self) -> Option<String> {
        let d = self.drive.as_ref()?;
        let m = [d.vendor.trim(), d.model.trim()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        (!m.is_empty()).then_some(m)
    }
    pub fn connection(&self) -> Option<&'static str> {
        match self.drive.as_ref()?.connection_bus.as_str() {
            "usb" => Some("USB"),
            "sdio" => Some(tr("SD card")),
            "ieee1394" => Some("FireWire"),
            _ => None,
        }
    }
}

fn is_esp(b: &Block) -> bool {
    b.partition_type.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(ESP_GPT) || t.eq_ignore_ascii_case("0xef"))
}

fn hidden(b: &Block) -> bool {
    b.hint_ignore || b.swap || b.is_loop || b.id_type == "swap" || b.device.starts_with("/dev/loop") || b.device.starts_with("/dev/zram") || b.device.starts_with("/dev/ram") || is_esp(b) || b.id_type == "squashfs"
}

/// The sidebar's disks among UDisks' objects. A LUKS container shows as one row: locked, or the filesystem inside it
/// once unlocked. A system partition comes back with `system` set (mounted ones get attached to mountinfo's rows;
/// others are hidden by [`crate::places::merge_devices`]).
pub fn volumes(blocks: &[Block], drives: &[Drive]) -> Vec<Volume> {
    let drive = |o: &str| drives.iter().find(|d| d.object == o).cloned();
    let mut out: Vec<(String, Volume)> = Vec::new();
    for b in blocks {
        if hidden(b) || b.crypto_backing != ROOT && !b.crypto_backing.is_empty() {
            // a cleartext block is shown through its container
            continue;
        }
        let d = drive(&b.drive);
        let removable = d.as_ref().is_some_and(|d| d.removable || d.media_removable || d.ejectable || matches!(d.connection_bus.as_str(), "usb" | "sdio"));
        let size_name = |what: &'static str| trf(what, &[("size", &crate::places::human_size(b.size))]);
        let vol = if let Some(clear) = &b.encrypted {
            let crypto = Some(Crypto { container: b.object.clone(), device: b.device.clone(), version: b.id_version.clone() });
            match blocks.iter().find(|c| &c.object == clear && clear != ROOT) {
                Some(c) => {
                    let mounted = c.filesystem.as_ref().and_then(|m| m.first().cloned());
                    let name = [&c.label, &b.label, &b.hint_name].into_iter().find(|s| !s.is_empty()).cloned().unwrap_or_else(|| size_name(trk!("{size} Encrypted Drive")));
                    Volume {
                        name,
                        fs_object: c.object.clone(),
                        device: c.device.clone(),
                        crypto,
                        state: mounted.map(VolState::Mounted).unwrap_or(VolState::Unmounted),
                        drive: d,
                        system: b.hint_system,
                        removable,
                        fstype: c.id_type.clone(),
                        label: c.label.clone(),
                        uuid: c.uuid.clone(),
                        size: c.size,
                        read_only: c.read_only,
                    }
                }
                None => Volume {
                    name: [&b.label, &b.hint_name].into_iter().find(|s| !s.is_empty()).cloned().unwrap_or_else(|| size_name(trk!("{size} Encrypted Drive"))),
                    fs_object: String::new(),
                    device: b.device.clone(),
                    crypto,
                    state: VolState::Locked,
                    drive: d,
                    system: b.hint_system,
                    removable,
                    fstype: b.id_type.clone(),
                    label: b.label.clone(),
                    uuid: b.uuid.clone(),
                    size: b.size,
                    read_only: b.read_only,
                },
            }
        } else if let Some(mounts) = &b.filesystem {
            if b.id_usage != "filesystem" && !b.id_usage.is_empty() {
                continue;
            }
            Volume {
                name: [&b.label, &b.hint_name].into_iter().find(|s| !s.is_empty()).cloned().unwrap_or_else(|| size_name(trk!("{size} Volume"))),
                fs_object: b.object.clone(),
                device: b.device.clone(),
                crypto: None,
                state: mounts.first().cloned().map(VolState::Mounted).unwrap_or(VolState::Unmounted),
                drive: d,
                system: b.hint_system,
                removable,
                fstype: b.id_type.clone(),
                label: b.label.clone(),
                uuid: b.uuid.clone(),
                size: b.size,
                read_only: b.read_only,
            }
        } else {
            continue;
        };
        let key = vol.drive.as_ref().map(|d| d.sort_key.clone()).unwrap_or_default();
        out.push((format!("{key}\u{0}{}", vol.device), vol));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.into_iter().map(|(_, v)| v).collect()
}

/// Why a disk action failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BusError {
    /// Unlock: the passphrase does not open it
    WrongPassphrase,
    /// the authentication prompt was dismissed
    Cancelled,
    /// a locked volume was opened without a passphrase (the dialog asks for one)
    NeedPassphrase,
    /// the cleartext device has no filesystem interface yet (UDisks still probing it)
    NotReady,
    /// "target is busy" and anything else, as UDisks words it
    Failed(String),
}

impl std::fmt::Display for BusError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BusError::WrongPassphrase => f.write_str(tr("Wrong passphrase")),
            BusError::Cancelled => f.write_str(tr("Cancelled")),
            BusError::NeedPassphrase => f.write_str(tr("A passphrase is needed")),
            BusError::NotReady => f.write_str(tr("The disk is not ready yet")),
            BusError::Failed(m) => f.write_str(m),
        }
    }
}

/// UDisks2's disk methods, so tests can stand in for the system.
pub trait DiskBus: Send + Sync {
    /// The disks to show, read fresh (GetManagedObjects).
    fn volumes(&self) -> Result<Vec<Volume>, BusError>;
    /// `Filesystem.Mount` on `fs_object`: the mount point.
    fn mount(&self, fs_object: &str) -> Result<PathBuf, BusError>;
    fn unmount(&self, fs_object: &str) -> Result<(), BusError>;
    /// `Encrypted.Unlock`: the cleartext block's object.
    fn unlock(&self, container: &str, pass: &Secret) -> Result<String, BusError>;
    fn lock(&self, container: &str) -> Result<(), BusError>;
    fn power_off(&self, drive: &str) -> Result<(), BusError>;
    fn eject(&self, drive: &str) -> Result<(), BusError>;
}

/// Mount `fs_object`; while UDisks is still probing a just-unlocked device, try again for up to two seconds.
fn mount_when_ready(bus: &dyn DiskBus, fs_object: &str, pause: Duration) -> Result<PathBuf, BusError> {
    let mut tries = 0;
    loop {
        match bus.mount(fs_object) {
            Err(BusError::NotReady) if tries < 20 => {
                tries += 1;
                std::thread::sleep(pause);
            }
            r => return r,
        }
    }
}

/// A click on a disk: its mount point, mounting it first, unlocking it first (with `pass`) when it is locked.
pub fn open(bus: &dyn DiskBus, vol: &Volume, pass: Option<&Secret>) -> Result<PathBuf, BusError> {
    open_with(bus, vol, pass, Duration::from_millis(100))
}

fn open_with(bus: &dyn DiskBus, vol: &Volume, pass: Option<&Secret>, pause: Duration) -> Result<PathBuf, BusError> {
    match &vol.state {
        VolState::Mounted(p) => Ok(p.clone()),
        VolState::Unmounted => mount_when_ready(bus, &vol.fs_object, pause),
        VolState::Locked => {
            let crypto = vol.crypto.as_ref().ok_or_else(|| BusError::Failed(tr("Not an encrypted disk").into()))?;
            let pass = pass.filter(|p| !p.is_empty()).ok_or(BusError::NeedPassphrase)?;
            let clear = bus.unlock(&crypto.container, pass)?;
            mount_when_ready(bus, &clear, pause)
        }
    }
}

fn refuse_system(vol: &Volume) -> Result<(), BusError> {
    if vol.can_control() {
        Ok(())
    } else {
        Err(BusError::Failed(tr("System disks are not unmounted here").into()))
    }
}

pub fn unmount(bus: &dyn DiskBus, vol: &Volume) -> Result<String, BusError> {
    refuse_system(vol)?;
    if vol.mount_point().is_some() {
        bus.unmount(&vol.fs_object)?;
    }
    Ok(trf("\u{201C}{name}\u{201D} unmounted", &[("name", &vol.name)]))
}

/// Unmount, then lock the LUKS container.
pub fn lock(bus: &dyn DiskBus, vol: &Volume) -> Result<String, BusError> {
    refuse_system(vol)?;
    let crypto = vol.crypto.as_ref().ok_or_else(|| BusError::Failed(tr("Not an encrypted disk").into()))?;
    if vol.mount_point().is_some() {
        bus.unmount(&vol.fs_object)?;
    }
    if vol.state != VolState::Locked {
        bus.lock(&crypto.container)?;
    }
    Ok(trf("\u{201C}{name}\u{201D} locked", &[("name", &vol.name)]))
}

/// Unmount, lock, then power the drive off (or eject its medium): safe to pull out.
pub fn eject(bus: &dyn DiskBus, vol: &Volume) -> Result<String, BusError> {
    refuse_system(vol)?;
    let drive = vol.drive.as_ref().filter(|d| d.can_power_off || d.ejectable).ok_or_else(|| BusError::Failed(tr("This disk cannot be ejected").into()))?;
    if vol.mount_point().is_some() {
        bus.unmount(&vol.fs_object)?;
    }
    if let Some(c) = &vol.crypto {
        if vol.state != VolState::Locked {
            bus.lock(&c.container)?;
        }
    }
    if drive.can_power_off {
        bus.power_off(&drive.object)?;
    } else {
        bus.eject(&drive.object)?;
    }
    Ok(trf("\u{201C}{name}\u{201D} can be removed", &[("name", &vol.name)]))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Mutex;

    pub fn stick_drive() -> Drive {
        Drive { object: "/org/freedesktop/UDisks2/drives/Stick".into(), vendor: "SanDisk".into(), model: "Ultra Trek".into(), connection_bus: "usb".into(), removable: true, media_removable: true, ejectable: true, can_power_off: true, sort_key: "01hotplug/1".into() }
    }

    /// The owner's machine as UDisks shows it (read with busctl, 2026-12-11), with the LUKS stick locked.
    pub fn owner_blocks() -> (Vec<Block>, Vec<Drive>) {
        let bd = |n: &str| format!("/org/freedesktop/UDisks2/block_devices/{n}");
        let nvme = Drive { object: "/org/freedesktop/UDisks2/drives/WD".into(), model: "WD_BLACK SN7100 1TB".into(), sort_key: "00coldplug/00fixed/nvme0n1".into(), ..Default::default() };
        let sata = Drive { object: "/org/freedesktop/UDisks2/drives/Samsung".into(), model: "Samsung SSD 860 EVO 1TB".into(), connection_bus: String::new(), sort_key: "00coldplug/00fixed/sda".into(), ..Default::default() };
        let fs = |n: &str, label: &str, t: &str, mounts: &[&str], drive: &Drive, system: bool, ptype: &str| Block {
            object: bd(n),
            device: format!("/dev/{n}"),
            label: label.into(),
            id_type: t.into(),
            id_usage: "filesystem".into(),
            hint_system: system,
            drive: drive.object.clone(),
            crypto_backing: ROOT.into(),
            size: 1 << 30,
            filesystem: Some(mounts.iter().map(PathBuf::from).collect()),
            partition_type: Some(ptype.into()),
            ..Default::default()
        };
        let linux = "0fc63daf-8483-4772-8e79-3d69d8477de4";
        let blocks = vec![
            Block { object: bd("nvme0n1"), device: "/dev/nvme0n1".into(), hint_system: true, drive: nvme.object.clone(), crypto_backing: ROOT.into(), ..Default::default() },
            Block { hint_ignore: true, ..fs("nvme0n1p1", "ESP", "vfat", &["/boot"], &nvme, true, ESP_GPT) },
            fs("nvme0n1p2", "cachyos", "btrfs", &["/", "/home", "/var/log"], &nvme, true, linux),
            fs("nvme0n1p3", "buildfs", "xfs", &["/home/u/buildfs"], &nvme, true, linux),
            fs("sda1", "data", "ext4", &["/mnt/data"], &sata, true, linux),
            Block {
                object: bd("sdc"),
                device: "/dev/sdc".into(),
                label: "MINICE-KEYS-LUKS".into(),
                id_type: "crypto_LUKS".into(),
                id_usage: "crypto".into(),
                id_version: "2".into(),
                drive: stick_drive().object,
                crypto_backing: ROOT.into(),
                size: 30_752_636_928,
                encrypted: Some(ROOT.into()),
                ..Default::default()
            },
            Block { object: bd("zram0"), device: "/dev/zram0".into(), id_type: "swap".into(), id_usage: "other".into(), hint_ignore: true, hint_system: true, drive: ROOT.into(), swap: true, ..Default::default() },
            Block { object: bd("loop0"), device: "/dev/loop0".into(), id_type: "squashfs".into(), id_usage: "filesystem".into(), drive: ROOT.into(), filesystem: Some(vec![]), is_loop: true, ..Default::default() },
        ];
        (blocks, vec![nvme, sata, stick_drive()])
    }

    /// The stick unlocked: a cleartext ext4 block, mounted or not.
    pub fn unlock_stick(blocks: &mut Vec<Block>, mount: Option<&str>) {
        let clear = "/org/freedesktop/UDisks2/block_devices/dm_2d0".to_string();
        for b in blocks.iter_mut() {
            if b.device == "/dev/sdc" {
                b.encrypted = Some(clear.clone());
            }
        }
        blocks.push(Block {
            object: clear,
            device: "/dev/dm-0".into(),
            label: "KEYS".into(),
            id_type: "ext4".into(),
            id_usage: "filesystem".into(),
            drive: ROOT.into(),
            crypto_backing: "/org/freedesktop/UDisks2/block_devices/sdc".into(),
            size: 30_000_000_000,
            filesystem: Some(mount.into_iter().map(PathBuf::from).collect()),
            ..Default::default()
        });
    }

    #[test]
    fn the_owners_disks_show_like_dolphin() {
        let (blocks, drives) = owner_blocks();
        let v = volumes(&blocks, &drives);
        let names: Vec<(&str, bool)> = v.iter().map(|v| (v.name.as_str(), v.system)).collect();
        // no ESP, zram, loop or whole disk; system partitions marked; the stick shown though it is not mounted
        assert_eq!(names, [("cachyos", true), ("buildfs", true), ("data", true), ("MINICE-KEYS-LUKS", false)]);
        let stick = &v[3];
        assert_eq!(stick.state, VolState::Locked);
        assert!(stick.removable && stick.can_eject() && stick.fs_object.is_empty());
        assert_eq!(stick.encryption_line().as_deref(), Some("Encrypted (LUKS2), locked"));
        assert_eq!(stick.model().as_deref(), Some("SanDisk Ultra Trek"));
        assert_eq!(stick.connection(), Some("USB"));
        assert_eq!(v[0].state, VolState::Mounted("/".into()));
        assert!(!v[1].can_control(), "system partitions are never unmounted from here");
    }

    #[test]
    fn an_unlocked_container_shows_its_filesystem_once() {
        let (mut blocks, drives) = owner_blocks();
        unlock_stick(&mut blocks, None);
        let v = volumes(&blocks, &drives);
        let stick: Vec<&Volume> = v.iter().filter(|v| v.crypto.is_some()).collect();
        assert_eq!(stick.len(), 1);
        let s = stick[0];
        assert_eq!((s.name.as_str(), s.fs_object.as_str(), &s.state), ("KEYS", "/org/freedesktop/UDisks2/block_devices/dm_2d0", &VolState::Unmounted));
        assert_eq!(s.drive.as_ref().map(|d| d.object.as_str()), Some("/org/freedesktop/UDisks2/drives/Stick"), "the drive comes from the container");
        assert_eq!(s.encryption_line().as_deref(), Some("Encrypted (LUKS2), unlocked"));
        let (mut blocks, drives) = owner_blocks();
        unlock_stick(&mut blocks, Some("/run/media/u/KEYS"));
        let v = volumes(&blocks, &drives);
        assert_eq!(v.iter().find(|v| v.crypto.is_some()).unwrap().state, VolState::Mounted("/run/media/u/KEYS".into()));
    }

    #[test]
    fn nameless_volumes_get_their_size() {
        let (mut blocks, drives) = owner_blocks();
        for b in &mut blocks {
            if b.device == "/dev/sdc" {
                b.label.clear();
            }
        }
        let v = volumes(&blocks, &drives);
        assert_eq!(v.last().unwrap().name, "30.8 GB Encrypted Drive");
    }

    #[test]
    fn secrets_do_not_print() {
        let s = Secret::new("correct horse".into());
        assert_eq!(format!("{s:?}"), "Secret(..)");
        assert_eq!(s.clone().expose(), "correct horse");
    }

    /// Records calls; answers like UDisks would for the stick.
    #[derive(Default)]
    pub struct Mock {
        pub calls: Mutex<Vec<String>>,
        pub pass: String,
        pub busy: bool,
        pub not_ready: Mutex<u32>,
    }

    impl DiskBus for Mock {
        fn volumes(&self) -> Result<Vec<Volume>, BusError> {
            Ok(Vec::new())
        }
        fn mount(&self, o: &str) -> Result<PathBuf, BusError> {
            self.calls.lock().unwrap().push(format!("mount {o}"));
            let mut n = self.not_ready.lock().unwrap();
            if *n > 0 {
                *n -= 1;
                return Err(BusError::NotReady);
            }
            Ok(PathBuf::from("/run/media/u/KEYS"))
        }
        fn unmount(&self, o: &str) -> Result<(), BusError> {
            self.calls.lock().unwrap().push(format!("unmount {o}"));
            if self.busy {
                Err(BusError::Failed("target is busy".into()))
            } else {
                Ok(())
            }
        }
        fn unlock(&self, c: &str, pass: &Secret) -> Result<String, BusError> {
            self.calls.lock().unwrap().push(format!("unlock {c}"));
            if pass.expose() == self.pass {
                Ok("/clear".into())
            } else {
                Err(BusError::WrongPassphrase)
            }
        }
        fn lock(&self, c: &str) -> Result<(), BusError> {
            self.calls.lock().unwrap().push(format!("lock {c}"));
            Ok(())
        }
        fn power_off(&self, d: &str) -> Result<(), BusError> {
            self.calls.lock().unwrap().push(format!("power-off {d}"));
            Ok(())
        }
        fn eject(&self, d: &str) -> Result<(), BusError> {
            self.calls.lock().unwrap().push(format!("eject {d}"));
            Ok(())
        }
    }

    fn calls(m: &Mock) -> Vec<String> {
        std::mem::take(&mut *m.calls.lock().unwrap())
    }

    #[test]
    fn opening_a_locked_stick_unlocks_then_mounts() {
        let (blocks, drives) = owner_blocks();
        let stick = volumes(&blocks, &drives).pop().unwrap();
        let m = Mock { pass: "correct horse".into(), ..Default::default() };
        assert_eq!(open(&m, &stick, None), Err(BusError::NeedPassphrase));
        assert_eq!(open(&m, &stick, Some(&Secret::default())), Err(BusError::NeedPassphrase));
        assert!(calls(&m).is_empty(), "no call without a passphrase");
        assert_eq!(open(&m, &stick, Some(&Secret::new("wrong".into()))), Err(BusError::WrongPassphrase));
        assert_eq!(calls(&m), ["unlock /org/freedesktop/UDisks2/block_devices/sdc"], "a wrong passphrase mounts nothing");
        *m.not_ready.lock().unwrap() = 2;
        assert_eq!(open_with(&m, &stick, Some(&Secret::new("correct horse".into())), Duration::ZERO), Ok(PathBuf::from("/run/media/u/KEYS")));
        assert_eq!(calls(&m), ["unlock /org/freedesktop/UDisks2/block_devices/sdc", "mount /clear", "mount /clear", "mount /clear"]);
    }

    #[test]
    fn unmount_lock_and_eject_take_the_steps_in_order() {
        let (mut blocks, drives) = owner_blocks();
        unlock_stick(&mut blocks, Some("/run/media/u/KEYS"));
        let stick = volumes(&blocks, &drives).into_iter().find(|v| v.crypto.is_some()).unwrap();
        let clear = "/org/freedesktop/UDisks2/block_devices/dm_2d0";
        let sdc = "/org/freedesktop/UDisks2/block_devices/sdc";
        let m = Mock::default();
        assert_eq!(unmount(&m, &stick).unwrap(), "\u{201C}KEYS\u{201D} unmounted");
        assert_eq!(calls(&m), [format!("unmount {clear}")]);
        assert_eq!(lock(&m, &stick).unwrap(), "\u{201C}KEYS\u{201D} locked");
        assert_eq!(calls(&m), [format!("unmount {clear}"), format!("lock {sdc}")]);
        assert_eq!(eject(&m, &stick).unwrap(), "\u{201C}KEYS\u{201D} can be removed");
        assert_eq!(calls(&m), [format!("unmount {clear}"), format!("lock {sdc}"), "power-off /org/freedesktop/UDisks2/drives/Stick".to_string()]);
        // busy: stops at the unmount
        let busy = Mock { busy: true, ..Default::default() };
        assert_eq!(eject(&busy, &stick), Err(BusError::Failed("target is busy".into())));
        assert_eq!(calls(&busy), [format!("unmount {clear}")]);
        // a drive that cannot power off ejects its medium
        let mut cd = stick.clone();
        cd.drive.as_mut().unwrap().can_power_off = false;
        cd.crypto = None;
        eject(&m, &cd).unwrap();
        assert_eq!(calls(&m), [format!("unmount {clear}"), "eject /org/freedesktop/UDisks2/drives/Stick".to_string()]);
    }

    #[test]
    fn system_partitions_are_refused_before_any_call() {
        let (blocks, drives) = owner_blocks();
        let m = Mock::default();
        for v in volumes(&blocks, &drives).iter().filter(|v| v.system) {
            assert!(unmount(&m, v).is_err() && eject(&m, v).is_err() && lock(&m, v).is_err());
        }
        assert!(calls(&m).is_empty());
    }
}
