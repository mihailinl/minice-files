//! The real [`DiskBus`]: UDisks2 on the system bus (polkit decides, as for the desktop's own device list), or on the
//! bus named by `MINICE_FILES_UDISKS_BUS` (a private bus with a fake UDisks2: tests, screenshots in a session).
//! [`watch`] follows its signals so a plugged or pulled stick shows up or goes away at once.
use super::{Block, BusError, DiskBus, Drive, Secret, Volume};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;
use zbus::blocking::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

pub const SERVICE: &str = "org.freedesktop.UDisks2";
pub const ROOT_PATH: &str = "/org/freedesktop/UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const ENCRYPTED: &str = "org.freedesktop.UDisks2.Encrypted";
const PARTITION: &str = "org.freedesktop.UDisks2.Partition";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
/// The env var that points Files at another bus's UDisks2 instead of the system one.
pub const BUS_ENV: &str = "MINICE_FILES_UDISKS_BUS";

pub struct Bus {
    conn: Connection,
}

type Props = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<zbus::names::OwnedInterfaceName, Props>>;

fn text(p: &Props, k: &str) -> String {
    match p.get(k).map(|v| &**v) {
        Some(Value::Str(s)) => s.to_string(),
        Some(Value::ObjectPath(o)) => o.to_string(),
        _ => String::new(),
    }
}

fn flag(p: &Props, k: &str) -> bool {
    matches!(p.get(k).map(|v| &**v), Some(Value::Bool(true)))
}

fn num(p: &Props, k: &str) -> u64 {
    match p.get(k).map(|v| &**v) {
        Some(Value::U64(n)) => *n,
        _ => 0,
    }
}

/// `ay` with a trailing NUL, as UDisks sends paths.
fn bytes_path(v: &Value) -> Option<PathBuf> {
    let Value::Array(a) = v else { return None };
    let mut b: Vec<u8> = a.iter().filter_map(|x| if let Value::U8(c) = x { Some(*c) } else { None }).collect();
    while b.last() == Some(&0) {
        b.pop();
    }
    use std::os::unix::ffi::OsStringExt;
    (!b.is_empty()).then(|| PathBuf::from(std::ffi::OsString::from_vec(b)))
}

fn path_list(v: &Value) -> Vec<PathBuf> {
    match v {
        Value::Array(a) => a.iter().filter_map(bytes_path).collect(),
        _ => Vec::new(),
    }
}

/// GetManagedObjects' answer as [`Block`]s and [`Drive`]s.
pub fn parse(objects: &Objects) -> (Vec<Block>, Vec<Drive>) {
    let mut blocks = Vec::new();
    let mut drives = Vec::new();
    for (path, ifaces) in objects {
        let get = |name: &str| ifaces.iter().find(|(k, _)| k.as_str() == name).map(|(_, v)| v);
        if let Some(b) = get(BLOCK) {
            blocks.push(Block {
                object: path.to_string(),
                device: b.get("PreferredDevice").and_then(|v| bytes_path(v)).or_else(|| b.get("Device").and_then(|v| bytes_path(v))).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
                label: text(b, "IdLabel"),
                uuid: text(b, "IdUUID"),
                id_type: text(b, "IdType"),
                id_usage: text(b, "IdUsage"),
                id_version: text(b, "IdVersion"),
                hint_ignore: flag(b, "HintIgnore"),
                hint_system: flag(b, "HintSystem"),
                hint_name: text(b, "HintName"),
                drive: text(b, "Drive"),
                crypto_backing: text(b, "CryptoBackingDevice"),
                size: num(b, "Size"),
                read_only: flag(b, "ReadOnly"),
                filesystem: get(FILESYSTEM).map(|f| f.get("MountPoints").map(|v| path_list(v)).unwrap_or_default()),
                encrypted: get(ENCRYPTED).map(|e| text(e, "CleartextDevice")),
                partition_type: get(PARTITION).map(|p| text(p, "Type")),
                swap: get("org.freedesktop.UDisks2.Swapspace").is_some(),
                is_loop: get("org.freedesktop.UDisks2.Loop").is_some(),
            });
        }
        if let Some(d) = get(DRIVE) {
            drives.push(Drive {
                object: path.to_string(),
                vendor: text(d, "Vendor"),
                model: text(d, "Model"),
                connection_bus: text(d, "ConnectionBus"),
                removable: flag(d, "Removable"),
                media_removable: flag(d, "MediaRemovable"),
                ejectable: flag(d, "Ejectable"),
                can_power_off: flag(d, "CanPowerOff"),
                sort_key: text(d, "SortKey"),
            });
        }
    }
    blocks.sort_by(|a, b| a.object.cmp(&b.object));
    (blocks, drives)
}

