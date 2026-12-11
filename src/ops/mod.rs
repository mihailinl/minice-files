//! File operations: copy, move, trash, delete, new folder, rename, duplicate, undo.
//!
//! Everything here is blocking and runs on job threads (`jobs`), never on the UI thread.
//! Safety rules, enforced in this module and covered by its tests:
//! - nothing is ever overwritten silently: new files are created with `O_EXCL`, renames use
//!   `RENAME_NOREPLACE`, and a name clash goes to the conflict resolver (Replace / Keep both / Skip);
//! - "Replace" moves the old item to the Trash first, so it can be recovered;
//! - symlinks are never followed when deleting, trashing, moving or copying (a link is copied as a link);
//! - a partial copy (error or cancel) removes only the file this job created.
pub mod archive;
pub mod fsops;
pub mod jobs;
pub mod naming;
pub mod trash;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// What to do when the target name already exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Replace,
    KeepBoth,
    Skip,
    /// Stop the whole job (items already done stay done).
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer {
    pub choice: Choice,
    pub apply_to_all: bool,
}

#[derive(Clone, Debug)]
pub struct Conflict {
    #[allow(dead_code)] // kept for logs and a future "compare" view
    pub src: PathBuf,
    pub dst: PathBuf,
    #[allow(dead_code)]
    pub src_is_dir: bool,
    pub dst_is_dir: bool,
    /// Items still waiting after this one (the dialog shows "apply to all" only when > 0).
    pub remaining: usize,
}

/// Live progress of a job, written by the job thread and read by the UI on its frame tick.
#[derive(Default, Debug)]
pub struct Progress {
    pub total_bytes: AtomicU64,
    pub done_bytes: AtomicU64,
    pub total_items: AtomicU64,
    pub done_items: AtomicU64,
    pub current: Mutex<String>,
    pub preparing: AtomicBool,
}

impl Progress {
    pub fn fraction(&self) -> f32 {
        let tb = self.total_bytes.load(Ordering::Relaxed);
        let db = self.done_bytes.load(Ordering::Relaxed);
        if tb > 0 {
            return (db as f64 / tb as f64).clamp(0.0, 1.0) as f32;
        }
        let ti = self.total_items.load(Ordering::Relaxed);
        let di = self.done_items.load(Ordering::Relaxed);
        if ti > 0 {
            (di as f64 / ti as f64).clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    }
    fn set_current(&self, p: &Path) {
        if let Ok(mut c) = self.current.lock() {
            *c = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        }
    }
}

pub type Resolver = Box<dyn FnMut(&Conflict) -> Answer + Send>;

/// Per-job context: cancel flag, progress, conflict resolver, trash, and test hooks.
pub struct Ctx {
    pub cancel: Arc<AtomicBool>,
    /// The copy toast's pause: the job waits at its next check while this is set (cancel still ends it).
    pub pause: Arc<AtomicBool>,
    pub progress: Arc<Progress>,
    resolve: Resolver,
    /// An "apply to all" answer, remembered for the rest of the job.
    sticky: Option<Choice>,
    pub trash: trash::Trash,
    /// Tests: pretend every rename crosses a filesystem (EXDEV), to exercise copy+verify+delete.
    pub simulate_exdev: bool,
    /// Tests and screenshots (`MINICE_FILES_THROTTLE_MS`): sleep this long per 1 MiB copied.
    pub throttle: Option<std::time::Duration>,
}

impl Ctx {
    pub fn new(trash: trash::Trash, resolve: Resolver) -> Self {
        Self {
            cancel: Arc::default(),
            pause: Arc::default(),
            progress: Arc::default(),
            resolve,
            sticky: None,
            trash,
            simulate_exdev: false,
            throttle: std::env::var("MINICE_FILES_THROTTLE_MS").ok().and_then(|v| v.parse().ok()).map(std::time::Duration::from_millis),
        }
    }
    /// Checked per chunk and per item: waits here while paused, then says whether the job was cancelled.
    pub fn cancelled(&self) -> bool {
        while self.pause.load(Ordering::Relaxed) && !self.cancel.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        self.cancel.load(Ordering::Relaxed)
    }
    fn ask(&mut self, c: &Conflict) -> Choice {
        if let Some(s) = self.sticky {
            return s;
        }
        let a = (self.resolve)(c);
        if a.apply_to_all && a.choice != Choice::Cancel {
            self.sticky = Some(a.choice);
        }
        a.choice
    }
}

/// Result of a job: what happened per item and what undo needs.
#[derive(Debug, Default, Clone)]
pub struct Report {
    pub done: Vec<PathBuf>,
    pub skipped: usize,
    pub errors: Vec<(PathBuf, String)>,
    pub cancelled: bool,
    pub undo: Option<Undo>,
    /// Old items moved to the Trash by "Replace" (a failure after that must say where they are).
    pub replaced: Vec<PathBuf>,
}

impl Report {
    pub fn summary(&self) -> Option<String> {
        if self.errors.is_empty() {
            return None;
        }
        let (p, e) = &self.errors[0];
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string());
        Some(if self.errors.len() == 1 {
            format!("\u{201C}{name}\u{201D}: {e}")
        } else {
            format!("{} items failed. \u{201C}{name}\u{201D}: {e}", self.errors.len())
        })
    }
}

/// How to reverse the last operation.
#[derive(Debug, Clone)]
pub enum Undo {
    /// Items now at `.0` came from `.1`.
    Move(Vec<(PathBuf, PathBuf)>),
    Rename { now: PathBuf, before: PathBuf },
    Trash(Vec<trash::Trashed>),
    /// New items (copies, duplicates, new folder): undo moves them to the Trash.
    Created(Vec<PathBuf>),
}

impl Undo {
    pub fn label(&self) -> &'static str {
        match self {
            Undo::Move(_) => "Undo Move",
            Undo::Rename { .. } => "Undo Rename",
            Undo::Trash(_) => "Undo Move to Trash",
            Undo::Created(_) => "Undo Copy",
        }
    }
}

pub fn io_msg(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => "permission denied".into(),
        std::io::ErrorKind::NotFound => "no longer exists".into(),
        std::io::ErrorKind::AlreadyExists => "an item with that name already exists".into(),
        _ => {
            if e.raw_os_error() == Some(libc::ENOSPC) {
                "not enough free space".into()
            } else {
                let s = e.to_string();
                s.split(" (os error").next().unwrap_or(&s).to_lowercase()
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod testutil {
    use std::path::PathBuf;
    /// A fresh temp dir under $HOME/buildfs/tmp/files-test-* (the only place tests may touch).
    pub fn tempdir(tag: &str) -> PathBuf {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let base = std::env::var_os("HOME").map(PathBuf::from).expect("HOME").join("buildfs/tmp");
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = base.join(format!("files-test-{}-{}-{}", tag, std::process::id(), n));
        assert!(d.to_string_lossy().contains("/buildfs/tmp/files-test-"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}
