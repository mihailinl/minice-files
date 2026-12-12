//! Directory listing on worker threads, streamed in batches (the first batch after a few ms, so the first
//! paint comes before a big folder is read), and live updates from inotify, coalesced.
use crate::kind::{self, Kind};
use crate::model::{Entry, Extra, F_BROKEN, F_DIR, F_EXEC, F_HIDDEN, F_LINK};
use notify::{RecursiveMode, Watcher};
use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum ListEvent {
    Batch { gen: u64, entries: Vec<Entry>, done: bool },
    Failed { gen: u64, error: String },
    /// Coalesced live changes.
    Changes { gen: u64, upserts: Vec<Entry>, removed: HashSet<Box<str>> },
    /// Too many changes at once: list the folder again.
    Relist { gen: u64 },
    /// Free bytes on the folder's filesystem.
    Space { gen: u64, free: Option<u64> },
}

/// The generation the UI currently shows; workers of older generations stop early.
#[derive(Clone, Default)]
pub struct Current(pub Arc<AtomicU64>);

impl Current {
    pub fn is(&self, gen: u64) -> bool {
        self.0.load(Ordering::Relaxed) == gen
    }
}

fn hidden_names(dir: &Path) -> HashSet<String> {
    fs::read_to_string(dir.join(".hidden")).map(|s| s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()).unwrap_or_default()
}

/// Build an entry for `dir/name` (lstat; links show their target's type).
pub fn make_entry(dir: &Path, name: &std::ffi::OsStr, hidden: &HashSet<String>, sniff_budget: &mut u32) -> Option<Entry> {
    let path = dir.join(name);
    let lm = fs::symlink_metadata(&path).ok()?;
    let mut flags = 0u8;
    let m = if lm.file_type().is_symlink() {
        flags |= F_LINK;
        match fs::metadata(&path) {
            Ok(t) => t,
            Err(_) => {
                flags |= F_BROKEN;
                lm.clone()
            }
        }
    } else {
        lm.clone()
    };
    let lossy = name.to_string_lossy();
    let raw = match &lossy {
        std::borrow::Cow::Owned(_) => Some(Box::<std::ffi::OsStr>::from(name)),
        _ => None,
    };
    if lossy.starts_with('.') || hidden.contains(lossy.as_ref()) {
        flags |= F_HIDDEN;
    }
    let is_dir = m.is_dir();
    let kind = if is_dir {
        flags |= F_DIR;
        Kind::Folder
    } else {
        let exec = m.permissions().mode() & 0o111 != 0 && m.is_file();
        if exec {
            flags |= F_EXEC;
        }
        match kind::from_name(&lossy) {
            Some(k) => k,
            None if exec => Kind::Executable,
            None if m.is_file() && m.len() > 0 && *sniff_budget > 0 => {
                *sniff_budget -= 1;
                kind::sniff(&path).unwrap_or(Kind::Generic)
            }
            None => Kind::Generic,
        }
    };
    let label = if m.is_file() && lossy.ends_with(".desktop") { launcher_name(&path) } else { None };
    Some(Entry { name: lossy.into_owned().into_boxed_str(), extra: Extra::boxed(raw, label), size: if is_dir { 0 } else { m.len() }, mtime: m.mtime(), kind, flags })
}

/// A launcher's `Name=` in the user's language (the grid shows "Steam", not "steam.desktop").
fn launcher_name(path: &Path) -> Option<Box<str>> {
    use std::io::Read;
    static LOCALE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let mut text = String::new();
    fs::File::open(path).ok()?.take(64 << 10).read_to_string(&mut text).ok()?;
    let name = minice_glass::desktop_entry::name(&text, LOCALE.get_or_init(minice_glass::desktop_entry::messages_locale).as_deref())?;
    // one line: a name with a newline would break the two-line labels
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    (!name.is_empty()).then(|| name.into_boxed_str())
}

