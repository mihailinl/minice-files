//! Background job queue: every operation runs on its own thread; the UI only reads atomics and gets
//! events (conflict questions, completion) through a sink.
use super::trash::Trash;
use crate::lang::{fill, tr, trf, trk, trn};
use super::{fsops, Answer, Choice, Conflict, Ctx, Progress, Report, Undo};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum JobKind {
    Copy { srcs: Vec<PathBuf>, dst: PathBuf },
    Move { srcs: Vec<PathBuf>, dst: PathBuf },
    /// A mouse drop: move within a filesystem, copy across (Finder's rule).
    Drop { srcs: Vec<PathBuf>, dst: PathBuf },
    Duplicate(Vec<PathBuf>),
    Trash(Vec<PathBuf>),
    Delete(Vec<PathBuf>),
    Undo(Undo),
    /// Compress the items into one archive next to them (`zip`, else `tar.gz`).
    Compress(Vec<PathBuf>),
}

impl JobKind {
    pub fn title(&self) -> String {
        // one item by its name, several by their count: (one, several) templates, `{what}` / `{n}` and `{dst}`
        let say = |v: &Vec<PathBuf>, one: &'static str, several: &'static str, dst: Option<&PathBuf>| {
            let dst = dst.map(|p| p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into())).unwrap_or_default();
            if v.len() == 1 {
                let what = v[0].file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                trf(one, &[("what", &what), ("dst", &dst)])
            } else {
                fill(&trn(several, v.len() as u64), &[("dst", &dst)])
            }
        };
        match self {
            JobKind::Copy { srcs, dst } => say(srcs, trk!("Copying \u{201C}{what}\u{201D} to \u{201C}{dst}\u{201D}"), trk!("Copying {n} item to \u{201C}{dst}\u{201D}|Copying {n} items to \u{201C}{dst}\u{201D}"), Some(dst)),
            JobKind::Move { srcs, dst } | JobKind::Drop { srcs, dst } => say(srcs, trk!("Moving \u{201C}{what}\u{201D} to \u{201C}{dst}\u{201D}"), trk!("Moving {n} item to \u{201C}{dst}\u{201D}|Moving {n} items to \u{201C}{dst}\u{201D}"), Some(dst)),
            JobKind::Duplicate(v) => say(v, trk!("Duplicating \u{201C}{what}\u{201D}"), trk!("Duplicating {n} item|Duplicating {n} items"), None),
            JobKind::Trash(v) => say(v, trk!("Moving \u{201C}{what}\u{201D} to the Trash"), trk!("Moving {n} item to the Trash|Moving {n} items to the Trash"), None),
            JobKind::Delete(v) => say(v, trk!("Deleting \u{201C}{what}\u{201D}"), trk!("Deleting {n} item|Deleting {n} items"), None),
            JobKind::Undo(u) => tr(u.label()).to_string(),
            JobKind::Compress(v) => say(v, trk!("Compressing \u{201C}{what}\u{201D}"), trk!("Compressing {n} item|Compressing {n} items"), None),
        }
    }
}

#[derive(Debug, Clone)]
pub enum JobEvent {
    Conflict { job: u64, conflict: Conflict, reply: mpsc::Sender<Answer> },
    Finished { job: u64, report: Report },
}

#[derive(Debug, Clone)]
pub struct Job {
    pub id: u64,
    pub title: String,
    pub progress: Arc<Progress>,
    pub cancel: Arc<AtomicBool>,
    pub pause: Arc<AtomicBool>,
    pub started: Instant,
    /// copies and moves show the progress toast; quick jobs (trash, rename, undo) do not
    pub kind: &'static str,
}

