//! The seam between the portal service and the dialog: `Chooser` turns a `ChooserRequest` into a `ChooserResult`.
//!
//! The service only ever talks to this trait. `ProcessChooser` (the real one) runs each dialog as its own process,
//! `minice-files --chooser-ui`: the request goes in as one JSON line on stdin, the answer comes back as one line
//! `MINICE-CHOOSER-RESULT <json>` on stdout. So a dialog that crashes or hangs cannot take the service (or another
//! app's dialog) with it, two apps can have dialogs open at once, and the UI is free to be any iced application.
//! The dialog itself is `portal::run_dialog` (Files' window in chooser mode, `portal/dialog/`).
use super::request::ChooserRequest;
use super::response::ChooserResult;
use iced::futures::channel::oneshot;
use iced::futures::future::{select, Either};
use std::future::Future;
use std::io::{BufRead, BufReader, Write};
use std::pin::Pin;
use std::process::{Command, Stdio};

/// The line prefix the dialog process answers with.
pub const RESULT_PREFIX: &str = "MINICE-CHOOSER-RESULT ";

/// Fires when the app closes the request (`org.freedesktop.impl.portal.Request.Close`): the dialog must go away. A
/// dropped sender is not a close.
pub type Cancel = oneshot::Receiver<()>;

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

pub trait Chooser: Send + Sync + 'static {
    /// Show the dialog for `req` and wait for the user, or for `cancel` (then answer `Cancelled`).
    fn choose(&self, req: ChooserRequest, cancel: Cancel) -> BoxFuture<ChooserResult>;
}

/// The answer line of a dialog process, if `line` is one.
pub fn parse_result_line(line: &str) -> Option<ChooserResult> {
    serde_json::from_str(line.trim_end().strip_prefix(RESULT_PREFIX)?).ok()
}

/// The answer line for a result (what a dialog process prints).
pub fn result_line(r: &ChooserResult) -> String {
    format!("{RESULT_PREFIX}{}", serde_json::to_string(r).expect("results serialize"))
}

/// The binary's path for new dialogs. After an update replaced the file, Linux reports the running one as
/// "PATH (deleted)": the dialogs then start the new binary at PATH (the service keeps running the old one).
fn live_path(exe: &std::path::Path) -> std::path::PathBuf {
    let s = exe.as_os_str().as_encoded_bytes();
    match s.strip_suffix(b" (deleted)") {
        // SAFETY: a prefix of a valid OsStr's encoded bytes, cut at an ASCII boundary
        Some(p) => unsafe { std::ffi::OsStr::from_encoded_bytes_unchecked(p) }.into(),
        None => exe.to_path_buf(),
    }
}

/// Runs `program args...` per dialog (by default this binary with `--chooser-ui`).
pub struct ProcessChooser {
    pub program: std::path::PathBuf,
    pub args: Vec<String>,
}

impl ProcessChooser {
    pub fn this_binary() -> ProcessChooser {
        let program = std::env::current_exe().map(|p| live_path(&p)).unwrap_or_else(|_| "minice-files".into());
        ProcessChooser { program, args: vec!["--chooser-ui".into()] }
    }
}

