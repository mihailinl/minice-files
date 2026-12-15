//! How Files opens things, like Dolphin: a native program runs at once, an executable script or a program without
//! its exec bit asks first, a `.desktop` launcher runs when it is trusted (executable, or in an applications
//! folder) and asks otherwise; everything else goes to the desktop's default app (`xdg-open`). Also "Open with"
//! through the desktop's own chooser (the OpenURI portal), and a terminal in a folder.
//!
//! The decision is [`classify`] (pure: first bytes and mode, not the name, except for `.desktop`); [`activate`]
//! reads the file and acts or returns the [`Question`] to show. Programs start detached ([`spawn_detached`]): their
//! own session, their own systemd scope, stdio closed, reaped by a thread, so closing Files never takes them down.
use crate::lang::{tr, trf, trk};
use std::ffi::{CString, OsStr};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub fn find_on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())
}

// ---- what a double-click does ----------------------------------------------------------------------------

/// What a double-click on a file does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// a native program (an ELF executable, an AppImage) with an exec bit: run it
    Program,
    /// a native program without an exec bit: ask to make it executable
    UnmarkedProgram,
    /// a text file starting with `#!`, with an exec bit: ask Run / Open
    Script,
    /// a `.desktop` launcher; trusted when it is executable or lives in an applications folder (KDE's rule)
    Launcher { trusted: bool },
    /// anything else, a script without its exec bit too: the default app
    Document,
}

/// How many first bytes [`classify`] wants: an ELF's program headers sit right after its 64-byte header.
pub const HEADER_LEN: usize = 4096;

/// The decision, from the file's real path, its first bytes ([`HEADER_LEN`]) and its mode (`st_mode`, symlinks
/// followed). `app_dirs` are the applications folders ([`app_dirs`]). Any exec bit counts, like `ls` colours it;
/// when it is not ours the start fails and says so.
pub fn classify(path: &Path, header: &[u8], mode: u32, app_dirs: &[PathBuf]) -> Kind {
    if mode & libc::S_IFMT != libc::S_IFREG {
        return Kind::Document;
    }
    let exec = mode & 0o111 != 0;
    if let Some(elf) = elf_kind(header) {
        return match (elf, exec) {
            // a shared object with an exec bit can be a static PIE: run it like Dolphin would
            (Elf::Program | Elf::Shared, true) => Kind::Program,
            (Elf::Program, false) => Kind::UnmarkedProgram,
            // a library, an object file, a core dump: nothing to run
            _ => Kind::Document,
        };
    }
    if header.starts_with(b"#!") {
        return if exec { Kind::Script } else { Kind::Document };
    }
    if path.extension().is_some_and(|e| e == "desktop") {
        return Kind::Launcher { trusted: exec || app_dirs.iter().any(|d| path.starts_with(d)) };
    }
    Kind::Document
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Elf {
    /// ET_EXEC, or ET_DYN with an interpreter (a PIE program)
    Program,
    /// ET_DYN without an interpreter: a library, or a static PIE
    Shared,
    /// ET_REL, ET_CORE, a truncated header
    Other,
}

fn elf_kind(h: &[u8]) -> Option<Elf> {
    if !h.starts_with(b"\x7fELF") {
        return None;
    }
    let (wide, be) = (h.get(4) == Some(&2), h.get(5) == Some(&2));
    let bytes = |o: usize, n: usize| h.get(o..o.checked_add(n)?);
    let u16_at = |o| bytes(o, 2).map(|b| if be { u16::from_be_bytes([b[0], b[1]]) } else { u16::from_le_bytes([b[0], b[1]]) });
    let u32_at = |o| bytes(o, 4).map(|b| { let a = [b[0], b[1], b[2], b[3]]; if be { u32::from_be_bytes(a) } else { u32::from_le_bytes(a) } });
    let u64_at = |o| bytes(o, 8).map(|b| { let a: [u8; 8] = b.try_into().expect("8 bytes"); if be { u64::from_be_bytes(a) } else { u64::from_le_bytes(a) } });
    const ET_EXEC: u16 = 2;
    const ET_DYN: u16 = 3;
    const PT_INTERP: u32 = 3;
    match u16_at(16) {
        Some(ET_EXEC) => Some(Elf::Program),
        Some(ET_DYN) => {
            let ph = if wide { (u64_at(32), u16_at(54), u16_at(56)) } else { (u32_at(28).map(u64::from), u16_at(42), u16_at(44)) };
            let (Some(off), Some(size), Some(num)) = ph else { return Some(Elf::Program) };
            for i in 0..u64::from(num) {
                let at = i.checked_mul(u64::from(size)).and_then(|x| x.checked_add(off)).and_then(|x| usize::try_from(x).ok());
                match at.and_then(u32_at) {
                    Some(PT_INTERP) => return Some(Elf::Program),
                    Some(_) => {}
                    // the table runs past what was read: cannot tell, so it may run
                    None => return Some(Elf::Program),
                }
            }
            Some(Elf::Shared)
        }
        _ => Some(Elf::Other),
    }
}

/// The applications folders a launcher is trusted in: `$XDG_DATA_HOME/applications` and each of
/// `$XDG_DATA_DIRS/applications`, with the spec's defaults.
pub fn app_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let data_home = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| home.map(|h| h.join(".local/share")));
    let dirs = std::env::var_os("XDG_DATA_DIRS").filter(|v| !v.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    data_home.into_iter().chain(std::env::split_paths(&dirs).filter(|d| d.is_absolute())).map(|d| d.join("applications")).collect()
}