/// List `dir` on a new thread, streaming batches to `sink`.
pub fn spawn_list(dir: PathBuf, gen: u64, current: Current, sink: impl Fn(ListEvent) + Send + 'static) {
    std::thread::Builder::new()
        .name("lister".into())
        .spawn(move || {
            let rd = match fs::read_dir(&dir) {
                Ok(rd) => rd,
                Err(e) => {
                    sink(ListEvent::Failed { gen, error: crate::ops::io_msg(&e) });
                    return;
                }
            };
            let hidden = hidden_names(&dir);
            let mut budget = 300;
            let mut batch = Vec::with_capacity(64);
            let mut last = Instant::now();
            let mut first = true;
            for de in rd {
                if !current.is(gen) {
                    return;
                }
                let Ok(de) = de else { continue };
                if let Some(e) = make_entry(&dir, &de.file_name(), &hidden, &mut budget) {
                    batch.push(e);
                }
                let (limit, every) = if first { (48, Duration::from_millis(4)) } else { (8192, Duration::from_millis(24)) };
                if batch.len() >= limit || (last.elapsed() >= every && !batch.is_empty()) {
                    sink(ListEvent::Batch { gen, entries: std::mem::take(&mut batch), done: false });
                    first = false;
                    last = Instant::now();
                }
            }
            sink(ListEvent::Batch { gen, entries: batch, done: true });
            sink(ListEvent::Space { gen, free: crate::places::space(&dir).map(|s| s.0) });
        })
        .expect("spawn lister");
}