impl Chooser for ProcessChooser {
    fn choose(&self, req: ChooserRequest, cancel: Cancel) -> BoxFuture<ChooserResult> {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        // a dialog whose service died has no one to answer to: it goes with the service. (Linux sends this when the
        // spawning THREAD ends: here that is zbus's executor thread, which lives as long as the connection.)
        // SAFETY: prctl is async-signal-safe and touches only the child.
        unsafe {
            use std::os::unix::process::CommandExt;
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        Box::pin(async move {
            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(e) => return ChooserResult::Failed(format!("cannot start the dialog: {e}")),
            };
            let json = serde_json::to_string(&req).expect("requests serialize");
            if let Some(mut stdin) = child.stdin.take() {
                // a dialog that died at once shows up below as "no answer"
                let _ = writeln!(stdin, "{json}");
            }
            let stdout = child.stdout.take().expect("piped");
            // The reader thread only reads; the child is reaped here, after it, so `kill` below can never hit a
            // reused pid.
            let (tx, rx) = oneshot::channel();
            std::thread::spawn(move || {
                let mut answer = None;
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    if let Some(r) = parse_result_line(&line) {
                        answer = Some(r);
                    }
                }
                let _ = tx.send(answer);
            });
            // only a sent Close cancels; a dropped sender (the service forgot the request) does not
            let closed = Box::pin(async move {
                if cancel.await.is_err() {
                    std::future::pending::<()>().await
                }
            });
            match select(rx, closed).await {
                Either::Left((answer, _)) => {
                    let status = child.wait();
                    match answer.ok().flatten() {
                        Some(r) => r,
                        None => ChooserResult::Failed(format!("the dialog gave no answer ({status:?})")),
                    }
                }
                Either::Right(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    ChooserResult::Cancelled
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::request::{parse, Method, Options};
    use super::super::response::Chosen;
    use super::*;
    use std::path::{Path, PathBuf};

    fn req() -> ChooserRequest {
        parse(Method::OpenFile, "a", "", "t", &Options::new(), None, Path::new("/home/u"), |_| true)
    }

    fn sh(script: &str) -> ProcessChooser {
        ProcessChooser { program: "/bin/sh".into(), args: vec!["-c".into(), script.into()] }
    }

    #[test]
    fn an_updated_binary_starts_the_new_dialogs() {
        assert_eq!(live_path(Path::new("/home/u/.local/bin/minice-files (deleted)")), PathBuf::from("/home/u/.local/bin/minice-files"));
        assert_eq!(live_path(Path::new("/usr/bin/minice-files")), PathBuf::from("/usr/bin/minice-files"));
    }

    #[test]
    fn result_lines_round_trip() {
        let r = ChooserResult::Chosen(Chosen { paths: vec![PathBuf::from("/a b")], choices: vec![("x".into(), "y".into())], filter: Some(1) });
        assert_eq!(parse_result_line(&result_line(&r)), Some(r));
        assert_eq!(parse_result_line("noise"), None);
        assert_eq!(parse_result_line(&format!("{RESULT_PREFIX}{{bad")), None);
    }

    #[test]
    fn a_dialog_process_answers_on_stdout() {
        let line = result_line(&ChooserResult::Chosen(Chosen { paths: vec![PathBuf::from("/picked")], ..Default::default() }));
        // the dialog reads the request, prints noise and its answer
        let c = sh(&format!("read -r req; case $req in *'\"app_id\":\"a\"'*) ;; *) exit 3;; esac; echo hello; echo '{line}'"));
        let (_tx, cancel) = oneshot::channel();
        let r = iced::futures::executor::block_on(c.choose(req(), cancel));
        assert_eq!(r, ChooserResult::Chosen(Chosen { paths: vec![PathBuf::from("/picked")], ..Default::default() }));
    }

    #[test]
    fn no_answer_is_a_failure_and_a_missing_program_too() {
        let (_tx, cancel) = oneshot::channel();
        assert!(matches!(iced::futures::executor::block_on(sh("exit 1").choose(req(), cancel)), ChooserResult::Failed(_)));
        let missing = ProcessChooser { program: "/nonexistent/minice".into(), args: vec![] };
        let (_tx, cancel) = oneshot::channel();
        assert!(matches!(iced::futures::executor::block_on(missing.choose(req(), cancel)), ChooserResult::Failed(_)));
    }

    #[test]
    fn closing_the_request_kills_the_dialog() {
        let (tx, cancel) = oneshot::channel();
        let t0 = std::time::Instant::now();
        let fut = sh("exec sleep 30").choose(req(), cancel);
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            let _ = tx.send(());
        });
        assert_eq!(iced::futures::executor::block_on(fut), ChooserResult::Cancelled);
        assert!(t0.elapsed() < std::time::Duration::from_secs(5));
    }
}
