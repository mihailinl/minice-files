//! A fake UDisks2 on a private dbus-daemon, shaped like the real one (object paths, interfaces, property names and
//! types read from the owner's system bus with busctl): a locked LUKS stick, a plain unmounted stick, a mounted
//! system partition and an ESP. `Bus::at(address)` talks to it exactly as it talks to the system's UDisks2, so the
//! D-Bus code runs for real without ever reaching a real disk.
//!
//! Unlock takes `PASS`; Mount makes a folder under the fixture root with a file in it; PowerOff removes the drive and
//! its blocks (a stick pulled out). `serve_for_session` (an ignored test) keeps one running for a vplasma session.
use super::bus::{ROOT_PATH, SERVICE};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

pub const PASS: &str = "correct horse battery";
pub const STICK: &str = "/org/freedesktop/UDisks2/block_devices/sdz";
pub const CLEAR: &str = "/org/freedesktop/UDisks2/block_devices/dm_2d9";
pub const PLAIN: &str = "/org/freedesktop/UDisks2/block_devices/sdy1";
pub const STICK_DRIVE: &str = "/org/freedesktop/UDisks2/drives/Fake_Trek_0001";
pub const PLAIN_DRIVE: &str = "/org/freedesktop/UDisks2/drives/Fake_Card_0002";

/// A private dbus-daemon (killed and its socket folder removed on drop).
pub struct Daemon {
    child: std::process::Child,
    dir: PathBuf,
    pub address: String,
}

