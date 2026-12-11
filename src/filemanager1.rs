//! "Show in folder" for other apps: the freedesktop `org.freedesktop.FileManager1` D-Bus interface
//! (<https://www.freedesktop.org/wiki/Specifications/file-manager-interface/>), and `--select` on the command line.
//!
//! While Files runs it owns the name `org.freedesktop.FileManager1` unless another file manager has it already (it
//! never takes the name from a running one, and gives it up when one asks). Started by D-Bus activation
//! (`--service`, from the service file `install.sh --default` writes), its first window shows what was asked for
//! instead of the home folder. `ShowFolders` opens each folder, `ShowItems` opens each item's folder with the items
//! selected, `ShowItemProperties` does the same with the information panel open (Files' Properties).
use crate::app::{uri_to_path, Message};
use iced::futures::channel::mpsc::UnboundedSender;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const NAME: &str = "org.freedesktop.FileManager1";
const OBJECT: &str = "/org/freedesktop/FileManager1";
/// More folders than this from one call are dropped (a tab each).
pub const MAX_TABS: usize = 8;

/// What to show: folders to open (in order, the last one ends up active) with the names to select in each.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Reveal {
    pub folders: Vec<(PathBuf, Vec<String>)>,
    /// open the information panel (ShowItemProperties)
    pub properties: bool,
}

/// One URI or path from a caller: `file://` URIs (percent-encoded) and absolute paths; anything else is skipped.
fn local_path(s: &str) -> Option<PathBuf> {
    if s.starts_with("file://") {
        uri_to_path(s)
    } else if s.starts_with('/') {
        Some(PathBuf::from(s))
    } else {
        None
    }
}

/// The folders to open for `uris`: each folder itself (`items == false`), or each item's parent with the item's name
/// to select, items of one folder grouped into one tab in first-seen order.
pub fn plan(uris: &[impl AsRef<str>], items: bool, properties: bool) -> Reveal {
    let mut folders: Vec<(PathBuf, Vec<String>)> = Vec::new();
    for p in uris.iter().filter_map(|u| local_path(u.as_ref())) {
        let p = normalize(&p);
        let (dir, name) = match (items, p.parent(), p.file_name()) {
            (true, Some(parent), Some(name)) => (parent.to_path_buf(), Some(name.to_string_lossy().into_owned())),
            _ => (p, None),
        };
        match folders.iter().position(|(d, _)| *d == dir) {
            Some(i) => {
                let names = &mut folders[i].1;
                if let Some(n) = name.filter(|n| !names.contains(n)) {
                    names.push(n);
                }
            }
            None if folders.len() < MAX_TABS => folders.push((dir, name.into_iter().collect())),
            None => {}
        }
    }
    Reveal { folders, properties }
}

/// `a/./b/` → `a/b` (no file system access: links stay as the caller named them).
fn normalize(p: &Path) -> PathBuf {
    p.components().collect()
}

struct Server {
    tx: UnboundedSender<Message>,
}

impl Server {
    fn send(&self, r: Reveal) {
        if !r.folders.is_empty() {
            let _ = self.tx.unbounded_send(Message::Reveal(r));
        }
    }
}

#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl Server {
    #[zbus(name = "ShowFolders")]
    fn show_folders(&self, uris: Vec<String>, _startup_id: String) {
        self.send(plan(&uris, false, false));
    }
    #[zbus(name = "ShowItems")]
    fn show_items(&self, uris: Vec<String>, _startup_id: String) {
        self.send(plan(&uris, true, false));
    }
    #[zbus(name = "ShowItemProperties")]
    fn show_item_properties(&self, uris: Vec<String>, _startup_id: String) {
        self.send(plan(&uris, true, true));
    }
}

/// Serve the interface on the session bus (in the background; the connection lives as long as the process).
/// `MINICE_FILES_NO_DBUS=1` skips it (scripted runs that must not take the name).
pub fn serve(tx: UnboundedSender<Message>) {
    if std::env::var_os("MINICE_FILES_NO_DBUS").is_some() {
        return;
    }
    static CONN: OnceLock<zbus::blocking::Connection> = OnceLock::new();
    let _ = std::thread::Builder::new().name("filemanager1".into()).spawn(move || {
        use zbus::fdo::{RequestNameFlags, RequestNameReply};
        let conn = match zbus::blocking::connection::Builder::session().and_then(|b| b.serve_at(OBJECT, Server { tx })).and_then(|b| b.build()) {
            Ok(c) => c,
            Err(e) => return eprintln!("minice-files: no session bus for {NAME}: {e}"),
        };
        // never replace a running file manager; let one that starts later take the name
        match conn.request_name_with_flags(NAME, RequestNameFlags::AllowReplacement | RequestNameFlags::DoNotQueue) {
            Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => {}
            Ok(_) => return,
            Err(e) => return eprintln!("minice-files: {NAME} not taken: {e}"),
        }
        let _ = CONN.set(conn);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn items_open_their_folder_selected_and_grouped() {
        let r = plan(&["file:///home/u/Downloads/a.pdf", "file:///home/u/Music/x.ogg", "/home/u/Downloads/b%20c.txt"], true, false);
        assert_eq!(r.folders, vec![(p("/home/u/Downloads"), vec!["a.pdf".into(), "b%20c.txt".into()]), (p("/home/u/Music"), vec!["x.ogg".into()])]);
        assert!(!r.properties);
    }

    #[test]
    fn uris_are_decoded_and_normalized() {
        let r = plan(&["file:///home/u/My%20Files/./r%C3%A9sum%C3%A9.odt", "file://localhost/tmp/x/"], true, true);
        assert_eq!(r.folders, vec![(p("/home/u/My Files"), vec!["résumé.odt".into()]), (p("/tmp"), vec!["x".into()])]);
        assert!(r.properties);
    }

    #[test]
    fn folders_open_themselves() {
        let r = plan(&["file:///home/u/Projects", "file:///home/u/Projects", "/"], false, false);
        assert_eq!(r.folders, vec![(p("/home/u/Projects"), vec![]), (p("/"), vec![])]);
        // the root as an item has no parent: it opens itself
        assert_eq!(plan(&["/"], true, false).folders, vec![(p("/"), vec![])]);
    }

    #[test]
    fn only_local_things_and_a_bounded_number_of_tabs() {
        let r = plan(&["https://example.org/a", "smb://nas/share/x", "relative/path", "file://otherhost/etc/passwd"], true, false);
        assert!(r.folders.is_empty());
        let many: Vec<String> = (0..20).map(|i| format!("/tmp/d{i}/f")).collect();
        assert_eq!(plan(&many, true, false).folders.len(), MAX_TABS);
    }

    #[test]
    fn same_item_twice_is_selected_once() {
        let r = plan(&["/a/b", "file:///a/b"], true, false);
        assert_eq!(r.folders, vec![(p("/a"), vec!["b".into()])]);
    }
}