/// Start a job thread. `sink` is called from the job thread.
pub fn spawn(id: u64, kind: JobKind, trash: Trash, sink: impl Fn(JobEvent) + Send + Sync + 'static) -> Job {
    let sink = Arc::new(sink);
    let cancel = Arc::new(AtomicBool::new(false));
    let s2 = sink.clone();
    let c2 = cancel.clone();
    let resolver = Box::new(move |c: &Conflict| {
        let (tx, rx) = mpsc::channel();
        s2(JobEvent::Conflict { job: id, conflict: c.clone(), reply: tx });
        loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(a) => return a,
                Err(mpsc::RecvTimeoutError::Timeout) if !c2.load(Ordering::Relaxed) => continue,
                _ => return Answer { choice: Choice::Cancel, apply_to_all: false },
            }
        }
    });
    let mut ctx = Ctx::new(trash, resolver);
    ctx.cancel = cancel.clone();
    let tag = match &kind {
        JobKind::Copy { .. } | JobKind::Duplicate(_) => "copy",
        JobKind::Move { .. } | JobKind::Drop { .. } => "move",
        JobKind::Compress(_) => "compress",
        _ => "other",
    };
    let job = Job { id, title: kind.title(), progress: ctx.progress.clone(), cancel, pause: ctx.pause.clone(), started: Instant::now(), kind: tag };
    std::thread::Builder::new()
        .name(format!("job-{id}"))
        .spawn(move || {
            let report = match &kind {
                JobKind::Copy { srcs, dst } => fsops::copy_items(srcs, dst, &mut ctx),
                JobKind::Move { srcs, dst } => fsops::move_items(srcs, dst, &mut ctx),
                JobKind::Drop { srcs, dst } => fsops::drop_items(srcs, dst, &mut ctx),
                JobKind::Duplicate(v) => fsops::duplicate_items(v, &mut ctx),
                JobKind::Trash(v) => fsops::trash_items(v, &mut ctx),
                JobKind::Delete(v) => fsops::delete_items(v, &mut ctx),
                JobKind::Undo(u) => fsops::undo(u, &mut ctx),
                JobKind::Compress(v) => super::archive::compress(v, &mut ctx),
            };
            sink(JobEvent::Finished { job: id, report });
        })
        .expect("spawn job thread");
    job
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::testutil::tempdir;
    use std::sync::Mutex;

    #[test]
    fn titles_in_russian() {
        let many = |n: usize| (0..n).map(|i| PathBuf::from(format!("/a/{i}"))).collect::<Vec<_>>();
        let dst = PathBuf::from("/b/Docs");
        minice_glass::i18n::scoped(minice_glass::i18n::Lang::Ru, || {
            assert_eq!(JobKind::Copy { srcs: many(21), dst: dst.clone() }.title(), "Копирование 21 объекта в «Docs»");
            assert_eq!(JobKind::Copy { srcs: many(5), dst: dst.clone() }.title(), "Копирование 5 объектов в «Docs»");
            assert_eq!(JobKind::Trash(many(1)).title(), "Перемещение «0» в корзину");
        });
        assert_eq!(JobKind::Copy { srcs: many(2), dst }.title(), "Copying 2 items to \u{201C}Docs\u{201D}");
    }

    #[test]
    fn job_asks_through_sink_and_finishes() {
        let d = tempdir("jobs");
        std::fs::create_dir(d.join("dst")).unwrap();
        std::fs::write(d.join("a"), "new").unwrap();
        std::fs::write(d.join("dst/a"), "old").unwrap();
        let (tx, rx) = mpsc::channel::<JobEvent>();
        let tx = Mutex::new(tx);
        let job = spawn(1, JobKind::Copy { srcs: vec![d.join("a")], dst: d.join("dst") }, Trash::at(d.join(".trash")), move |e| {
            tx.lock().unwrap().send(e).unwrap();
        });
        assert!(job.title.contains("Copying"));
        match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
            JobEvent::Conflict { conflict, reply, .. } => {
                assert_eq!(conflict.dst, d.join("dst/a"));
                reply.send(Answer { choice: Choice::KeepBoth, apply_to_all: false }).unwrap();
            }
            e => panic!("{e:?}"),
        }
        match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
            JobEvent::Finished { report, .. } => assert_eq!(report.done, vec![d.join("dst/a 2")]),
            e => panic!("{e:?}"),
        }
        assert_eq!(std::fs::read_to_string(d.join("dst/a")).unwrap(), "old");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn pause_holds_the_job_at_its_next_check() {
        let d = tempdir("jobpause");
        let ctx = Ctx::new(Trash::at(d.join(".trash")), Box::new(|_: &Conflict| Answer { choice: Choice::Skip, apply_to_all: false }));
        ctx.pause.store(true, Ordering::Relaxed);
        let p = ctx.pause.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            p.store(false, Ordering::Relaxed);
        });
        let t0 = Instant::now();
        assert!(!ctx.cancelled());
        assert!(t0.elapsed() >= Duration::from_millis(140), "waited while paused");
        // cancel ends a pause at once
        ctx.pause.store(true, Ordering::Relaxed);
        let c = ctx.cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            c.store(true, Ordering::Relaxed);
        });
        assert!(ctx.cancelled());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn cancel_while_waiting_for_answer() {
        let d = tempdir("jobcancel");
        std::fs::create_dir(d.join("dst")).unwrap();
        std::fs::write(d.join("a"), "new").unwrap();
        std::fs::write(d.join("dst/a"), "old").unwrap();
        let (tx, rx) = mpsc::channel::<JobEvent>();
        let tx = Mutex::new(tx);
        let job = spawn(2, JobKind::Move { srcs: vec![d.join("a")], dst: d.join("dst") }, Trash::at(d.join(".trash")), move |e| {
            tx.lock().unwrap().send(e).unwrap();
        });
        let JobEvent::Conflict { reply, .. } = rx.recv_timeout(Duration::from_secs(5)).unwrap() else { panic!() };
        job.cancel.store(true, Ordering::Relaxed);
        let JobEvent::Finished { report, .. } = rx.recv_timeout(Duration::from_secs(5)).unwrap() else { panic!() };
        drop(reply);
        assert!(report.cancelled);
        assert_eq!(std::fs::read_to_string(d.join("dst/a")).unwrap(), "old");
        assert!(d.join("a").exists());
        std::fs::remove_dir_all(d).unwrap();
    }
}