impl Daemon {
    pub fn start(dir: PathBuf) -> Daemon {
        std::fs::create_dir_all(&dir).unwrap();
        let conf = dir.join("bus.conf");
        std::fs::write(
            &conf,
            format!(
                "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\" \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n\
                 <busconfig><type>session</type><listen>unix:dir={}</listen><auth>EXTERNAL</auth>\
                 <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>\n",
                dir.display()
            ),
        )
        .unwrap();
        let mut child = std::process::Command::new("dbus-daemon")
            .arg(format!("--config-file={}", conf.display()))
            .args(["--print-address=1", "--nofork", "--nopidfile"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("dbus-daemon");
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(child.stdout.take().unwrap()), &mut line).unwrap();
        Daemon { child, dir, address: line.trim().to_string() }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.UDisks2.Error")]
pub enum UdError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Failed(String),
    DeviceBusy(String),
}

/// What the fake saw (never the passphrase) and where it mounts.
#[derive(Default)]
pub struct State {
    pub calls: Vec<String>,
    pub root: PathBuf,
    /// Unmount answers "target is busy"
    pub busy: bool,
}

type Shared = Arc<Mutex<State>>;
type Options = HashMap<String, OwnedValue>;

fn ay(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.push(0);
    v
}

fn op(s: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(s).unwrap()
}

pub struct FakeBlock {
    device: String,
    label: String,
    id_type: String,
    id_usage: String,
    id_version: String,
    hint_system: bool,
    hint_ignore: bool,
    drive: String,
    backing: String,
    size: u64,
}

#[zbus::interface(name = "org.freedesktop.UDisks2.Block")]
impl FakeBlock {
    #[zbus(property)]
    fn device(&self) -> Vec<u8> {
        ay(&self.device)
    }
    #[zbus(property)]
    fn preferred_device(&self) -> Vec<u8> {
        ay(&self.device)
    }
    #[zbus(property)]
    fn id_label(&self) -> String {
        self.label.clone()
    }
    #[zbus(property, name = "IdUUID")]
    fn id_uuid(&self) -> String {
        "00000000-fake".into()
    }
    #[zbus(property)]
    fn id_type(&self) -> String {
        self.id_type.clone()
    }
    #[zbus(property)]
    fn id_usage(&self) -> String {
        self.id_usage.clone()
    }
    #[zbus(property)]
    fn id_version(&self) -> String {
        self.id_version.clone()
    }
    #[zbus(property)]
    fn hint_system(&self) -> bool {
        self.hint_system
    }
    #[zbus(property)]
    fn hint_ignore(&self) -> bool {
        self.hint_ignore
    }
    #[zbus(property)]
    fn hint_name(&self) -> String {
        String::new()
    }
    #[zbus(property)]
    fn drive(&self) -> OwnedObjectPath {
        op(&self.drive)
    }
    #[zbus(property)]
    fn crypto_backing_device(&self) -> OwnedObjectPath {
        op(&self.backing)
    }
    #[zbus(property)]
    fn size(&self) -> u64 {
        self.size
    }
    #[zbus(property)]
    fn read_only(&self) -> bool {
        false
    }
}

pub struct FakeFs {
    name: String,
    mounts: Vec<Vec<u8>>,
    state: Shared,
}

#[zbus::interface(name = "org.freedesktop.UDisks2.Filesystem")]
impl FakeFs {
    #[zbus(property)]
    fn mount_points(&self) -> Vec<Vec<u8>> {
        self.mounts.clone()
    }
    async fn mount(&mut self, _options: Options, #[zbus(signal_emitter)] em: SignalEmitter<'_>) -> Result<String, UdError> {
        let dir = {
            let mut s = self.state.lock().unwrap();
            s.calls.push(format!("mount {}", self.name));
            s.root.join(&self.name)
        };
        if !self.mounts.is_empty() {
            return Err(UdError::Failed(format!("Error mounting: {} is already mounted", self.name)));
        }
        std::fs::create_dir_all(&dir).map_err(|e| UdError::Failed(e.to_string()))?;
        let _ = std::fs::write(dir.join("hello.txt"), "a file on the fake disk\n");
        self.mounts = vec![ay(&dir.to_string_lossy())];
        self.mount_points_changed(&em).await?;
        Ok(dir.to_string_lossy().into_owned())
    }
    async fn unmount(&mut self, _options: Options, #[zbus(signal_emitter)] em: SignalEmitter<'_>) -> Result<(), UdError> {
        let busy = {
            let mut s = self.state.lock().unwrap();
            s.calls.push(format!("unmount {}", self.name));
            s.busy
        };
        if busy {
            return Err(UdError::DeviceBusy(format!("Error unmounting /dev/{}: target is busy", self.name)));
        }
        self.mounts.clear();
        self.mount_points_changed(&em).await?;
        Ok(())
    }
}

pub struct FakeCrypt {
    clear: String,
    state: Shared,
}

#[zbus::interface(name = "org.freedesktop.UDisks2.Encrypted")]
impl FakeCrypt {
    #[zbus(property)]
    fn cleartext_device(&self) -> OwnedObjectPath {
        op(&self.clear)
    }
    async fn unlock(&mut self, passphrase: String, _options: Options, #[zbus(object_server)] server: &zbus::ObjectServer, #[zbus(signal_emitter)] em: SignalEmitter<'_>) -> Result<OwnedObjectPath, UdError> {
        let state = self.state.clone();
        state.lock().unwrap().calls.push("unlock sdz".into());
        if passphrase != PASS {
            return Err(UdError::Failed("Error unlocking /dev/sdz: Failed to activate device: Incorrect passphrase.".into()));
        }
        if self.clear != "/" {
            return Err(UdError::Failed("Device /dev/sdz is already unlocked".into()));
        }
        let block = FakeBlock { device: "/dev/dm-9".into(), label: "KEYS".into(), id_type: "ext4".into(), id_usage: "filesystem".into(), id_version: "1.0".into(), hint_system: false, hint_ignore: false, drive: "/".into(), backing: STICK.into(), size: 30_000_000_000 };
        server.at(CLEAR, block).await?;
        server.at(CLEAR, FakeFs { name: "KEYS".into(), mounts: Vec::new(), state }).await?;
        self.clear = CLEAR.into();
        self.cleartext_device_changed(&em).await?;
        Ok(op(CLEAR))
    }
    async fn lock(&mut self, _options: Options, #[zbus(object_server)] server: &zbus::ObjectServer, #[zbus(signal_emitter)] em: SignalEmitter<'_>) -> Result<(), UdError> {
        self.state.lock().unwrap().calls.push("lock sdz".into());
        server.remove::<FakeFs, _>(CLEAR).await?;
        server.remove::<FakeBlock, _>(CLEAR).await?;
        self.clear = "/".into();
        self.cleartext_device_changed(&em).await?;
        Ok(())
    }
}

pub struct FakeDrive {
    model: String,
    blocks: Vec<String>,
    state: Shared,
}

#[zbus::interface(name = "org.freedesktop.UDisks2.Drive")]
impl FakeDrive {
    #[zbus(property)]
    fn vendor(&self) -> String {
        "Fake".into()
    }
    #[zbus(property)]
    fn model(&self) -> String {
        self.model.clone()
    }
    #[zbus(property)]
    fn connection_bus(&self) -> String {
        "usb".into()
    }
    #[zbus(property)]
    fn removable(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn media_removable(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn ejectable(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_power_off(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn sort_key(&self) -> String {
        format!("01hotplug/{}", self.model)
    }
    /// The stick is pulled out: its blocks and the drive go away.
    async fn power_off(&self, _options: Options, #[zbus(object_server)] server: &zbus::ObjectServer, #[zbus(header)] hdr: zbus::message::Header<'_>) -> Result<(), UdError> {
        self.state.lock().unwrap().calls.push(format!("power-off {}", self.model));
        for b in &self.blocks {
            let _ = server.remove::<FakeCrypt, _>(b.as_str()).await;
            let _ = server.remove::<FakeFs, _>(b.as_str()).await;
            let _ = server.remove::<FakeBlock, _>(b.as_str()).await;
        }
        if let Some(p) = hdr.path() {
            let p = p.to_owned();
            let _ = server.remove::<FakeDrive, _>(p).await;
        }
        Ok(())
    }
    fn eject(&self, _options: Options) {
        self.state.lock().unwrap().calls.push(format!("eject {}", self.model));
    }
}

pub struct FakePartition {
    kind: String,
}

#[zbus::interface(name = "org.freedesktop.UDisks2.Partition")]
impl FakePartition {
    #[zbus(property, name = "Type")]
    fn kind(&self) -> String {
        self.kind.clone()
    }
}

/// The fake UDisks2 serving on `address`; its connection must be kept alive.
pub fn serve(address: &str, root: PathBuf) -> (zbus::blocking::Connection, Shared) {
    let state: Shared = Arc::new(Mutex::new(State { root, ..Default::default() }));
    let conn = zbus::blocking::connection::Builder::address(address).unwrap().name(SERVICE).unwrap().serve_at(ROOT_PATH, zbus::fdo::ObjectManager).unwrap().build().unwrap();
    let srv = conn.object_server().clone();
    let blk = |device: &str, label: &str, t: &str, usage: &str, system: bool, ignore: bool, drive: &str| FakeBlock {
        device: device.into(),
        label: label.into(),
        id_type: t.into(),
        id_usage: usage.into(),
        id_version: if t == "crypto_LUKS" { "2".into() } else { String::new() },
        hint_system: system,
        hint_ignore: ignore,
        drive: drive.into(),
        backing: "/".into(),
        size: 30_752_636_928,
    };
    srv.at(STICK_DRIVE, FakeDrive { model: "Trek".into(), blocks: vec![STICK.into(), CLEAR.into()], state: state.clone() }).unwrap();
    srv.at(PLAIN_DRIVE, FakeDrive { model: "Card".into(), blocks: vec![PLAIN.into()], state: state.clone() }).unwrap();
    srv.at(STICK, blk("/dev/sdz", "FAKE-KEYS-LUKS", "crypto_LUKS", "crypto", false, false, STICK_DRIVE)).unwrap();
    srv.at(STICK, FakeCrypt { clear: "/".into(), state: state.clone() }).unwrap();
    srv.at(PLAIN, blk("/dev/sdy1", "CARD", "exfat", "filesystem", false, false, PLAIN_DRIVE)).unwrap();
    srv.at(PLAIN, FakeFs { name: "CARD".into(), mounts: Vec::new(), state: state.clone() }).unwrap();
    srv.at(PLAIN, FakePartition { kind: "0x07".into() }).unwrap();
    let sys = "/org/freedesktop/UDisks2/block_devices/vdx2";
    srv.at(sys, blk("/dev/vdx2", "root", "ext4", "filesystem", true, false, "/")).unwrap();
    srv.at(sys, FakeFs { name: "root".into(), mounts: vec![ay("/")], state: state.clone() }).unwrap();
    let esp = "/org/freedesktop/UDisks2/block_devices/vdx1";
    srv.at(esp, blk("/dev/vdx1", "ESP", "vfat", "filesystem", true, true, "/")).unwrap();
    srv.at(esp, FakeFs { name: "ESP".into(), mounts: vec![ay("/boot")], state: state.clone() }).unwrap();
    srv.at(esp, FakePartition { kind: "c12a7328-f81f-11d2-ba4b-00a0c93ec93b".into() }).unwrap();
    (conn, state)
}

#[cfg(test)]
mod tests {
    use super::super::bus::Bus;
    use super::super::{self as ud, BusError, DiskBus, Secret, VolState, Volume};
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    fn names(v: &[Volume]) -> Vec<(String, VolState)> {
        v.iter().map(|v| (v.name.clone(), v.state.clone())).collect()
    }

    /// The next snapshot from `watch` that passes `want` (snapshots in between are skipped).
    fn wait_for(rx: &mpsc::Receiver<Vec<Volume>>, want: impl Fn(&[Volume]) -> bool) -> Vec<Volume> {
        let end = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let left = end.saturating_duration_since(std::time::Instant::now());
            let v = rx.recv_timeout(left).expect("no matching snapshot from watch");
            if want(&v) {
                return v;
            }
        }
    }

    #[test]
    fn the_real_bus_code_against_a_fake_udisks() {
        let tmp = crate::ops::testutil::tempdir("udisks");
        let daemon = Daemon::start(tmp.join("bus"));
        let (_server, state) = serve(&daemon.address, tmp.join("media"));
        let bus = Bus::at(&daemon.address).unwrap();

        // what the sidebar gets: the ESP hidden, the root partition marked system, both sticks
        let v = bus.volumes().unwrap();
        let shown: Vec<(String, VolState)> = names(&v.iter().filter(|v| !v.system).cloned().collect::<Vec<_>>());
        assert_eq!(shown, [("CARD".to_string(), VolState::Unmounted), ("FAKE-KEYS-LUKS".to_string(), VolState::Locked)]);
        assert!(v.iter().any(|v| v.system && v.name == "root" && v.state == VolState::Mounted("/".into())));
        assert!(!v.iter().any(|v| v.name == "ESP"));
        let stick = v.iter().find(|v| v.crypto.is_some()).unwrap().clone();
        assert_eq!(stick.encryption_line().as_deref(), Some("Encrypted (LUKS2), locked"));
        assert_eq!((stick.model().as_deref(), stick.connection(), stick.can_eject()), (Some("Fake Trek"), Some("USB"), true));

        // live: every change comes back through the signals
        let (tx, rx) = mpsc::channel();
        let wbus = Bus::at(&daemon.address).unwrap();
        std::thread::spawn(move || ud::bus::watch(&wbus, |v| tx.send(v).is_ok()));
        wait_for(&rx, |v| v.iter().any(|v| v.state == VolState::Locked));

        // a wrong passphrase is told apart, and nothing gets mounted
        assert_eq!(ud::open(&bus, &stick, Some(&Secret::new("wrong".into()))), Err(BusError::WrongPassphrase));
        // the right one: unlock, mount the cleartext filesystem, open it
        let mp = ud::open(&bus, &stick, Some(&Secret::new(PASS.into()))).unwrap();
        assert_eq!(mp, tmp.join("media/KEYS"));
        assert!(mp.join("hello.txt").is_file());
        let v = wait_for(&rx, |v| v.iter().any(|v| v.name == "KEYS" && v.state == VolState::Mounted(mp.clone())));
        let keys = v.iter().find(|v| v.name == "KEYS").unwrap().clone();
        assert_eq!(keys.encryption_line().as_deref(), Some("Encrypted (LUKS2), unlocked"));
        assert_eq!(keys.fs_object, CLEAR);

        // busy: the error is UDisks' own words
        state.lock().unwrap().busy = true;
        assert_eq!(ud::unmount(&bus, &keys), Err(BusError::Failed("target is busy".into())));
        state.lock().unwrap().busy = false;

        // Lock: unmounted, then locked
        ud::lock(&bus, &keys).unwrap();
        wait_for(&rx, |v| v.iter().any(|v| v.name == "FAKE-KEYS-LUKS" && v.state == VolState::Locked));

        // the plain card mounts and unmounts
        let card = v.iter().find(|v| v.name == "CARD").unwrap().clone();
        let cmp = ud::open(&bus, &card, None).unwrap();
        wait_for(&rx, |v| v.iter().any(|v| v.name == "CARD" && v.state == VolState::Mounted(cmp.clone())));
        ud::unmount(&bus, &Volume { state: VolState::Mounted(cmp), ..card.clone() }).unwrap();
        wait_for(&rx, |v| v.iter().any(|v| v.name == "CARD" && v.state == VolState::Unmounted));

        // Eject powers the stick off: it disappears from the list
        let locked = bus.volumes().unwrap().into_iter().find(|v| v.crypto.is_some()).unwrap();
        ud::eject(&bus, &locked).unwrap();
        wait_for(&rx, |v| !v.iter().any(|v| v.crypto.is_some()));

        let calls = state.lock().unwrap().calls.clone();
        assert_eq!(calls, ["unlock sdz", "unlock sdz", "mount KEYS", "unmount KEYS", "unmount KEYS", "lock sdz", "mount CARD", "unmount CARD", "power-off Trek"]);
        drop(daemon);
        let _ = std::fs::remove_dir_all(tmp);
    }

    /// Keeps a fake UDisks2 running for a vplasma session (screenshots of the stick, the passphrase dialog):
    /// `MINICE_FAKE_UDISKS_DIR=~/buildfs/tmp/files-test-udisks cargo test serve_for_session -- --ignored`; the bus
    /// address is written to `$MINICE_FAKE_UDISKS_DIR/address` (pass it as `MINICE_FILES_UDISKS_BUS`).
    #[test]
    #[ignore]
    fn serve_for_session() {
        let dir = PathBuf::from(std::env::var("MINICE_FAKE_UDISKS_DIR").expect("MINICE_FAKE_UDISKS_DIR"));
        assert!(dir.to_string_lossy().contains("files-test-"), "only under a files-test-* folder");
        let daemon = Daemon::start(dir.join("bus"));
        let _server = serve(&daemon.address, dir.join("media"));
        std::fs::write(dir.join("address"), &daemon.address).unwrap();
        eprintln!("fake UDisks2 at {}", daemon.address);
        loop {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }
}