fn read_header(path: &Path) -> Vec<u8> {
    let mut buf = Vec::with_capacity(HEADER_LEN);
    if let Ok(f) = std::fs::File::open(path) {
        let _ = f.take(HEADER_LEN as u64).read_to_end(&mut buf);
    }
    buf
}

/// [`classify`] for a file on disk. A symlink is decided by its target; a launcher is trusted when either the link or
/// its target sits in an applications folder.
pub fn inspect(path: &Path) -> Kind {
    let Ok(meta) = std::fs::metadata(path) else { return Kind::Document };
    if !meta.is_file() {
        // a FIFO or a device would block the read below
        return Kind::Document;
    }
    let header = read_header(path);
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dirs = app_dirs();
    match classify(&real, &header, meta.mode(), &dirs) {
        Kind::Launcher { trusted: false } if path.extension().is_some_and(|e| e == "desktop") => classify(path, &header, meta.mode(), &dirs),
        k => k,
    }
}

// ---- the double-click and its question ---------------------------------------------------------------------

/// What [`activate`] did: done (a toast to show, empty for none), or a question to ask first.
#[derive(Debug, Clone)]
pub enum Outcome {
    Done(String),
    Ask(Question),
}

/// The question before starting something, Dolphin's: a script (Run / Open), a program without its exec bit (Make
/// executable and run), an untrusted launcher (Trust and launch / Open as text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub path: PathBuf,
    pub ask: Ask,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    Script,
    UnmarkedProgram,
    /// with the command it would run (its `Exec=` line)
    Launcher { exec: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    /// run the script, make the program executable and run it, trust and launch the launcher
    Run,
    /// open the script or the launcher as text, in the default text editor: `xdg-open` would hand an executable
    /// script to its "default app", which can be a terminal that offers to run it (kitty's open-actions do)
    Open,
    Cancel,
}

/// A double-click on a file (not a folder). Blocking (reads the file, waits for `xdg-open`): call on a worker.
pub fn activate(path: &Path) -> Outcome {
    let ask = |ask| Outcome::Ask(Question { path: path.to_path_buf(), ask });
    match inspect(path) {
        Kind::Program => Outcome::Done(run(path)),
        Kind::Script => ask(Ask::Script),
        Kind::UnmarkedProgram => ask(Ask::UnmarkedProgram),
        Kind::Launcher { trusted: true } => Outcome::Done(launch(path)),
        Kind::Launcher { trusted: false } => ask(Ask::Launcher { exec: desktop_exec(path) }),
        Kind::Document => Outcome::Done(open(path)),
    }
}

impl Question {
    pub fn name(&self) -> String {
        file_name(&self.path)
    }

    pub fn title(&self) -> String {
        let name = self.name();
        match &self.ask {
            Ask::Script => trf("Run \u{201C}{name}\u{201D}?", &[("name", &name)]),
            Ask::UnmarkedProgram => tr("This program isn\u{2019}t marked as executable").into(),
            Ask::Launcher { .. } => trf("Launch \u{201C}{name}\u{201D}?", &[("name", &name)]),
        }
    }

    pub fn body(&self) -> String {
        match &self.ask {
            Ask::Script => tr("It is an executable script. Run it as a program, or open it to read it.").into(),
            Ask::UnmarkedProgram => trf("\u{201C}{name}\u{201D} can run only once it is. Do that only if you trust where it came from.", &[("name", &self.name())]),
            Ask::Launcher { exec } if exec.is_empty() => tr("This launcher isn\u{2019}t marked as trusted. Launch it only if you trust where it came from.").into(),
            Ask::Launcher { exec } => trf("This launcher isn\u{2019}t marked as trusted. It runs:\n{exec}", &[("exec", exec)]),
        }
    }