/// Watch `dir` (not recursive) on a thread that owns the inotify watch and ends (dropping it) once the
/// shown generation changes. Events are coalesced for 150 ms, then the touched names are stat'ed on that
/// thread and sent as one `Changes` (or `Relist` for more than 3000 names or an overflow).
///
/// Only real changes are sent: every message makes the window rebuild and redraw, so an idle folder must send
/// nothing. Reads are not changes (`is_change`): Files' own type sniffing and thumbnailing open files, and counting
/// those made the watcher wake itself every 150 ms forever (and other programs' reads, e.g. git opening
/// `~/.gitconfig` hundreds of times a second, kept it busy as well). A name whose entry looks the same as last
/// time, or that came and went between two looks (a temp file renamed over its target), is not sent either (`Known`).
/// The thread sleeps until an event comes (it looks at the generation once a second).
pub fn spawn_watch(dir: PathBuf, gen: u64, current: Current, sink: impl Fn(ListEvent) + Send + 'static) {
    let _ = std::thread::Builder::new().name("watch".into()).spawn(move || {
        let pending: Arc<Mutex<(HashSet<std::ffi::OsString>, bool)>> = Arc::default();
        let p2 = pending.clone();
        let (poke, woke) = std::sync::mpsc::sync_channel::<()>(1);
        let Ok(mut w) = notify::INotifyWatcher::new(
            move |res: notify::Result<notify::Event>| {
                let Ok(ev) = res else { return };
                if !ev.need_rescan() && !is_change(&ev.kind) {
                    return;
                }
                if let Ok(mut p) = p2.lock() {
                    if ev.need_rescan() {
                        p.1 = true;
                    }
                    for path in ev.paths {
                        if let Some(n) = path.file_name() {
                            p.0.insert(n.to_os_string());
                        }
                    }
                }
                let _ = poke.try_send(());
            },
            notify::Config::default(),
        ) else {
            return;
        };
        if w.watch(&dir, RecursiveMode::NonRecursive).is_err() {
            return;
        }
        // read after the watch is set; a name deleted in between was perhaps listed: its removal is sent as is
        let mut known = Known::new(names_in(&dir));
        let mut early = pending.lock().map(|p| p.0.clone()).unwrap_or_default();
        let hidden = hidden_names(&dir);
        loop {
            match woke.recv_timeout(Duration::from_secs(1)) {
                Ok(()) => std::thread::sleep(Duration::from_millis(150)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
            if !current.is(gen) {
                return;
            }
            let _ = woke.try_recv(); // before taking: an event after this sends a new poke
            let (names, rescan) = {
                let Ok(mut p) = pending.lock() else { return };
                (std::mem::take(&mut p.0), std::mem::take(&mut p.1))
            };
            if names.is_empty() && !rescan {
                continue;
            }
            if rescan || names.len() > 3000 {
                sink(ListEvent::Relist { gen });
                known = Known::new(names_in(&dir));
                early = pending.lock().map(|p| p.0.clone()).unwrap_or_default();
                continue;
            }
            let mut upserts = Vec::new();
            let mut removed = HashSet::new();
            let mut budget = 50;
            for n in names {
                let now = make_entry(&dir, &n, &hidden, &mut budget);
                match known.update(&n, now, !early.contains(&n)) {
                    Some(Some(e)) => upserts.push(e),
                    Some(None) => {
                        removed.insert(n.to_string_lossy().into_owned().into_boxed_str());
                    }
                    None => {}
                }
            }
            early.clear();
            if !upserts.is_empty() || !removed.is_empty() {
                sink(ListEvent::Changes { gen, upserts, removed });
            }
        }
    });
}

/// Whether an inotify event can change what the folder shows. Opening, reading and closing a file after reading
/// are not changes (`IN_OPEN`, `IN_ACCESS`, `IN_CLOSE_NOWRITE`); closing after a write is.
fn is_change(kind: &notify::EventKind) -> bool {
    use notify::event::{AccessKind, AccessMode, EventKind};
    match kind {
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => true,
        EventKind::Access(_) => false,
        _ => true,
    }
}

fn names_in(dir: &Path) -> HashSet<std::ffi::OsString> {
    fs::read_dir(dir).map(|rd| rd.filter_map(|de| de.ok().map(|de| de.file_name())).collect()).unwrap_or_default()
}

/// What the watcher has told the UI about the folder: the names it lists, and the last entry sent per name.
struct Known {
    present: HashSet<std::ffi::OsString>,
    last: std::collections::HashMap<std::ffi::OsString, Entry>,
}

impl Known {
    fn new(present: HashSet<std::ffi::OsString>) -> Self {
        Self { present, last: Default::default() }
    }

    /// `now` is the name's entry as it is now (`None`: gone). Returns what to send: `Some(Some(entry))` an upsert,
    /// `Some(None)` a removal, `None` nothing (the same entry as sent last time, or gone and never listed). With
    /// `settled` false a removal is sent even for a name not known (one touched while the folder was being read).
    fn update(&mut self, name: &std::ffi::OsStr, now: Option<Entry>, settled: bool) -> Option<Option<Entry>> {
        match now {
            Some(e) => {
                if self.last.get(name) == Some(&e) {
                    return None;
                }
                self.present.insert(name.to_os_string());
                self.last.insert(name.to_os_string(), e.clone());
                Some(Some(e))
            }
            None => {
                self.last.remove(name);
                (self.present.remove(name) || !settled).then_some(None)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::testutil::tempdir;
    use std::sync::mpsc;

    #[test]
    fn a_launcher_carries_its_name() {
        let d = tempdir("lister-launcher");
        fs::write(d.join("steam.desktop"), "[Desktop Entry]\nType=Application\nName=Steam\nIcon=steam\n[Desktop Action Store]\nName=Store\n").unwrap();
        fs::write(d.join("nameless.desktop"), "[Desktop Entry]\nType=Application\nIcon=x\n").unwrap();
        fs::write(d.join("notes.txt"), "Name=Not a launcher\n").unwrap();
        fs::create_dir(d.join("dir.desktop")).unwrap();
        let mut budget = 8;
        let entry = |n: &str, b: &mut u32| make_entry(&d, std::ffi::OsStr::new(n), &HashSet::new(), b).unwrap();
        let steam = entry("steam.desktop", &mut budget);
        assert_eq!((steam.label(), steam.shown_name(), &*steam.name), (Some("Steam"), "Steam", "steam.desktop"));
        assert_eq!(entry("nameless.desktop", &mut budget).shown_name(), "nameless.desktop");
        assert_eq!(entry("notes.txt", &mut budget).label(), None);
        assert_eq!(entry("dir.desktop", &mut budget).label(), None);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn streams_batches_then_done() {
        let d = tempdir("lister");
        for i in 0..500 {
            fs::write(d.join(format!("f{i}.txt")), "x").unwrap();
        }
        fs::create_dir(d.join("sub")).unwrap();
        fs::write(d.join(".dot"), "").unwrap();
        fs::write(d.join(".hidden"), "f1.txt\n").unwrap();
        std::os::unix::fs::symlink("nowhere", d.join("broken")).unwrap();
        std::os::unix::fs::symlink("sub", d.join("dirlink")).unwrap();
        let cur = Current::default();
        cur.0.store(7, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        spawn_list(d.clone(), 7, cur, move |e| tx.send(e).unwrap());
        let mut all = Vec::new();
        let mut batches = 0;
        loop {
            match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
                ListEvent::Batch { gen, entries, done } => {
                    assert_eq!(gen, 7);
                    batches += 1;
                    all.extend(entries);
                    if done {
                        break;
                    }
                }
                ListEvent::Space { .. } => {}
                e => panic!("{e:?}"),
            }
        }
        assert!(batches >= 2, "first batch must come early");
        assert_eq!(all.len(), 505);
        let get = |n: &str| all.iter().find(|e| &*e.name == n).unwrap();
        assert!(get("sub").is_dir());
        assert!(get(".dot").hidden() && get("f1.txt").hidden() && !get("f2.txt").hidden());
        assert!(get("broken").flags & F_BROKEN != 0);
        assert!(get("dirlink").is_dir() && get("dirlink").flags & F_LINK != 0);
        assert_eq!(get("f2.txt").kind, Kind::Text);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn stale_generation_stops() {
        let d = tempdir("listerstale");
        for i in 0..10 {
            fs::write(d.join(format!("f{i}")), "").unwrap();
        }
        let cur = Current::default();
        cur.0.store(2, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        spawn_list(d.clone(), 1, cur, move |e| tx.send(e).unwrap());
        assert!(rx.recv_timeout(Duration::from_millis(500)).is_err(), "a stale lister sends nothing");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn watch_coalesces_changes() {
        let d = tempdir("watch");
        fs::write(d.join("old"), "").unwrap();
        let cur = Current::default();
        cur.0.store(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        spawn_watch(d.clone(), 1, cur.clone(), move |e| {
            let _ = tx.send(e);
        });
        std::thread::sleep(Duration::from_millis(100));
        for i in 0..20 {
            fs::write(d.join(format!("new{i}")), "").unwrap();
        }
        fs::remove_file(d.join("old")).unwrap();
        let mut ups = HashSet::new();
        let mut rem = HashSet::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while (ups.len() < 20 || rem.is_empty()) && Instant::now() < deadline {
            if let Ok(ListEvent::Changes { upserts, removed, .. }) = rx.recv_timeout(Duration::from_secs(1)) {
                ups.extend(upserts.into_iter().map(|e| e.name));
                rem.extend(removed);
            }
        }
        assert_eq!(ups.len(), 20);
        assert!(rem.contains("old"));
        cur.0.store(2, Ordering::Relaxed);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn reads_are_not_changes() {
        use notify::event::{AccessKind, AccessMode, CreateKind, EventKind, ModifyKind, RemoveKind, RenameMode};
        assert!(!is_change(&EventKind::Access(AccessKind::Open(AccessMode::Any))));
        assert!(!is_change(&EventKind::Access(AccessKind::Read)));
        assert!(!is_change(&EventKind::Access(AccessKind::Close(AccessMode::Read))));
        assert!(is_change(&EventKind::Access(AccessKind::Close(AccessMode::Write))));
        assert!(is_change(&EventKind::Create(CreateKind::File)));
        assert!(is_change(&EventKind::Remove(RemoveKind::File)));
        assert!(is_change(&EventKind::Modify(ModifyKind::Name(RenameMode::To))));
        assert!(is_change(&EventKind::Modify(ModifyKind::Any)));
    }

    #[test]
    fn known_sends_only_real_changes() {
        use std::ffi::OsStr;
        let entry = |name: &str, size| Entry { name: name.into(), size, mtime: 1, kind: Kind::Text, flags: 0, extra: None };
        let mut k = Known::new([std::ffi::OsString::from("a.txt")].into_iter().collect());
        // the first look at a listed name: sent (the watcher does not know what the lister read)
        assert_eq!(k.update(OsStr::new("a.txt"), Some(entry("a.txt", 1)), true), Some(Some(entry("a.txt", 1))));
        // the same entry again (an attribute change that shows nothing): not sent
        assert_eq!(k.update(OsStr::new("a.txt"), Some(entry("a.txt", 1)), true), None);
        assert_eq!(k.update(OsStr::new("a.txt"), Some(entry("a.txt", 2)), true), Some(Some(entry("a.txt", 2))));
        // a temp file that came and went between two looks: never listed, nothing to remove
        assert_eq!(k.update(OsStr::new(".a.txt.tmp"), None, true), None);
        // gone after being listed: removed once
        assert_eq!(k.update(OsStr::new("a.txt"), None, true), Some(None));
        assert_eq!(k.update(OsStr::new("a.txt"), None, true), None);
        // touched while the watcher read the folder: a removal is sent even for a name not known
        let mut k = Known::new(HashSet::new());
        assert_eq!(k.update(OsStr::new("b"), None, false), Some(None));
    }

    /// The regression: Files' own sniffing opened files in the shown folder, the watcher counted the opens and sent
    /// a change every 150 ms forever (a rebuild and redraw of the window each time).
    #[test]
    fn watch_ignores_reads_and_unchanged_names() {
        let d = tempdir("watchquiet");
        fs::write(d.join("noext"), "plain words, no extension: sniffed").unwrap();
        fs::write(d.join("note.txt"), "x").unwrap();
        let cur = Current::default();
        cur.0.store(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        spawn_watch(d.clone(), 1, cur.clone(), move |e| {
            let _ = tx.send(e);
        });
        std::thread::sleep(Duration::from_millis(150));
        for _ in 0..20 {
            let _ = fs::read(d.join("noext")).unwrap();
            let _ = fs::read(d.join("note.txt")).unwrap();
            let _ = fs::read_dir(&d).unwrap().count();
        }
        // a temp file renamed away before the watcher looks: nothing to show
        fs::write(d.join(".tmp1"), "y").unwrap();
        fs::remove_file(d.join(".tmp1")).unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(700)).is_err(), "reads and a vanished temp file send nothing");
        fs::write(d.join("note.txt"), "longer now").unwrap();
        match rx.recv_timeout(Duration::from_secs(3)) {
            Ok(ListEvent::Changes { upserts, removed, .. }) => {
                assert_eq!(upserts.iter().map(|e| &*e.name).collect::<Vec<_>>(), ["note.txt"]);
                assert!(removed.is_empty());
            }
            e => panic!("{e:?}"),
        }
        // the watcher's own look at note.txt (and the sniff of it) does not come back as a change
        assert!(rx.recv_timeout(Duration::from_millis(700)).is_err(), "no echo of the watcher's own reads");
        cur.0.store(2, Ordering::Relaxed);
        fs::remove_dir_all(d).unwrap();
    }
}