/// A UDisks error as Files words it. `unlocking`: a failure means the passphrase was wrong (UDisks says
/// "Incorrect passphrase", or "Operation not permitted" / "No key available" from older cryptsetup).
fn map_err(e: zbus::Error, unlocking: bool) -> BusError {
    match e {
        zbus::Error::MethodError(name, msg, _) => {
            let msg = msg.unwrap_or_default();
            let n = name.as_str();
            if n.ends_with(".NotAuthorizedDismissed") {
                BusError::Cancelled
            } else if n == "org.freedesktop.DBus.Error.UnknownMethod" || n == "org.freedesktop.DBus.Error.UnknownInterface" || n == "org.freedesktop.DBus.Error.UnknownObject" {
                BusError::NotReady
            } else if unlocking && ["passphrase", "Operation not permitted", "No key available"].iter().any(|w| msg.contains(w)) {
                BusError::WrongPassphrase
            } else {
                // "Error unmounting /dev/sdb1: target is busy" -> "target is busy"
                BusError::Failed(msg.rsplit(": ").next().unwrap_or("failed").trim().to_string())
            }
        }
        other => BusError::Failed(other.to_string()),
    }
}

type NoOptions = HashMap<&'static str, Value<'static>>;

impl Bus {
    /// The system bus, or `MINICE_FILES_UDISKS_BUS`'s address.
    pub fn connect() -> zbus::Result<Self> {
        match std::env::var(BUS_ENV) {
            Ok(addr) if !addr.is_empty() => Self::at(&addr),
            _ => Ok(Bus { conn: Connection::system()? }),
        }
    }

    pub fn at(address: &str) -> zbus::Result<Self> {
        Ok(Bus { conn: zbus::blocking::connection::Builder::address(address)?.build()? })
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    fn call<B: serde::Serialize + zbus::zvariant::DynamicType>(&self, path: &str, iface: &str, method: &str, body: &B) -> zbus::Result<zbus::Message> {
        self.conn.call_method(Some(SERVICE), path, Some(iface), method, body)
    }

    fn objects(&self) -> zbus::Result<Objects> {
        let reply = self.call(ROOT_PATH, "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", &())?;
        reply.body().deserialize::<Objects>()
    }
}

impl DiskBus for Bus {
    fn volumes(&self) -> Result<Vec<Volume>, BusError> {
        let (b, d) = parse(&self.objects().map_err(|e| map_err(e, false))?);
        Ok(super::volumes(&b, &d))
    }
    fn mount(&self, fs_object: &str) -> Result<PathBuf, BusError> {
        let r = self.call(fs_object, FILESYSTEM, "Mount", &(NoOptions::new(),)).map_err(|e| map_err(e, false))?;
        r.body().deserialize::<String>().map(PathBuf::from).map_err(|e| map_err(e, false))
    }
    fn unmount(&self, fs_object: &str) -> Result<(), BusError> {
        self.call(fs_object, FILESYSTEM, "Unmount", &(NoOptions::new(),)).map(|_| ()).map_err(|e| map_err(e, false))
    }
    fn unlock(&self, container: &str, pass: &Secret) -> Result<String, BusError> {
        let r = self.call(container, ENCRYPTED, "Unlock", &(pass.expose(), NoOptions::new())).map_err(|e| map_err(e, true))?;
        r.body().deserialize::<OwnedObjectPath>().map(|p| p.to_string()).map_err(|e| map_err(e, false))
    }
    fn lock(&self, container: &str) -> Result<(), BusError> {
        self.call(container, ENCRYPTED, "Lock", &(NoOptions::new(),)).map(|_| ()).map_err(|e| map_err(e, false))
    }
    fn power_off(&self, drive: &str) -> Result<(), BusError> {
        self.call(drive, DRIVE, "PowerOff", &(NoOptions::new(),)).map(|_| ()).map_err(|e| map_err(e, false))
    }
    fn eject(&self, drive: &str) -> Result<(), BusError> {
        self.call(drive, DRIVE, "Eject", &(NoOptions::new(),)).map(|_| ()).map_err(|e| map_err(e, false))
    }
}

/// Send the disks now and again after every burst of UDisks signals under its root path (objects added or removed, properties changed:
/// a stick plugged in, pulled out, mounted, unlocked), 150 ms after the burst's first signal. Blocks the calling
/// thread; returns when `send` says the app is gone or the bus closes.
pub fn watch(bus: &Bus, send: impl Fn(Vec<Volume>) -> bool) {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .path_namespace(ROOT_PATH)
        .map(|r| r.build());
    let Ok(rule) = rule else { return };
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    // subscribe before the first read, so nothing between the two is missed
    let Ok(iter) = zbus::blocking::MessageIterator::for_match_rule(rule, bus.connection(), Some(256)) else { return };
    let _ = std::thread::Builder::new().name("udisks-signals".into()).spawn(move || {
        for m in iter {
            if m.is_err() || tx.send(()).is_err() {
                return;
            }
        }
    });
    loop {
        if !send(bus.volumes().unwrap_or_default()) {
            return;
        }
        if rx.recv().is_err() {
            return;
        }
        std::thread::sleep(Duration::from_millis(150));
        while rx.try_recv().is_ok() {}
    }
}
