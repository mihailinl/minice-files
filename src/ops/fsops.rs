//! The operations themselves (blocking; called on job threads).
use crate::lang::{tr, trf, trn};
use super::naming;
use super::{io_msg, Choice, Conflict, Ctx, Report, Undo};
use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

fn cstr(p: &Path) -> io::Result<CString> {
    CString::new(p.as_os_str().as_bytes()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, tr("NUL in path")))
}

/// rename(2) that fails with AlreadyExists instead of replacing (renameat2 RENAME_NOREPLACE). On filesystems
/// without it (EINVAL) it falls back to an exists check + rename (a tiny race, but never a silent overwrite of
/// what the check saw).
pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    let (a, b) = (cstr(from)?, cstr(to)?);
    // SAFETY: valid C strings; AT_FDCWD resolves relative paths against the cwd.
    let r = unsafe { libc::renameat2(libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), libc::RENAME_NOREPLACE) };
    if r == 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    if e.raw_os_error() == Some(libc::EINVAL) || e.raw_os_error() == Some(libc::ENOSYS) {
        if fs::symlink_metadata(to).is_ok() {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        return fs::rename(from, to);
    }
    Err(e)
}

const FICLONE: libc::c_ulong = 0x4004_9409;
const CHUNK: usize = 16 << 20;

/// Copy one regular file to a NEW path (O_EXCL), with reflink, then copy_file_range, then read/write.
/// Progress is added per chunk; cancel is checked per chunk. On any failure the new file is removed.
pub fn copy_file(src: &Path, dst: &Path, ctx: &Ctx) -> io::Result<()> {
    let mut s = File::open(src)?;
    let meta = s.metadata()?;
    let mut d = OpenOptions::new().write(true).create_new(true).mode(meta.mode() & 0o7777 | 0o200).open(dst)?;
    let r = copy_data(&mut s, &mut d, meta.len(), ctx).map(|_| {
        // keep the source's permissions and times
        let _ = fs::set_permissions(dst, fs::Permissions::from_mode(meta.mode() & 0o7777));
        let times = [
            libc::timespec { tv_sec: meta.atime() as _, tv_nsec: meta.atime_nsec() as _ },
            libc::timespec { tv_sec: meta.mtime() as _, tv_nsec: meta.mtime_nsec() as _ },
        ];
        // SAFETY: fd is open; times is a valid 2-element array.
        unsafe { libc::futimens(d.as_raw_fd(), times.as_ptr()) };
    });
    if r.is_err() {
        drop(d);
        let _ = fs::remove_file(dst);
    }
    r
}

fn copy_data(s: &mut File, d: &mut File, len: u64, ctx: &Ctx) -> io::Result<()> {
    let p = &ctx.progress;
    if len > 0 && ctx.throttle.is_none() {
        // SAFETY: both fds are open; FICLONE shares extents (btrfs, xfs) or fails with EOPNOTSUPP/EXDEV.
        if unsafe { libc::ioctl(d.as_raw_fd(), FICLONE, s.as_raw_fd()) } == 0 {
            p.done_bytes.fetch_add(len, Ordering::Relaxed);
            return Ok(());
        }
    }
    let mut copied: u64 = 0;
    let mut use_cfr = true;
    loop {
        if ctx.cancelled() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        if use_cfr {
            // SAFETY: fds are open; null offsets use and advance the file positions.
            let chunk = if let Some(t) = ctx.throttle {
                std::thread::sleep(t);
                1 << 20
            } else {
                CHUNK
            };
            let n = unsafe { libc::copy_file_range(s.as_raw_fd(), std::ptr::null_mut(), d.as_raw_fd(), std::ptr::null_mut(), chunk, 0) };
            if n > 0 {
                copied += n as u64;
                p.done_bytes.fetch_add(n as u64, Ordering::Relaxed);
                continue;
            }
            if n == 0 {
                break;
            }
            let e = io::Error::last_os_error();
            match e.raw_os_error() {
                // not supported here (old kernel, special fs): fall back, but only before any data moved
                Some(libc::EXDEV | libc::ENOSYS | libc::EINVAL | libc::EOPNOTSUPP | libc::EPERM) if copied == 0 => use_cfr = false,
                Some(libc::EINTR) => {}
                _ => return Err(e),
            }
        } else {
            let mut buf = vec![0u8; 1 << 20];
            loop {
                if ctx.cancelled() {
                    return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
                }
                let n = match s.read(&mut buf) {
                    Ok(0) => return Ok(()),
                    Ok(n) => n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(e),
                };
                d.write_all(&buf[..n])?;
                p.done_bytes.fetch_add(n as u64, Ordering::Relaxed);
            }
        }
    }
    Ok(())
}

/// One item a copy created, in creation order (a folder before its contents). Rollback and the source
/// deletion of a cross-filesystem move touch exactly these paths and nothing else.
#[derive(Debug, Clone)]
pub struct Made {
    pub src: PathBuf,
    pub dst: PathBuf,
    pub kind: MadeKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MadeKind {
    Dir,
    /// The source link's identity and target when it was copied.
    Link { id: Ident, target: PathBuf },
    /// The source file's size and identity when it was copied.
    File { len: u64, id: Ident },
}

/// Who a source item is: device, inode, mtime and ctime (ns). ctime cannot be set from userspace, so any write,
/// chmod, rename-over or replacement since the copy changes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ident {
    dev: u64,
    ino: u64,
    mtime: i128,
    ctime: i128,
}

fn ident(m: &fs::Metadata) -> Ident {
    Ident { dev: m.dev(), ino: m.ino(), mtime: m.mtime() as i128 * 1_000_000_000 + m.mtime_nsec() as i128, ctime: m.ctime() as i128 * 1_000_000_000 + m.ctime_nsec() as i128 }
}

