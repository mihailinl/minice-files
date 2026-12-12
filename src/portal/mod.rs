//! Minice's file chooser as an xdg-desktop-portal backend: apps that open or save through the portal (browsers,
//! Electron and Flatpak apps, Telegram) get Minice's dialog instead of the desktop's.
//!
//! - `minice-files --portal`: the D-Bus service `org.freedesktop.impl.portal.desktop.minice` (`service.rs`), started
//!   by D-Bus activation; `install.sh --file-dialogs` writes the activation file, `minice.portal` and the portals.conf
//!   line that routes `org.freedesktop.impl.portal.FileChooser` here.
//! - `request.rs` / `response.rs`: the portal's options -> `ChooserRequest`, `ChooserResult` -> the portal's reply.
//! - `chooser.rs`: the seam. `Chooser::choose(ChooserRequest) -> ChooserResult`; the real one runs a dialog process
//!   (`minice-files --chooser-ui`, request JSON on stdin, one result line on stdout).
//! - `placeholder.rs`: the TEMPORARY dialog until the designed one exists. `foreign.rs`: the parent window.
//! - `memory.rs`: the folder each app last used.
pub mod chooser;
pub mod foreign;
pub mod memory;
pub mod placeholder;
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
        Ok(req) => placeholder::run(req),
        Err(e) => response::ChooserResult::Failed(format!("bad request: {e}")),
    };
    println!("{}", chooser::result_line(&result));
    0
}