    /// The buttons, left to right; the last one is the default (Enter), Esc is Cancel.
    pub fn buttons(&self) -> &'static [(&'static str, Reply)] {
        match self.ask {
            Ask::Script => &[(trk!("Cancel"), Reply::Cancel), (trk!("Open"), Reply::Open), (trk!("Run"), Reply::Run)],
            Ask::UnmarkedProgram => &[(trk!("Cancel"), Reply::Cancel), (trk!("Make executable and run"), Reply::Run)],
            Ask::Launcher { .. } => &[(trk!("Cancel"), Reply::Cancel), (trk!("Open as text"), Reply::Open), (trk!("Trust and launch"), Reply::Run)],
        }
    }

    /// Enter's answer.
    pub fn default_reply(&self) -> Reply {
        self.buttons().last().map(|b| b.1).unwrap_or(Reply::Cancel)
    }

    /// Acts on the answer. Blocking: call on a worker. Returns the toast (empty: none).
    pub fn answer(&self, reply: Reply) -> String {
        let p = &self.path;
        match (&self.ask, reply) {
            (_, Reply::Cancel) | (Ask::UnmarkedProgram, Reply::Open) => String::new(),
            (Ask::Script, Reply::Run) => run(p),
            (Ask::UnmarkedProgram, Reply::Run) => make_executable(p).map(|()| run(p)).unwrap_or_else(|e| e),
            (Ask::Launcher { .. }, Reply::Run) => make_executable(p).map(|()| launch(p)).unwrap_or_else(|e| e),
            (Ask::Script | Ask::Launcher { .. }, Reply::Open) => open_as_text(p),
        }
    }
}

/// `chmod u+x`, keeping the rest of the mode.
fn make_executable(path: &Path) -> Result<(), String> {
    let set = std::fs::metadata(path).and_then(|m| std::fs::set_permissions(path, std::fs::Permissions::from_mode(m.permissions().mode() | 0o100)));
    set.map_err(|e| trf("Could not make \u{201C}{name}\u{201D} executable: {error}", &[("name", &file_name(path)), ("error", &plain_error(&e))]))
}

/// A launcher's `Exec=` line (its `[Desktop Entry]` group), shortened for the question.
fn desktop_exec(path: &Path) -> String {
    let mut text = String::new();
    if let Ok(f) = std::fs::File::open(path) {
        let _ = f.take(64 * 1024).read_to_string(&mut text);
    }
    let exec = exec_line(&text).unwrap_or_default();
    if exec.chars().count() > 160 {
        format!("{}\u{2026}", exec.chars().take(160).collect::<String>())
    } else {
        exec
    }
}

