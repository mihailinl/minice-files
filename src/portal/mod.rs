//! Minice's file chooser as an xdg-desktop-portal backend: apps that open or save through the portal (browsers,
//! Electron and Flatpak apps, Telegram) get Minice's dialog instead of the desktop's.
//!
//! - `minice-files --portal`: the D-Bus service `org.freedesktop.impl.portal.desktop.minice` (`service.rs`), started
//!   by D-Bus activation; `install.sh --file-dialogs` writes the activation file, `minice.portal` and the portals.conf
//!   line that routes `org.freedesktop.impl.portal.FileChooser` here.
//! - `request.rs` / `response.rs`: the portal's options -> `ChooserRequest`, `ChooserResult` -> the portal's reply.
//! - `chooser.rs`: the seam. `Chooser::choose(ChooserRequest) -> ChooserResult`; the real one runs a dialog process
//!   (`minice-files --chooser-ui`, request JSON on stdin, one result line on stdout).
//! - `dialog/`: the dialog (handoff v8 §6), Files' own window in a chooser mode; it opens over the asking window
//!   (`minice_glass::dialog_parent`: xdg-foreign parent and xdg-dialog modal hint, set before the window maps).
//! - `memory.rs`: the folder each app last used.
pub mod chooser;
pub mod dialog;
pub mod memory;
mod rawpath;
pub mod request;
pub mod response;
pub mod service;

use std::io::BufRead;
use std::sync::Arc;

/// `--portal`: serve on the session bus until killed. Returns the exit code.
pub fn serve_session() -> i32 {
    let chooser = Arc::new(chooser::ProcessChooser::this_binary());
    let memory = Arc::new(memory::Memory::for_user());
    let home = crate::ops::trash::home_dir();
    let served = zbus::blocking::connection::Builder::session().and_then(|b| service::serve(b, chooser, memory, home));
    match served {
        Ok(_conn) => loop {
            // the connection's executor thread answers calls; this one only keeps it alive
            std::thread::park();
        },
        Err(e) => {
            eprintln!("minice file chooser: cannot serve {}: {e}", service::BUS_NAME);
            1
        }
    }
}

/// `--chooser-ui`: read one request from stdin, show the dialog, print the result line. Returns the exit code.
pub fn dialog_process() -> i32 {
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line).is_err() {
        return 2;
    }
    let result = match serde_json::from_str::<request::ChooserRequest>(&line) {
        Ok(req) => run_dialog(req),
        Err(e) => response::ChooserResult::Failed(format!("bad request: {e}")),
    };
    println!("{}", chooser::result_line(&result));
    0
}

/// The dialog for one request: Files' window in chooser mode; the answer it left, or Cancelled when it was closed.
fn run_dialog(req: request::ChooserRequest) -> response::ChooserResult {
    minice_glass::kwin_effects::keep_own_frame(crate::APP_ID);
    let dir = req.start_folder.clone();
    // over the asking window: winit sets the parent (and the modal hint that dims it) before the window first maps
    if let request::Parent::Wayland(handle) = &req.parent {
        minice_glass::dialog_parent::set_for_next_window(handle, req.modal);
        eprintln!("minice file chooser: over the asking window (xdg-foreign{})", if req.modal { ", modal" } else { "" });
    }
    let shots = std::env::var_os("MINICE_FILES_SHOTS").map(std::path::PathBuf::from).unwrap_or_else(|| ".".into());
    let script = std::env::var_os("MINICE_FILES_SCRIPT").map(std::path::PathBuf::from);
    let args = crate::app::Args { dir, select: Vec::new(), service: false, script, shots, chooser: Some(req) };
    let size = iced::Size::new(dialog::W, dialog::H);
    let r = crate::run(args, size, iced::Size::new(720.0, 460.0));
    match (dialog::ANSWER.get(), r) {
        (Some(a), _) => a.clone(),
        (None, Ok(())) => response::ChooserResult::Cancelled,
        (None, Err(e)) => response::ChooserResult::Failed(format!("the dialog window failed: {e}")),
    }
}
