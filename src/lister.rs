//! Directory listing on worker threads, streamed in batches (the first batch after a few ms, so the first
//! paint comes before a big folder is read), and live updates from inotify, coalesced.
use crate::kind::{self, Kind};
use crate::model::{Entry, F_BROKEN, F_DIR, F_EXEC, F_HIDDEN, F_LINK};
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
    Some(Entry { name: lossy.into_owned().into_boxed_str(), raw, size: if is_dir { 0 } else { m.len() }, mtime: m.mtime(), kind, flags })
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
pub fn spawn_watch(dir: PathBuf, gen: u64, current: Current, sink: impl Fn(ListEvent) + Send + 'static) {
    let _ = std::thread::Builder::new().name("watch".into()).spawn(move || {
        let pending: Arc<Mutex<(HashSet<std::ffi::OsString>, bool)>> = Arc::default();
        let p2 = pending.clone();
        let Ok(mut w) = notify::INotifyWatcher::new(
            move |res: notify::Result<notify::Event>| {
                let Ok(ev) = res else { return };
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
            },
            notify::Config::default(),
        ) else {
            return;
        };
        if w.watch(&dir, RecursiveMode::NonRecursive).is_err() {
            return;
        }
        let hidden = hidden_names(&dir);
        loop {
            std::thread::sleep(Duration::from_millis(150));
            if !current.is(gen) {
                return;
            }
            let (names, rescan) = {
                let Ok(mut p) = pending.lock() else { return };
                (std::mem::take(&mut p.0), std::mem::take(&mut p.1))
            };
            if names.is_empty() && !rescan {
                continue;
            }
            if rescan || names.len() > 3000 {
                sink(ListEvent::Relist { gen });
                continue;
            }
            let mut upserts = Vec::new();
            let mut removed = HashSet::new();
            let mut budget = 50;
            for n in names {
                match make_entry(&dir, &n, &hidden, &mut budget) {
                    Some(e) => upserts.push(e),
                    None => {
                        removed.insert(n.to_string_lossy().into_owned().into_boxed_str());
                    }
                }
            }
            sink(ListEvent::Changes { gen, upserts, removed });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::testutil::tempdir;
    use std::sync::mpsc;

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
}