fn exec_line(text: &str) -> Option<String> {
    let mut in_entry = false;
    for l in text.lines().map(str::trim) {
        if l.starts_with('[') {
            in_entry = l == "[Desktop Entry]";
        } else if in_entry {
            if let Some(v) = l.strip_prefix("Exec").map(str::trim_start).and_then(|r| r.strip_prefix('=')) {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

// ---- starting things ---------------------------------------------------------------------------------------------

/// Opens `path` with the desktop's default app and waits for the launcher. Returns the toast to show afterwards
/// (empty: none).
pub fn open(path: &Path) -> String {
    let ok = Command::new("xdg-open").arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
    if ok { String::new() } else { tr("No app is set to open this kind of file").into() }
}

/// Runs the program or script at `path` itself, detached, in its own folder (the target's, for a link: a game finds
/// its files next to it). Returns the toast (empty: none).
pub fn run(path: &Path) -> String {
    let name = file_name(path);
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let header = read_header(&real);
    if let Some(missing) = missing_env_command(&header, find_on_path) {
        return trf("Could not run \u{201C}{name}\u{201D}: {missing} is not installed", &[("name", &name), ("missing", &missing)]);
    }
    let dir = real.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("/"));
    match spawn_detached(&real, &[], dir, &name) {
        Ok(child) => {
            reap(child);
            String::new()
        }
        Err(e) => run_error(&name, &header, &e),
    }
}

/// Starts a trusted launcher with `gio launch` (GLib reads it: Exec, Path, Terminal), else with `xdg-open` (KDE runs a
/// trusted launcher itself). Waits for `gio`, which returns once the app started.
pub fn launch(path: &Path) -> String {
    let Some(gio) = find_on_path("gio") else { return open(path) };
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("/"));
    let name = file_name(path);
    match spawn_detached(&gio, &[OsStr::new("launch"), path.as_os_str()], dir, &name).and_then(|mut c| c.wait()) {
        Ok(s) if s.success() => String::new(),
        _ => trf("Could not launch \u{201C}{name}\u{201D}", &[("name", &name)]),
    }
}

/// A script's or a launcher's text in the default text editor (`xdg-open` could run either); without one, the
/// desktop's chooser.
fn open_as_text(path: &Path) -> String {
    let editor = Command::new("xdg-mime").args(["query", "default", "text/plain"]).stderr(Stdio::null()).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    let editor = editor.filter(|id| id.ends_with(".desktop") && !id.contains('/')).and_then(|id| app_dirs().into_iter().map(|d| d.join(&id)).find(|p| p.is_file()));
    if let (Some(gio), Some(editor)) = (find_on_path("gio"), editor) {
        let dir = path.parent().unwrap_or(Path::new("/"));
        if spawn_detached(&gio, &[OsStr::new("launch"), editor.as_os_str(), path.as_os_str()], dir, &file_name(path)).and_then(|mut c| c.wait()).is_ok_and(|s| s.success()) {
            return String::new();
        }
    }
    open_with(path)
}

/// `#!/usr/bin/env NAME`: NAME when it is not on PATH (env would fail after the start, out of sight).
fn missing_env_command(header: &[u8], find: impl Fn(&str) -> Option<PathBuf>) -> Option<String> {
    let line = header.strip_prefix(b"#!")?.split(|&b| b == b'\n').next()?;
    let line = String::from_utf8_lossy(line);
    let mut words = line.split_whitespace();
    if words.next()?.rsplit('/').next()? != "env" {
        return None;
    }
    let cmd = words.find(|w| !w.starts_with('-') && !w.contains('='))?;
    (!cmd.contains('/') && find(cmd).is_none()).then(|| cmd.to_string())
}

fn interpreter(header: &[u8]) -> Option<String> {
    let line = header.strip_prefix(b"#!")?.split(|&b| b == b'\n').next()?;
    String::from_utf8_lossy(line).split_whitespace().next().map(str::to_string)
}

/// The toast for a start that failed.
fn run_error(name: &str, header: &[u8], e: &std::io::Error) -> String {
    let why = match (e.raw_os_error(), interpreter(header)) {
        (Some(libc::ENOENT), Some(interp)) => trf("{interp} is not installed", &[("interp", &interp)]),
        (Some(libc::ENOENT), None) => tr("a part it needs to start is missing").into(),
        (Some(libc::ENOEXEC), _) => tr("it is not a program for this computer").into(),
        (Some(libc::EACCES), _) => tr("permission denied").into(),
        _ => plain_error(e),
    };
    trf("Could not run \u{201C}{name}\u{201D}: {why}", &[("name", name), ("why", &why)])
}

/// An io error: the system's text in English (without " (os error N)"), words in Russian (`lang::io_error`).
fn plain_error(e: &std::io::Error) -> String {
    if crate::lang::is_ru() {
        crate::lang::io_error(e)
    } else {
        crate::lang::system_text(e)
    }
}

/// argv for `execv`: raw pointers into CStrings moved along with them (their heap buffers stay put), so the child
/// does not allocate between fork and exec.
struct Argv {
    _keep: Vec<CString>,
    ptrs: Vec<*const libc::c_char>,
}
// SAFETY: the pointers only point into `_keep`, which travels with them and is never changed.
unsafe impl Send for Argv {}
unsafe impl Sync for Argv {}

impl Argv {
    /// (a method, so a closure captures the whole `Argv`, not just its pointer field)
    fn as_ptr(&self) -> *const *const libc::c_char {
        self.ptrs.as_ptr()
    }
}

/// Starts `program args` in `dir`, detached from Files: its own session (setsid), stdio closed, its own systemd scope
/// (when Files is D-Bus activated it lives in a service unit, whose stop would kill everything in it). The exec is
/// `execv` itself, so a failure comes back as the spawn's error (ENOENT, ENOEXEC, EACCES) instead of glibc's quiet
/// retry through /bin/sh. The caller waits for or [`reap`]s the child.
pub fn spawn_detached(program: &Path, args: &[&OsStr], dir: &Path, name: &str) -> std::io::Result<Child> {
    let to_c = |s: &OsStr| CString::new(s.as_bytes()).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput));
    let prog = to_c(program.as_os_str())?;
    let keep = std::iter::once(program.as_os_str()).chain(args.iter().copied()).map(to_c).collect::<std::io::Result<Vec<_>>>()?;
    let ptrs = keep.iter().map(|c| c.as_ptr()).chain(std::iter::once(std::ptr::null())).collect();
    let argv = Argv { _keep: keep, ptrs };
    let mut cmd = Command::new(program);
    cmd.args(args).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: setsid and execv are async-signal-safe; nothing here allocates. Runs after std's chdir and dup2s.
    unsafe {
        cmd.pre_exec(move || {
            libc::setsid();
            libc::execv(prog.as_ptr(), argv.as_ptr());
            Err(std::io::Error::last_os_error())
        });
    }
    let child = spawn_retrying(&mut cmd)?;
    if !cfg!(test) {
        let _ = own_scope(child.id(), name);
    }
    Ok(child)
}