/// Copy a file, a symlink (as a link) or a whole folder to a NEW path. Special files are skipped. Every item
/// created is recorded in `made`.
pub fn copy_tree(src: &Path, dst: &Path, ctx: &Ctx, errors: &mut Vec<(PathBuf, String)>, made: &mut Vec<Made>) -> io::Result<()> {
    if ctx.cancelled() {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
    }
    let m = fs::symlink_metadata(src)?;
    let ft = m.file_type();
    ctx.progress.set_current(src);
    if ft.is_symlink() {
        let t = fs::read_link(src)?;
        std::os::unix::fs::symlink(&t, dst)?;
        made.push(Made { src: src.to_path_buf(), dst: dst.to_path_buf(), kind: MadeKind::Link { id: ident(&m), target: t } });
    } else if ft.is_dir() {
        fs::create_dir(dst)?;
        made.push(Made { src: src.to_path_buf(), dst: dst.to_path_buf(), kind: MadeKind::Dir });
        let rd = match fs::read_dir(src) {
            Ok(rd) => rd,
            Err(e) => {
                errors.push((src.to_path_buf(), io_msg(&e)));
                return Ok(());
            }
        };
        for e in rd {
            let e = match e {
                Ok(e) => e,
                Err(err) => {
                    errors.push((src.to_path_buf(), io_msg(&err)));
                    continue;
                }
            };
            let (s, d) = (e.path(), dst.join(e.file_name()));
            if let Err(err) = copy_tree(&s, &d, ctx, errors, made) {
                if err.kind() == io::ErrorKind::Interrupted {
                    return Err(err);
                }
                errors.push((s, io_msg(&err)));
            }
        }
        let _ = fs::set_permissions(dst, fs::Permissions::from_mode(m.mode() & 0o7777));
    } else if ft.is_file() {
        copy_file(src, dst, ctx)?;
        made.push(Made { src: src.to_path_buf(), dst: dst.to_path_buf(), kind: MadeKind::File { len: m.len(), id: ident(&m) } });
    } else {
        errors.push((src.to_path_buf(), tr("special files (devices, sockets, pipes) are not copied").into()));
    }
    ctx.progress.done_items.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

/// Undo a partial copy: remove what it created, newest first; a folder that is not empty stays.
pub fn rollback(made: &[Made]) {
    for m in made.iter().rev() {
        let _ = if m.kind == MadeKind::Dir { fs::remove_dir(&m.dst) } else { fs::remove_file(&m.dst) };
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: runs between the copy and the source deletion of a cross-filesystem move.
    pub static AFTER_COPY: std::cell::RefCell<Option<Box<dyn Fn()>>> = const { std::cell::RefCell::new(None) };
    /// Tests: treat this folder as a mount point of another filesystem.
    pub static FAKE_MOUNT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

fn is_fake_mount(_p: &Path) -> bool {
    #[cfg(test)]
    {
        return FAKE_MOUNT.with(|f| f.borrow().as_deref() == Some(_p));
    }
    #[allow(unreachable_code)]
    false
}

fn lstat_at(dirfd: libc::c_int, name: &CString) -> io::Result<libc::stat> {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: valid fd, C string and out pointer.
    if unsafe { libc::fstatat(dirfd, name.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(st)
}

fn open_dir_at(dirfd: libc::c_int, name: &CString) -> io::Result<std::os::fd::OwnedFd> {
    // SAFETY: valid fd and C string; O_NOFOLLOW refuses a symlink swapped in after the lstat.
    let fd = unsafe { libc::openat(dirfd, name.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a fresh fd we own.
    Ok(unsafe { <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(fd) })
}

fn other_volume() -> io::Error {
    io::Error::other(tr("it is on another volume (a mount point), so it was not deleted"))
}

/// Delete a file, link or folder permanently, through directory fds (`*at` calls, O_NOFOLLOW): links are
/// removed, never followed, a folder swapped for a link mid-walk is refused, and the walk never crosses into
/// another filesystem (a mount point inside is refused and reported).
pub fn delete_tree(p: &Path, ctx: Option<&Ctx>) -> io::Result<()> {
    let name = p.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, tr("no file name")))?;
    let parent = p.parent().filter(|q| !q.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let pfd = open_dir_at(libc::AT_FDCWD, &cstr(parent)?)?;
    use std::os::fd::AsRawFd;
    let mut pst: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: valid fd and out pointer.
    unsafe { libc::fstat(pfd.as_raw_fd(), &mut pst) };
    let cname = CString::new(name.as_bytes()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, tr("NUL in name")))?;
    let st = lstat_at(pfd.as_raw_fd(), &cname)?;
    if st.st_mode & libc::S_IFMT == libc::S_IFDIR && st.st_dev != pst.st_dev {
        return Err(other_volume());
    }
    delete_at(pfd.as_raw_fd(), &cname, st.st_dev, p, ctx)
}

fn delete_at(dirfd: libc::c_int, name: &CString, dev: libc::dev_t, shown: &Path, ctx: Option<&Ctx>) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let st = lstat_at(dirfd, name)?;
    if st.st_mode & libc::S_IFMT == libc::S_IFDIR {
        if st.st_dev != dev || is_fake_mount(shown) {
            return Err(other_volume());
        }
        let fd = open_dir_at(dirfd, name)?;
        let mut fst: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: valid fd and out pointer.
        unsafe { libc::fstat(fd.as_raw_fd(), &mut fst) };
        if fst.st_dev != st.st_dev || fst.st_ino != st.st_ino {
            return Err(io::Error::other(tr("the folder changed while it was being deleted")));
        }
        // list through the open fd (its /proc magic link is the opened folder itself, not a path lookup)
        let names: Vec<std::ffi::OsString> = fs::read_dir(format!("/proc/self/fd/{}", fd.as_raw_fd()))?.filter_map(|e| e.ok().map(|e| e.file_name())).collect();
        for n in names {
            if ctx.map(|c| c.cancelled()).unwrap_or(false) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
            }
            let cn = CString::new(n.as_bytes()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, tr("NUL in name")))?;
            delete_at(fd.as_raw_fd(), &cn, dev, &shown.join(&n), ctx)?;
        }
        // SAFETY: valid fd and C string.
        if unsafe { libc::unlinkat(dirfd, name.as_ptr(), libc::AT_REMOVEDIR) } != 0 {
            return Err(io::Error::last_os_error());
        }
    } else {
        // SAFETY: valid fd and C string.
        if unsafe { libc::unlinkat(dirfd, name.as_ptr(), 0) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    if let Some(c) = ctx {
        c.progress.done_items.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

/// Count items and regular-file bytes (no links followed).
pub fn scan(p: &Path) -> (u64, u64) {
    let Ok(m) = fs::symlink_metadata(p) else { return (0, 0) };
    if m.file_type().is_dir() {
        let mut acc = (1, 0);
        if let Ok(rd) = fs::read_dir(p) {
            for e in rd.flatten() {
                let (i, b) = scan(&e.path());
                acc.0 += i;
                acc.1 += b;
            }
        }
        acc
    } else if m.file_type().is_file() {
        (1, m.len())
    } else {
        (1, 0)
    }
}

fn is_inside(child: &Path, parent: &Path) -> bool {
    let c = fs::canonicalize(child).unwrap_or_else(|_| child.to_path_buf());
    let p = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
    c.starts_with(&p)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::symlink_metadata(a), fs::symlink_metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

fn prepare(srcs: &[PathBuf], ctx: &Ctx, with_bytes: bool) {
    ctx.progress.preparing.store(true, Ordering::Relaxed);
    let (mut items, mut bytes) = (0, 0);
    for s in srcs {
        if with_bytes {
            let (i, b) = scan(s);
            items += i;
            bytes += b;
        } else {
            items += 1;
        }
        ctx.progress.total_items.store(items, Ordering::Relaxed);
        ctx.progress.total_bytes.store(bytes, Ordering::Relaxed);
    }
    ctx.progress.preparing.store(false, Ordering::Relaxed);
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Copy,
    Move,
}

/// Decide the target path for `src` in `dst_dir`, asking about clashes. None = skip.
fn target_for(src: &Path, dst_dir: &Path, remaining: usize, ctx: &mut Ctx, report: &mut Report, mode: Mode) -> Result<Option<PathBuf>, ()> {
    let name = src.file_name().ok_or(())?;
    let dst = dst_dir.join(name);
    if fs::symlink_metadata(&dst).is_err() {
        return Ok(Some(dst));
    }
    let src_is_dir = fs::symlink_metadata(src).map(|m| m.is_dir()).unwrap_or(false);
    if same_file(src, &dst) {
        // copying an item onto itself makes a duplicate; moving it onto itself is a no-op
        return Ok(match mode {
            Mode::Copy => Some(naming::duplicate_name(dst_dir, &name.to_string_lossy(), src_is_dir)),
            Mode::Move => None,
        });
    }
    let dst_is_dir = fs::symlink_metadata(&dst).map(|m| m.is_dir()).unwrap_or(false);
    let c = Conflict { src: src.to_path_buf(), dst: dst.clone(), src_is_dir, dst_is_dir, remaining };
    match ctx.ask(&c) {
        Choice::Skip => {
            report.skipped += 1;
            Ok(None)
        }
        Choice::Cancel => Err(()),
        Choice::KeepBoth => Ok(Some(naming::keep_both_name(dst_dir, &name.to_string_lossy(), src_is_dir))),
        Choice::Replace => {
            if is_inside(&dst, src) || is_inside(src, &dst) {
                report.errors.push((src.to_path_buf(), tr("can't replace a folder with an item inside it").into()));
                return Ok(None);
            }
            // never destroy: the replaced item goes to the Trash
            match ctx.trash.trash(&dst) {
                Ok(_) => {
                    report.replaced.push(dst.clone());
                    Ok(Some(dst))
                }
                Err(e) => {
                    report.errors.push((dst.clone(), trf("couldn't move the old item to the Trash ({error})", &[("error", &io_msg(&e))])));
                    Ok(None)
                }
            }
        }
    }
}

fn transfer(srcs: &[PathBuf], dst_dir: &Path, ctx: &mut Ctx, mode: Mode) -> Report {
    let mut report = Report::default();
    prepare(srcs, ctx, true);
    let mut moved = Vec::new();
    for (i, src) in srcs.iter().enumerate() {
        if ctx.cancelled() {
            report.cancelled = true;
            break;
        }
        if fs::symlink_metadata(src).map(|m| m.is_dir()).unwrap_or(false) && is_inside(dst_dir, src) {
            report.errors.push((src.clone(), tr("can't put a folder inside itself").into()));
            continue;
        }
        let dst = match target_for(src, dst_dir, srcs.len() - i - 1, ctx, &mut report, mode) {
            Ok(Some(d)) => d,
            Ok(None) => continue,
            Err(()) => {
                report.cancelled = true;
                break;
            }
        };
        let r = match mode {
            Mode::Copy => copy_one(src, &dst, ctx, &mut report),
            Mode::Move => move_one(src, &dst, ctx, &mut report),
        };
        match r {
            Ok(()) => {
                if mode == Mode::Move {
                    moved.push((dst.clone(), src.clone()));
                }
                report.done.push(dst);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                report.cancelled = true;
                if report.replaced.contains(&dst) {
                    report.errors.push((src.clone(), tr("cancelled; the item it was replacing is in the Trash").into()));
                }
                break;
            }
            Err(e) => {
                let mut msg = io_msg(&e);
                if report.replaced.contains(&dst) {
                    msg.push_str(tr("; the item it was replacing is in the Trash"));
                }
                report.errors.push((src.clone(), msg))
            }
        }
    }
    report.undo = match mode {
        Mode::Move if !moved.is_empty() => Some(Undo::Move(moved)),
        Mode::Copy if !report.done.is_empty() => Some(Undo::Created(report.done.clone())),
        _ => None,
    };
    report
}

fn copy_one(src: &Path, dst: &Path, ctx: &Ctx, report: &mut Report) -> io::Result<()> {
    let mut made = Vec::new();
    let r = copy_tree(src, dst, ctx, &mut report.errors, &mut made);
    if let Err(e) = &r {
        if e.kind() == io::ErrorKind::Interrupted {
            // a cancelled copy leaves nothing half-made behind: only what this job created goes
            rollback(&made);
        }
    }
    r
}

/// rename, or (across filesystems) copy + verify + delete the source.
fn move_one(src: &Path, dst: &Path, ctx: &Ctx, report: &mut Report) -> io::Result<()> {
    ctx.progress.set_current(src);
    if !ctx.simulate_exdev {
        match rename_noreplace(src, dst) {
            Ok(()) => {
                let (i, b) = scan(dst);
                ctx.progress.done_items.fetch_add(i, Ordering::Relaxed);
                ctx.progress.done_bytes.fetch_add(b, Ordering::Relaxed);
                return Ok(());
            }
            Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {}
            Err(e) => return Err(e),
        }
    }
    let mut errs = Vec::new();
    let mut made = Vec::new();
    if let Err(e) = copy_tree(src, dst, ctx, &mut errs, &mut made) {
        // only what this job created goes (an existing `dst` is never touched)
        rollback(&made);
        return Err(e);
    }
    let verified = errs.is_empty()
        && made.iter().all(|m| match m.kind {
            MadeKind::File { len, .. } => fs::symlink_metadata(&m.dst).map(|d| d.len() == len).unwrap_or(false),
            _ => fs::symlink_metadata(&m.dst).is_ok(),
        });
    if !verified {
        rollback(&made);
        report.errors.extend(errs);
        return Err(io::Error::other(tr("the copy could not be verified, the original was kept")));
    }
    #[cfg(test)]
    AFTER_COPY.with(|h| {
        if let Some(f) = h.borrow().as_ref() {
            f()
        }
    });
    // delete exactly the sources that were copied, newest first: a file changed since its copy and a folder
    // that gained items during the move stay where they are
    let mut kept = 0;
    for m in made.iter().rev() {
        let gone = match &m.kind {
            MadeKind::Dir => fs::remove_dir(&m.src).is_ok(),
            MadeKind::Link { id, target } => match fs::symlink_metadata(&m.src) {
                Ok(cur) if cur.file_type().is_symlink() && ident(&cur) == *id && fs::read_link(&m.src).ok().as_ref() == Some(target) => fs::remove_file(&m.src).is_ok(),
                _ => false,
            },
            MadeKind::File { len, id } => match fs::symlink_metadata(&m.src) {
                Ok(cur) if cur.is_file() && cur.len() == *len && ident(&cur) == *id => fs::remove_file(&m.src).is_ok(),
                _ => false,
            },
        };
        if !gone {
            kept += 1;
        }
    }
    if kept > 0 {
        report.errors.push((src.to_path_buf(), trn("moved; {n} item that changed during the move was left in the original place|moved; {n} items that changed during the move were left in the original place", kept as u64)));
    }
    Ok(())
}

pub fn copy_items(srcs: &[PathBuf], dst_dir: &Path, ctx: &mut Ctx) -> Report {
    transfer(srcs, dst_dir, ctx, Mode::Copy)
}

pub fn move_items(srcs: &[PathBuf], dst_dir: &Path, ctx: &mut Ctx) -> Report {
    transfer(srcs, dst_dir, ctx, Mode::Move)
}

/// A mouse drop: items on the destination's filesystem move, the others copy (and the job's undo covers
/// whichever kind happened when it is only one kind).
pub fn drop_items(srcs: &[PathBuf], dst_dir: &Path, ctx: &mut Ctx) -> Report {
    let ddev = fs::metadata(dst_dir).map(|m| m.dev()).ok();
    let (same, other): (Vec<PathBuf>, Vec<PathBuf>) = srcs.iter().cloned().partition(|s| s.parent().and_then(|p| fs::metadata(p).ok()).map(|m| Some(m.dev()) == ddev).unwrap_or(false) && !ctx.simulate_exdev);
    if other.is_empty() {
        return move_items(&same, dst_dir, ctx);
    }
    if same.is_empty() {
        return copy_items(&other, dst_dir, ctx);
    }
    let mut a = move_items(&same, dst_dir, ctx);
    let b = copy_items(&other, dst_dir, ctx);
    a.done.extend(b.done);
    a.skipped += b.skipped;
    a.errors.extend(b.errors);
    a.cancelled |= b.cancelled;
    a.undo = None;
    a
}

/// Duplicate in place: "name copy.ext".
pub fn duplicate_items(srcs: &[PathBuf], ctx: &mut Ctx) -> Report {
    let mut report = Report::default();
    prepare(srcs, ctx, true);
    for src in srcs {
        if ctx.cancelled() {
            report.cancelled = true;
            break;
        }
        let (Some(dir), Some(name)) = (src.parent(), src.file_name()) else { continue };
        let is_dir = fs::symlink_metadata(src).map(|m| m.is_dir()).unwrap_or(false);
        let dst = naming::duplicate_name(dir, &name.to_string_lossy(), is_dir);
        match copy_one(src, &dst, ctx, &mut report) {
            Ok(()) => report.done.push(dst),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                report.cancelled = true;
                break;
            }
            Err(e) => report.errors.push((src.clone(), io_msg(&e))),
        }
    }
    if !report.done.is_empty() {
        report.undo = Some(Undo::Created(report.done.clone()));
    }
    report
}

pub fn trash_items(srcs: &[PathBuf], ctx: &mut Ctx) -> Report {
    let mut report = Report::default();
    prepare(srcs, ctx, false);
    let mut trashed = Vec::new();
    for src in srcs {
        if ctx.cancelled() {
            report.cancelled = true;
            break;
        }
        ctx.progress.set_current(src);
        match ctx.trash.trash(src) {
            Ok(t) => {
                report.done.push(t.file.clone());
                trashed.push(t);
            }
            Err(e) => report.errors.push((src.clone(), io_msg(&e))),
        }
        ctx.progress.done_items.fetch_add(1, Ordering::Relaxed);
    }
    if !trashed.is_empty() {
        report.undo = Some(Undo::Trash(trashed));
    }
    report
}

pub fn delete_items(srcs: &[PathBuf], ctx: &mut Ctx) -> Report {
    let mut report = Report::default();
    prepare(srcs, ctx, true);
    ctx.progress.total_bytes.store(0, Ordering::Relaxed);
    for src in srcs {
        match delete_tree(src, Some(ctx)) {
            Ok(()) => {
                // deleting inside a Trash's files/ also drops its .trashinfo (no orphan entries); only in a real
                // Trash, never in some other folder that happens to be called "files"
                if let (Some(dir), Some(name)) = (src.parent(), src.file_name()) {
                    if dir.file_name().map(|n| n == "files").unwrap_or(false) {
                        if let Some(t) = dir.parent().filter(|t| is_trash_dir(t, &ctx.trash.home)) {
                            let mut info = name.to_os_string();
                            info.push(".trashinfo");
                            let _ = fs::remove_file(t.join("info").join(info));
                        }
                    }
                }
                report.done.push(src.clone())
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                report.cancelled = true;
                break;
            }
            Err(e) => report.errors.push((src.clone(), io_msg(&e))),
        }
    }
    report
}

/// A freedesktop Trash directory: the home Trash, `$topdir/.Trash-$uid` or `$topdir/.Trash/$uid`.
fn is_trash_dir(t: &Path, home_trash: &Path) -> bool {
    // SAFETY: getuid has no failure modes.
    let uid = unsafe { libc::getuid() }.to_string();
    t == home_trash || t.file_name().map(|n| n.to_string_lossy() == format!(".Trash-{uid}")).unwrap_or(false) || (t.file_name().map(|n| n.to_string_lossy() == uid).unwrap_or(false) && t.parent().and_then(|p| p.file_name()).map(|n| n == ".Trash").unwrap_or(false))
}

pub fn new_folder(dir: &Path, name: Option<&str>) -> io::Result<PathBuf> {
    let p = match name {
        Some(n) => {
            naming::validate(n).map_err(|m| io::Error::new(io::ErrorKind::InvalidInput, m))?;
            dir.join(n)
        }
        None => naming::new_folder_name(dir),
    };
    fs::create_dir(&p)?;
    Ok(p)
}

pub fn rename(path: &Path, new_name: &str) -> io::Result<PathBuf> {
    naming::validate(new_name).map_err(|m| io::Error::new(io::ErrorKind::InvalidInput, m))?;
    let dst = path.with_file_name(new_name);
    if dst == path {
        return Ok(dst);
    }
    // a case-only rename on a case-insensitive fs would hit "exists" on itself; a hard link to the same file
    // under the other name is a real clash and must fail like any other
    let case_only = path.file_name().map(|n| n.to_string_lossy().to_lowercase() == new_name.to_lowercase()).unwrap_or(false);
    if case_only && same_file(path, &dst) {
        let tmp = naming::keep_both_name(path.parent().unwrap_or(Path::new("/")), new_name, false);
        rename_noreplace(path, &tmp)?;
        rename_noreplace(&tmp, &dst)?;
        return Ok(dst);
    }
    rename_noreplace(path, &dst)?;
    Ok(dst)
}

/// Reverse a previous operation. Never overwrites: an item whose old place is taken stays where it is.
pub fn undo(u: &Undo, ctx: &mut Ctx) -> Report {
    let mut report = Report::default();
    match u {
        Undo::Move(pairs) => {
            for (now, before) in pairs {
                let mut r = Report::default();
                if fs::symlink_metadata(before).is_ok() {
                    // something new has the old name: never replace it, leave the item where it is
                    report.errors.push((now.clone(), tr("an item with that name already exists in the original place").into()));
                    continue;
                }
                match move_one(now, before, ctx, &mut r) {
                    Ok(()) => report.done.push(before.clone()),
                    Err(e) => report.errors.push((now.clone(), io_msg(&e))),
                }
                report.errors.extend(r.errors);
            }
        }
        Undo::Rename { now, before } => match rename_noreplace(now, before) {
            Ok(()) => report.done.push(before.clone()),
            Err(e) => report.errors.push((now.clone(), io_msg(&e))),
        },
        Undo::Trash(items) => {
            for t in items {
                match ctx.trash.restore(t) {
                    Ok(()) => report.done.push(t.original.clone()),
                    Err(e) => report.errors.push((t.original.clone(), io_msg(&e))),
                }
            }
        }
        Undo::Created(paths) => {
            let r = trash_items(paths, ctx);
            report.done = r.done;
            report.errors = r.errors;
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::testutil::tempdir;
    use crate::ops::{trash::Trash, Answer};
    use std::sync::{Arc, Mutex};

    fn ctx(root: &Path, answers: Vec<Answer>) -> (Ctx, Arc<Mutex<Vec<Conflict>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        let mut answers = answers.into_iter();
        let c = Ctx::new(
            Trash::at(root.join(".trash")),
            Box::new(move |c: &Conflict| {
                s2.lock().unwrap().push(c.clone());
                answers.next().expect("unexpected conflict")
            }),
        );
        (c, seen)
    }
    fn ans(choice: Choice, all: bool) -> Answer {
        Answer { choice, apply_to_all: all }
    }
    fn rd(p: &Path) -> String {
        fs::read_to_string(p).unwrap()
    }

    #[test]
    fn copy_file_tree_and_symlinks() {
        let d = tempdir("copy");
        let (src, dst) = (d.join("src"), d.join("dst"));
        fs::create_dir_all(src.join("a/b")).unwrap();
        fs::create_dir(&dst).unwrap();
        fs::write(src.join("a/b/f.txt"), "data").unwrap();
        fs::write(src.join("big.bin"), vec![7u8; 3 << 20]).unwrap();
        fs::set_permissions(src.join("big.bin"), fs::Permissions::from_mode(0o751)).unwrap();
        std::os::unix::fs::symlink("a/b/f.txt", src.join("link")).unwrap();
        std::os::unix::fs::symlink("/nonexistent/target", src.join("broken")).unwrap();
        let (mut c, _) = ctx(&d, vec![]);
        let r = copy_items(&[src.join("a"), src.join("big.bin"), src.join("link"), src.join("broken")], &dst, &mut c);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(rd(&dst.join("a/b/f.txt")), "data");
        assert_eq!(fs::read(dst.join("big.bin")).unwrap().len(), 3 << 20);
        assert_eq!(fs::metadata(dst.join("big.bin")).unwrap().permissions().mode() & 0o777, 0o751);
        assert_eq!(fs::read_link(dst.join("link")).unwrap(), Path::new("a/b/f.txt"));
        assert_eq!(fs::read_link(dst.join("broken")).unwrap(), Path::new("/nonexistent/target"));
        assert_eq!(c.progress.done_bytes.load(Ordering::Relaxed), (3 << 20) + 4);
        assert!(matches!(r.undo, Some(Undo::Created(ref v)) if v.len() == 4));
        // mtime preserved
        assert_eq!(fs::metadata(dst.join("big.bin")).unwrap().mtime(), fs::metadata(src.join("big.bin")).unwrap().mtime());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn conflicts_never_overwrite_and_apply_to_all() {
        let d = tempdir("conflict");
        let (src, dst) = (d.join("src"), d.join("dst"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        for n in ["1.txt", "2.txt", "3.txt", "4.txt"] {
            fs::write(src.join(n), format!("new {n}")).unwrap();
            fs::write(dst.join(n), format!("old {n}")).unwrap();
        }
        let items: Vec<_> = ["1.txt", "2.txt", "3.txt", "4.txt"].iter().map(|n| src.join(n)).collect();
        // first: skip one, keep both one, then replace-all for the rest
        let (mut c, seen) = ctx(&d, vec![ans(Choice::Skip, false), ans(Choice::KeepBoth, false), ans(Choice::Replace, true)]);
        let r = copy_items(&items, &dst, &mut c);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(seen.lock().unwrap().len(), 3, "apply to all must stop asking");
        assert_eq!(seen.lock().unwrap()[0].remaining, 3);
        assert_eq!(rd(&dst.join("1.txt")), "old 1.txt");
        assert_eq!(rd(&dst.join("2.txt")), "old 2.txt");
        assert_eq!(rd(&dst.join("2 2.txt")), "new 2.txt");
        assert_eq!(rd(&dst.join("3.txt")), "new 3.txt");
        assert_eq!(rd(&dst.join("4.txt")), "new 4.txt");
        assert_eq!(r.skipped, 1);
        // replaced items went to the Trash, not to oblivion
        let trashed: Vec<String> = fs::read_dir(d.join(".trash/files")).unwrap().flatten().map(|e| rd(&e.path())).collect();
        assert!(trashed.contains(&"old 3.txt".to_string()) && trashed.contains(&"old 4.txt".to_string()), "{trashed:?}");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn cancel_choice_stops_the_job() {
        let d = tempdir("cancelchoice");
        fs::create_dir_all(d.join("dst")).unwrap();
        fs::write(d.join("a"), "new").unwrap();
        fs::write(d.join("dst/a"), "old").unwrap();
        fs::write(d.join("b"), "b").unwrap();
        let (mut c, _) = ctx(&d, vec![ans(Choice::Cancel, false)]);
        let r = move_items(&[d.join("a"), d.join("b")], &d.join("dst"), &mut c);
        assert!(r.cancelled);
        assert_eq!(rd(&d.join("dst/a")), "old");
        assert!(d.join("b").exists() && !d.join("dst/b").exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn copy_into_same_folder_duplicates() {
        let d = tempdir("dupself");
        fs::write(d.join("x.txt"), "x").unwrap();
        let (mut c, seen) = ctx(&d, vec![]);
        let r = copy_items(&[d.join("x.txt")], &d, &mut c);
        assert!(seen.lock().unwrap().is_empty());
        assert_eq!(r.done, vec![d.join("x copy.txt")]);
        let r = duplicate_items(&[d.join("x.txt")], &mut c);
        assert_eq!(r.done, vec![d.join("x copy 2.txt")]);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn folder_into_itself_is_refused() {
        let d = tempdir("selfnest");
        fs::create_dir_all(d.join("a/b")).unwrap();
        let (mut c, _) = ctx(&d, vec![]);
        let r = copy_items(&[d.join("a")], &d.join("a/b"), &mut c);
        assert_eq!(r.errors.len(), 1);
        assert!(!d.join("a/b/a").exists());
        let r = move_items(&[d.join("a")], &d.join("a/b"), &mut c);
        assert_eq!(r.errors.len(), 1);
        assert!(d.join("a/b").exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn move_same_fs_and_undo() {
        let d = tempdir("move");
        fs::create_dir_all(d.join("dst")).unwrap();
        fs::create_dir_all(d.join("dir/sub")).unwrap();
        fs::write(d.join("dir/sub/f"), "f").unwrap();
        fs::write(d.join("g"), "g").unwrap();
        let (mut c, _) = ctx(&d, vec![]);
        let r = move_items(&[d.join("dir"), d.join("g")], &d.join("dst"), &mut c);
        assert!(r.errors.is_empty());
        assert_eq!(rd(&d.join("dst/dir/sub/f")), "f");
        assert!(!d.join("dir").exists());
        let u = r.undo.unwrap();
        let r = undo(&u, &mut c);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(rd(&d.join("dir/sub/f")), "f");
        assert_eq!(rd(&d.join("g")), "g");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn cross_device_move_copies_verifies_deletes() {
        let d = tempdir("exdev");
        fs::create_dir_all(d.join("src/tree/deep")).unwrap();
        fs::create_dir_all(d.join("dst")).unwrap();
        fs::write(d.join("src/tree/deep/a"), vec![1u8; 100_000]).unwrap();
        fs::write(d.join("src/tree/b"), "b").unwrap();
        let outside = d.join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("keep"), "keep").unwrap();
        std::os::unix::fs::symlink(&outside, d.join("src/tree/link-to-outside")).unwrap();
        let (mut c, _) = ctx(&d, vec![]);
        c.simulate_exdev = true;
        let r = move_items(&[d.join("src/tree")], &d.join("dst"), &mut c);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert!(!d.join("src/tree").exists(), "source removed after verify");
        assert_eq!(fs::read(d.join("dst/tree/deep/a")).unwrap().len(), 100_000);
        assert!(fs::symlink_metadata(d.join("dst/tree/link-to-outside")).unwrap().file_type().is_symlink());
        // deleting the source tree did not follow the link
        assert_eq!(rd(&outside.join("keep")), "keep");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn permission_errors_are_reported_and_source_kept() {
        let d = tempdir("perm");
        fs::create_dir_all(d.join("src/locked")).unwrap();
        fs::write(d.join("src/locked/secret"), "s").unwrap();
        fs::write(d.join("src/ok"), "ok").unwrap();
        fs::create_dir(d.join("dst")).unwrap();
        fs::set_permissions(d.join("src/locked"), fs::Permissions::from_mode(0o000)).unwrap();
        let (mut c, _) = ctx(&d, vec![]);
        // copy: the unreadable folder is reported, the rest copies
        let r = copy_items(&[d.join("src/locked"), d.join("src/ok")], &d.join("dst"), &mut c);
        assert_eq!(r.errors.len(), 1, "{:?}", r.errors);
        assert!(r.errors[0].1.contains("permission"), "{:?}", r.errors);
        assert_eq!(rd(&d.join("dst/ok")), "ok");
        // cross-device move of an unreadable folder keeps the source
        let (mut c, _) = ctx(&d, vec![]);
        c.simulate_exdev = true;
        fs::create_dir(d.join("dst2")).unwrap();
        let r = move_items(&[d.join("src/locked")], &d.join("dst2"), &mut c);
        assert!(!r.errors.is_empty());
        fs::set_permissions(d.join("src/locked"), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(rd(&d.join("src/locked/secret")), "s");
        assert!(!d.join("dst2/locked").exists());
        // writing into a read-only folder fails cleanly
        fs::set_permissions(d.join("dst2"), fs::Permissions::from_mode(0o555)).unwrap();
        let (mut c, _) = ctx(&d, vec![]);
        let r = copy_items(&[d.join("src/ok")], &d.join("dst2"), &mut c);
        assert_eq!(r.errors.len(), 1);
        fs::set_permissions(d.join("dst2"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn delete_never_follows_symlinks() {
        let d = tempdir("delete");
        let outside = d.join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("precious"), "p").unwrap();
        fs::create_dir_all(d.join("victim/inner")).unwrap();
        std::os::unix::fs::symlink(&outside, d.join("victim/inner/dirlink")).unwrap();
        std::os::unix::fs::symlink(outside.join("precious"), d.join("victim/filelink")).unwrap();
        std::os::unix::fs::symlink(&outside, d.join("toplink")).unwrap();
        let (mut c, _) = ctx(&d, vec![]);
        let r = delete_items(&[d.join("victim"), d.join("toplink")], &mut c);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert!(!d.join("victim").exists() && fs::symlink_metadata(d.join("toplink")).is_err());
        assert_eq!(rd(&outside.join("precious")), "p");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn trash_and_undo_restores() {
        let d = tempdir("trashundo");
        fs::write(d.join("a"), "a").unwrap();
        fs::create_dir(d.join("b")).unwrap();
        let (mut c, _) = ctx(&d, vec![]);
        let r = trash_items(&[d.join("a"), d.join("b")], &mut c);
        assert!(r.errors.is_empty());
        assert!(!d.join("a").exists() && !d.join("b").exists());
        let r = undo(r.undo.as_ref().unwrap(), &mut c);
        assert!(r.errors.is_empty());
        assert_eq!(rd(&d.join("a")), "a");
        assert!(d.join("b").is_dir());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn rename_new_folder_and_undo() {
        let d = tempdir("rename");
        fs::write(d.join("a"), "a").unwrap();
        fs::write(d.join("taken"), "t").unwrap();
        assert_eq!(rename(&d.join("a"), "taken").unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(rd(&d.join("taken")), "t");
        assert!(rename(&d.join("a"), "x/y").is_err());
        let p = rename(&d.join("a"), "b").unwrap();
        assert_eq!(rd(&p), "a");
        let (mut c, _) = ctx(&d, vec![]);
        undo(&Undo::Rename { now: p, before: d.join("a") }, &mut c);
        assert_eq!(rd(&d.join("a")), "a");
        let f1 = new_folder(&d, None).unwrap();
        let f2 = new_folder(&d, None).unwrap();
        assert_eq!(f1, d.join("untitled folder"));
        assert_eq!(f2, d.join("untitled folder 2"));
        assert!(new_folder(&d, Some("untitled folder")).is_err());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn drop_moves_on_same_fs_and_copies_across() {
        let d = tempdir("drop");
        fs::create_dir_all(d.join("dst")).unwrap();
        fs::write(d.join("a"), "a").unwrap();
        let (mut c, _) = ctx(&d, vec![]);
        let r = drop_items(&[d.join("a")], &d.join("dst"), &mut c);
        assert!(r.errors.is_empty());
        assert!(!d.join("a").exists() && d.join("dst/a").exists(), "same filesystem: move");
        fs::write(d.join("b"), "b").unwrap();
        let (mut c, _) = ctx(&d, vec![]);
        c.simulate_exdev = true;
        let r = drop_items(&[d.join("b")], &d.join("dst"), &mut c);
        assert!(r.errors.is_empty());
        assert!(d.join("b").exists() && d.join("dst/b").exists(), "across filesystems: copy, source kept");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn undo_of_cross_device_move_never_destroys_a_new_item() {
        let d = tempdir("undoexdev");
        fs::create_dir_all(d.join("Photos")).unwrap();
        fs::write(d.join("Photos/old.jpg"), "old").unwrap();
        fs::create_dir(d.join("usb")).unwrap();
        let (mut c, _) = ctx(&d, vec![]);
        c.simulate_exdev = true;
        let r = move_items(&[d.join("Photos")], &d.join("usb"), &mut c);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        // a new Photos appears where the old one was
        fs::create_dir(d.join("Photos")).unwrap();
        fs::write(d.join("Photos/new.jpg"), "new").unwrap();
        let r = undo(r.undo.as_ref().unwrap(), &mut c);
        assert_eq!(r.errors.len(), 1);
        assert_eq!(rd(&d.join("Photos/new.jpg")), "new");
        assert_eq!(rd(&d.join("usb/Photos/old.jpg")), "old");
        // the move itself onto an existing name (a race past the conflict check) leaves both alone
        let mut rep = Report::default();
        assert!(move_one(&d.join("usb/Photos"), &d.join("Photos"), &c, &mut rep).is_err());
        assert_eq!(rd(&d.join("Photos/new.jpg")), "new");
        assert_eq!(rd(&d.join("usb/Photos/old.jpg")), "old");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn cancelled_copy_onto_existing_name_keeps_it() {
        let d = tempdir("cancelexisting");
        fs::write(d.join("src"), "new").unwrap();
        fs::write(d.join("dst"), "precious").unwrap();
        let (c, _) = ctx(&d, vec![]);
        c.cancel.store(true, Ordering::Relaxed);
        let mut rep = Report::default();
        assert!(copy_one(&d.join("src"), &d.join("dst"), &c, &mut rep).is_err());
        assert_eq!(rd(&d.join("dst")), "precious");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn cross_device_move_keeps_what_changed_during_it() {
        let d = tempdir("exdevrace");
        fs::create_dir_all(d.join("Downloads")).unwrap();
        fs::write(d.join("Downloads/done.iso"), "complete").unwrap();
        fs::write(d.join("Downloads/growing.part"), "first half").unwrap();
        fs::create_dir(d.join("usb")).unwrap();
        let dd = d.clone();
        AFTER_COPY.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || {
                // a download keeps writing, and a new one starts, after the copy and before the delete
                fs::write(dd.join("Downloads/growing.part"), "first half + second half").unwrap();
                fs::write(dd.join("Downloads/new.part"), "brand new").unwrap();
            }))
        });
        let (mut c, _) = ctx(&d, vec![]);
        c.simulate_exdev = true;
        let r = move_items(&[d.join("Downloads")], &d.join("usb"), &mut c);
        AFTER_COPY.with(|h| *h.borrow_mut() = None);
        assert_eq!(r.errors.len(), 1, "the kept items are reported: {:?}", r.errors);
        assert_eq!(rd(&d.join("Downloads/growing.part")), "first half + second half");
        assert_eq!(rd(&d.join("Downloads/new.part")), "brand new");
        assert!(!d.join("Downloads/done.iso").exists(), "unchanged copied files are moved");
        assert_eq!(rd(&d.join("usb/Downloads/done.iso")), "complete");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn delete_stops_at_mount_points_and_never_follows_a_swapped_link() {
        let d = tempdir("deletemount");
        fs::create_dir_all(d.join("victim/mnt/usb")).unwrap();
        fs::write(d.join("victim/mnt/usb/precious"), "p").unwrap();
        fs::write(d.join("victim/a"), "a").unwrap();
        FAKE_MOUNT.with(|f| *f.borrow_mut() = Some(d.join("victim/mnt/usb")));
        let (mut c, _) = ctx(&d, vec![]);
        let r = delete_items(&[d.join("victim")], &mut c);
        FAKE_MOUNT.with(|f| *f.borrow_mut() = None);
        assert_eq!(r.errors.len(), 1);
        assert!(r.errors[0].1.contains("another volume"), "{:?}", r.errors);
        assert_eq!(rd(&d.join("victim/mnt/usb/precious")), "p");
        // opening a folder by a name that is now a symlink is refused (O_NOFOLLOW)
        fs::create_dir(d.join("real")).unwrap();
        std::os::unix::fs::symlink(d.join("real"), d.join("swapped")).unwrap();
        let pfd = open_dir_at(libc::AT_FDCWD, &cstr(&d).unwrap()).unwrap();
        use std::os::fd::AsRawFd;
        assert!(open_dir_at(pfd.as_raw_fd(), &CString::new("swapped").unwrap()).is_err());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn cross_device_move_keeps_files_and_links_touched_without_size_or_mtime_change() {
        let d = tempdir("exdevident");
        fs::create_dir_all(d.join("src")).unwrap();
        fs::write(d.join("src/f"), "same").unwrap();
        std::os::unix::fs::symlink("t1", d.join("src/l")).unwrap();
        fs::create_dir(d.join("usb")).unwrap();
        let dd = d.clone();
        AFTER_COPY.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || {
                // chmod: size and mtime stay, ctime changes; the link is replaced by another one with the same target
                fs::set_permissions(dd.join("src/f"), fs::Permissions::from_mode(0o600)).unwrap();
                fs::remove_file(dd.join("src/l")).unwrap();
                std::os::unix::fs::symlink("t1", dd.join("src/l")).unwrap();
            }))
        });
        let (mut c, _) = ctx(&d, vec![]);
        c.simulate_exdev = true;
        let r = move_items(&[d.join("src")], &d.join("usb"), &mut c);
        AFTER_COPY.with(|h| *h.borrow_mut() = None);
        assert_eq!(r.errors.len(), 1, "{:?}", r.errors);
        assert!(d.join("src/f").exists());
        assert!(fs::symlink_metadata(d.join("src/l")).is_ok());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn trashinfo_is_only_removed_in_a_real_trash() {
        let d = tempdir("fakefiles");
        fs::create_dir_all(d.join("proj/files")).unwrap();
        fs::create_dir_all(d.join("proj/info")).unwrap();
        fs::write(d.join("proj/files/a"), "a").unwrap();
        fs::write(d.join("proj/info/a.trashinfo"), "keep me").unwrap();
        let (mut c, _) = ctx(&d, vec![]);
        delete_items(&[d.join("proj/files/a")], &mut c);
        assert!(d.join("proj/info/a.trashinfo").exists());
        // in the real (home) Trash the info goes too
        let t = c.trash.trash(&d.join("proj/info/a.trashinfo")).unwrap();
        delete_items(std::slice::from_ref(&t.file), &mut c);
        assert!(!t.info.exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn failed_replace_says_where_the_old_item_is() {
        let d = tempdir("replacefail");
        fs::create_dir(d.join("dst")).unwrap();
        fs::write(d.join("a"), "new").unwrap();
        fs::write(d.join("dst/a"), "old").unwrap();
        fs::set_permissions(d.join("a"), fs::Permissions::from_mode(0o000)).unwrap();
        let (mut c, _) = ctx(&d, vec![ans(Choice::Replace, false)]);
        let r = copy_items(&[d.join("a")], &d.join("dst"), &mut c);
        fs::set_permissions(d.join("a"), fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(r.errors.len(), 1);
        assert!(r.errors[0].1.contains("in the Trash"), "{:?}", r.errors);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn rename_onto_a_hard_link_of_itself_is_a_clash() {
        let d = tempdir("hardlink");
        fs::write(d.join("a"), "a").unwrap();
        fs::hard_link(d.join("a"), d.join("b")).unwrap();
        assert_eq!(rename(&d.join("a"), "b").unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert!(d.join("a").exists() && d.join("b").exists() && !d.join("b 2").exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn cancel_mid_copy_removes_partial() {
        let d = tempdir("cancelcopy");
        fs::create_dir_all(d.join("src")).unwrap();
        fs::create_dir_all(d.join("dst")).unwrap();
        for i in 0..20 {
            fs::write(d.join(format!("src/f{i}")), vec![0u8; 1000]).unwrap();
        }
        let (mut c, _) = ctx(&d, vec![]);
        c.cancel.store(true, Ordering::Relaxed);
        let r = copy_items(&[d.join("src")], &d.join("dst"), &mut c);
        assert!(r.cancelled);
        assert!(!d.join("dst/src").exists());
        fs::remove_dir_all(d).unwrap();
    }
}