/// `spawn`, again for a moment while the file is "busy" (ETXTBSY): another thread's fork (a copy job, a thumbnailer)
/// can hold a just-written file open for writing until its own exec.
fn spawn_retrying(cmd: &mut Command) -> std::io::Result<Child> {
    let mut tries = 0;
    loop {
        match cmd.spawn() {
            Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) && tries < 10 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10 * tries));
            }
            r => return r,
        }
    }
}

/// Waits for a started program on its own thread, so it never lingers as a zombie while Files runs.
pub fn reap(mut child: Child) {
    let _ = std::thread::Builder::new().name("reap".into()).spawn(move || {
        let _ = child.wait();
    });
}

/// systemd's name for the program's scope: `app-<launcher>-<app>-<pid>.scope` (systemd.unit naming for apps).
fn scope_name(name: &str, pid: u32) -> String {
    let app: String = name.chars().take(48).map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    let app = if app.is_empty() { "program".into() } else { app };
    format!("app-org.minice.Files-{app}-{pid}.scope")
}

/// Moves `pid` into a transient scope of the user's systemd (what KIO does), so it outlives Files' own unit. Best
/// effort: without systemd the program just stays where it is.
fn own_scope(pid: u32, name: &str) -> zbus::Result<()> {
    use zbus::zvariant::Value;
    let bus = zbus::blocking::Connection::session()?;
    let props: Vec<(&str, Value)> = vec![("PIDs", Value::from(vec![pid])), ("CollectMode", Value::from("inactive-or-failed")), ("Description", Value::from(format!("{name} (started from Files)")))];
    let aux: Vec<(&str, Vec<(&str, Value)>)> = Vec::new();
    bus.call_method(Some("org.freedesktop.systemd1"), "/org/freedesktop/systemd1", Some("org.freedesktop.systemd1.Manager"), "StartTransientUnit", &(scope_name(name, pid), "fail", props, aux))?;
    Ok(())
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// "Open with": the desktop's own app chooser through the XDG OpenURI portal (`OpenFile` with `ask`), so KDE and
/// GNOME each show their dialog. Blocking (a D-Bus round trip): call on a worker. Returns a message for a toast, or
/// an empty string.
pub fn open_with(path: &Path) -> String {
    use std::collections::HashMap;
    use std::os::fd::AsFd;
    use zbus::zvariant::{Fd, Value};
    let Ok(file) = std::fs::File::open(path) else { return trf("Could not open {name}", &[("name", &file_name(path))]) };
    let Ok(bus) = zbus::blocking::Connection::session() else { return tr("No desktop portal to choose an app").into() };
    let Ok(proxy) = zbus::blocking::Proxy::new(&bus, "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.OpenURI") else {
        return tr("No desktop portal to choose an app").into();
    };
    let mut opts: HashMap<&str, Value> = HashMap::new();
    opts.insert("ask", Value::from(true));
    match proxy.call::<_, _, zbus::zvariant::OwnedObjectPath>("OpenFile", &("", Fd::from(file.as_fd()), opts)) {
        Ok(_) => String::new(),
        Err(_) => tr("No desktop portal to choose an app").into(),
    }
}

/// Terminals tried in order for "Terminal" / "Open terminal here": `$TERMINAL`, then the desktops' own and common ones.
pub const TERMINALS: &[&str] = &["konsole", "gnome-terminal", "kgx", "ptyxis", "kitty", "alacritty", "foot", "wezterm", "xfce4-terminal", "xterm"];

/// The terminal command to start in `dir`: (program, args). Every terminal here starts in its working directory.
pub fn terminal_command(env_terminal: Option<&str>, find: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    env_terminal.filter(|t| !t.is_empty()).and_then(|t| if t.contains('/') { Some(PathBuf::from(t)) } else { find(t) }).or_else(|| TERMINALS.iter().find_map(|t| find(t)))
}

pub fn open_terminal(dir: &Path) -> String {
    let env = std::env::var("TERMINAL").ok();
    match terminal_command(env.as_deref(), find_on_path) {
        Some(exe) => match Command::new(exe).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            Ok(_) => String::new(),
            Err(_) => tr("Could not start a terminal").into(),
        },
        None => tr("No terminal app found").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::testutil::tempdir;

    const REG: u32 = libc::S_IFREG;

    /// A minimal 64-bit little-endian ELF header with `e_type` and program headers of the given types.
    fn elf64(e_type: u16, phdrs: &[u32]) -> Vec<u8> {
        let mut h = vec![0u8; 64 + 56 * phdrs.len()];
        h[..4].copy_from_slice(b"\x7fELF");
        h[4] = 2;
        h[5] = 1;
        h[16..18].copy_from_slice(&e_type.to_le_bytes());
        h[32..40].copy_from_slice(&64u64.to_le_bytes());
        h[54..56].copy_from_slice(&56u16.to_le_bytes());
        h[56..58].copy_from_slice(&(phdrs.len() as u16).to_le_bytes());
        for (i, t) in phdrs.iter().enumerate() {
            h[64 + 56 * i..68 + 56 * i].copy_from_slice(&t.to_le_bytes());
        }
        h
    }

    /// A 32-bit big-endian one (e.g. old MIPS): the other field layout and byte order.
    fn elf32be(e_type: u16, phdrs: &[u32]) -> Vec<u8> {
        let mut h = vec![0u8; 52 + 32 * phdrs.len()];
        h[..4].copy_from_slice(b"\x7fELF");
        h[4] = 1;
        h[5] = 2;
        h[16..18].copy_from_slice(&e_type.to_be_bytes());
        h[28..32].copy_from_slice(&52u32.to_be_bytes());
        h[42..44].copy_from_slice(&32u16.to_be_bytes());
        h[44..46].copy_from_slice(&(phdrs.len() as u16).to_be_bytes());
        for (i, t) in phdrs.iter().enumerate() {
            h[52 + 32 * i..56 + 32 * i].copy_from_slice(&t.to_be_bytes());
        }
        h
    }

    fn c(name: &str, header: &[u8], mode: u32) -> Kind {
        classify(Path::new("/home/u/Games").join(name).as_path(), header, mode, &[PathBuf::from("/usr/share/applications"), PathBuf::from("/home/u/.local/share/applications")])
    }

    #[test]
    fn native_programs_by_content() {
        let pie = elf64(3, &[6, 3, 1]); // PHDR, INTERP, LOAD: what gcc and rustc make
        assert_eq!(c("Astra.x86_64", &pie, REG | 0o700), Kind::Program);
        assert_eq!(c("Astra.x86_64", &pie, REG | 0o600), Kind::UnmarkedProgram, "no exec bit: ask");
        assert_eq!(c("Astra.x86_64", &pie, REG | 0o701), Kind::Program, "any exec bit counts");
        assert_eq!(c("game.png", &elf64(2, &[]), REG | 0o755), Kind::Program, "the content decides, not the name");
        assert_eq!(c("game", &elf64(2, &[]), REG | 0o644), Kind::UnmarkedProgram);
        assert_eq!(c("mips", &elf32be(3, &[3]), REG | 0o755), Kind::Program);
        assert_eq!(c("mips", &elf32be(3, &[1]), REG | 0o644), Kind::Document, "a 32-bit big-endian library");
    }

    #[test]
    fn libraries_objects_and_cores_are_not_programs() {
        let lib = elf64(3, &[1, 2]); // LOAD, DYNAMIC: no interpreter
        assert_eq!(c("libfoo.so", &lib, REG | 0o644), Kind::Document);
        assert_eq!(c("static-pie", &lib, REG | 0o755), Kind::Program, "a static PIE with its exec bit still runs");
        assert_eq!(c("main.o", &elf64(1, &[]), REG | 0o755), Kind::Document);
        assert_eq!(c("core", &elf64(4, &[]), REG | 0o600), Kind::Document);
        assert_eq!(c("short", b"\x7fELF\x02\x01", REG | 0o755), Kind::Document, "a truncated header");
        // program headers past the bytes read: cannot tell, so it may run
        let mut far = elf64(3, &[]);
        far[32..40].copy_from_slice(&100_000u64.to_le_bytes());
        far[56..58].copy_from_slice(&2u16.to_le_bytes());
        assert_eq!(c("far", &far, REG | 0o644), Kind::UnmarkedProgram);
    }

    #[test]
    fn scripts_need_their_exec_bit() {
        assert_eq!(c("Astra-Desktop", b"#!/usr/bin/env python3\nprint(1)\n", REG | 0o700), Kind::Script);
        assert_eq!(c("run.sh", b"#!/bin/sh\n", REG | 0o644), Kind::Document, "a script without exec opens as text");
        assert_eq!(c("notes.txt", b"just text\n", REG | 0o755), Kind::Document, "exec text without #! is not run");
        assert_eq!(c("notes.txt", b"just text\n", REG | 0o644), Kind::Document);
        assert_eq!(c("empty", b"", REG | 0o755), Kind::Document);
    }

    #[test]
    fn launchers_trusted_by_exec_bit_or_folder() {
        let d = b"[Desktop Entry]\nType=Application\nExec=game\n";
        assert_eq!(c("game.desktop", d, REG | 0o644), Kind::Launcher { trusted: false });
        assert_eq!(c("game.desktop", d, REG | 0o744), Kind::Launcher { trusted: true });
        let dirs = [PathBuf::from("/usr/share/applications")];
        assert_eq!(classify(Path::new("/usr/share/applications/kde/x.desktop"), d, REG | 0o644, &dirs), Kind::Launcher { trusted: true });
        assert_eq!(classify(Path::new("/usr/share/applications-evil/x.desktop"), d, REG | 0o644, &dirs), Kind::Launcher { trusted: false }, "a folder, not a prefix");
        assert_eq!(c("game.desktop.txt", d, REG | 0o755), Kind::Document);
    }

    #[test]
    fn only_regular_files() {
        assert_eq!(c("fifo", b"", libc::S_IFIFO | 0o777), Kind::Document);
        assert_eq!(c("dir", b"", libc::S_IFDIR | 0o755), Kind::Document);
    }

    #[test]
    fn inspect_follows_links_and_trusts_app_folders() {
        let d = tempdir("opener-inspect");
        let prog = d.join("prog");
        std::fs::write(&prog, elf64(2, &[])).unwrap();
        std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::os::unix::fs::symlink(&prog, d.join("link")).unwrap();
        assert_eq!(inspect(&d.join("link")), Kind::Program, "a link to an executable runs");
        std::os::unix::fs::symlink(d.join("gone"), d.join("dangling")).unwrap();
        assert_eq!(inspect(&d.join("dangling")), Kind::Document);
        let script = d.join("s");
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(inspect(&script), Kind::Script);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn questions() {
        let q = |ask| Question { path: PathBuf::from("/g/Astra-Desktop"), ask };
        let s = q(Ask::Script);
        assert_eq!(s.title(), "Run \u{201C}Astra-Desktop\u{201D}?");
        assert_eq!(s.buttons().iter().map(|b| b.0).collect::<Vec<_>>(), ["Cancel", "Open", "Run"]);
        assert_eq!(s.default_reply(), Reply::Run);
        let u = q(Ask::UnmarkedProgram);
        assert_eq!(u.title(), "This program isn\u{2019}t marked as executable");
        assert!(u.body().contains("Astra-Desktop"), "names the file");
        assert_eq!(u.buttons().iter().map(|b| b.1).collect::<Vec<_>>(), [Reply::Cancel, Reply::Run]);
        let l = q(Ask::Launcher { exec: "sh -c 'rm -rf ~'".into() });
        assert!(l.body().ends_with("sh -c 'rm -rf ~'"), "shows what it would run");
        assert_eq!(l.buttons().iter().map(|b| b.0).collect::<Vec<_>>(), ["Cancel", "Open as text", "Trust and launch"]);
        assert_eq!(s.answer(Reply::Cancel), "");
    }

    #[test]
    fn exec_lines() {
        assert_eq!(exec_line("[Desktop Entry]\nName=G\nExec = game --x %u\n[Desktop Action a]\nExec=other\n").as_deref(), Some("game --x %u"));
        assert_eq!(exec_line("[Desktop Action a]\nExec=other\n[Desktop Entry]\nName=G\n"), None);
        assert_eq!(exec_line("[Desktop Entry]\nExecutable=no\nExec=yes\n").as_deref(), Some("yes"));
    }

    #[test]
    fn env_commands_and_errors() {
        let none = |_: &str| None::<PathBuf>;
        let some = |n: &str| Some(PathBuf::from("/usr/bin").join(n));
        assert_eq!(missing_env_command(b"#!/usr/bin/env python3\n", none).as_deref(), Some("python3"));
        assert_eq!(missing_env_command(b"#!/usr/bin/env -S python3 -u\n", none).as_deref(), Some("python3"));
        assert_eq!(missing_env_command(b"#!/usr/bin/env python3\n", some), None);
        assert_eq!(missing_env_command(b"#!/bin/sh\n", none), None);
        let enoent = std::io::Error::from_raw_os_error(libc::ENOENT);
        assert_eq!(run_error("a", b"#!/opt/nope -x\n", &enoent), "Could not run \u{201C}a\u{201D}: /opt/nope is not installed");
        assert_eq!(run_error("a", b"\x7fELF", &std::io::Error::from_raw_os_error(libc::ENOEXEC)), "Could not run \u{201C}a\u{201D}: it is not a program for this computer");
        assert_eq!(run_error("a", b"", &std::io::Error::from_raw_os_error(libc::EIO)), "Could not run \u{201C}a\u{201D}: Input/output error");
    }

    #[test]
    fn scope_names() {
        assert_eq!(scope_name("Astra.x86_64", 42), "app-org.minice.Files-Astra_x86_64-42.scope");
        assert_eq!(scope_name("игра", 7), "app-org.minice.Files-____-7.scope");
        assert_eq!(scope_name("", 7), "app-org.minice.Files-program-7.scope");
    }

    /// Waits up to 5 s for `p` to exist.
    fn wait_for(p: &Path) -> bool {
        (0..250).any(|_| p.exists() || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            false
        })
    }

    /// The real thing: a double-click on an executable script asks, Run starts it detached in its own folder.
    #[test]
    fn runs_a_script_in_its_folder() {
        let d = tempdir("opener-run");
        let dir = d.join("game dir");
        std::fs::create_dir(&dir).unwrap();
        let script = dir.join("launch");
        // its cwd, then its pid and session id (/proc/self/stat fields 1 and 6), written where it stands
        std::fs::write(&script, "#!/bin/sh\npwd > ran.tmp\ncut -d' ' -f1,6 /proc/$$/stat >> ran.tmp\nmv ran.tmp ran\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let Outcome::Ask(q) = activate(&script) else { panic!("a script asks first") };
        assert_eq!(q.ask, Ask::Script);
        assert_eq!(q.answer(Reply::Run), "");
        assert!(wait_for(&dir.join("ran")), "the script ran");
        let out = std::fs::read_to_string(dir.join("ran")).unwrap();
        let mut lines = out.lines();
        assert_eq!(lines.next().map(PathBuf::from), Some(std::fs::canonicalize(&dir).unwrap()), "its cwd is its folder");
        let ids: Vec<&str> = lines.next().unwrap_or_default().split_whitespace().collect();
        assert_eq!(ids.first(), ids.get(1), "it leads its own session: {out}");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn start_errors_come_back() {
        let d = tempdir("opener-errors");
        let script = d.join("needs");
        std::fs::write(&script, "#!/nonexistent/interp\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(run(&script), "Could not run \u{201C}needs\u{201D}: /nonexistent/interp is not installed");
        let alien = d.join("alien");
        let mut h = elf64(2, &[]);
        h[18..20].copy_from_slice(&0xffffu16.to_le_bytes()); // e_machine nobody runs
        std::fs::write(&alien, h).unwrap();
        std::fs::set_permissions(&alien, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(run(&alien), "Could not run \u{201C}alien\u{201D}: it is not a program for this computer", "ENOEXEC, not a quiet /bin/sh retry");
        std::fs::remove_dir_all(d).unwrap();
    }

    /// On the real user systemd (run by hand: `cargo test scope_on_the_user_bus -- --ignored`): a started program
    /// lands in its own transient scope. Harmless: a 3 s `sleep`, its scope collected when it ends.
    #[test]
    #[ignore = "talks to the user's systemd on the session bus"]
    fn scope_on_the_user_bus() {
        let child = Command::new("sleep").arg("3").spawn().unwrap();
        let pid = child.id();
        own_scope(pid, "scope test").unwrap();
        // the move is systemd's job, done just after the call returns
        let want = format!("/{}", scope_name("scope test", pid));
        let read = || std::fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap_or_default();
        let moved = (0..100).any(|_| read().trim_end().ends_with(&want) || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            false
        });
        let cgroup = read();
        reap(child);
        assert!(moved, "{cgroup}");
    }

    #[test]
    fn make_executable_keeps_the_mode() {
        let d = tempdir("opener-chmod");
        let p = d.join("prog");
        std::fs::write(&p, b"x").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o640)).unwrap();
        make_executable(&p).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o740);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn terminal_choice() {
        let only = |names: &'static [&'static str]| move |n: &str| names.contains(&n).then(|| PathBuf::from("/usr/bin").join(n));
        assert_eq!(terminal_command(Some("foot"), only(&["foot", "konsole"])), Some(PathBuf::from("/usr/bin/foot")));
        assert_eq!(terminal_command(None, only(&["kitty", "konsole"])), Some(PathBuf::from("/usr/bin/konsole")), "the desktop's own first");
        assert_eq!(terminal_command(Some("/opt/t/term"), only(&[])), Some(PathBuf::from("/opt/t/term")));
        assert_eq!(terminal_command(Some(""), only(&["xterm"])), Some(PathBuf::from("/usr/bin/xterm")));
        assert_eq!(terminal_command(None, only(&[])), None);
    }
}
