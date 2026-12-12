//! What the context menus of the sidebar rows (places, disks, network mounts, the Trash) and of the tabs do, and the
//! Properties window and the empty-Trash question they lead to. The items' own menu is `App::menu_action`.
use crate::app::{spawn_io, App, MenuAction, MenuTarget, Message};
use crate::places::{Place, PlaceIcon};
use crate::properties::{self, Target};
use iced::Task;
use std::path::PathBuf;
use std::sync::Arc;

/// Which menu a sidebar row gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Place,
    /// a mounted disk; `removable` ones can be unmounted and ejected
    Disk { removable: bool },
    Network,
    Trash,
}

pub fn row_kind(p: &Place) -> RowKind {
    match p.icon {
        PlaceIcon::Trash => RowKind::Trash,
        PlaceIcon::Network => RowKind::Network,
        PlaceIcon::Root | PlaceIcon::Drive => RowKind::Disk { removable: false },
        PlaceIcon::Removable => RowKind::Disk { removable: true },
        _ => RowKind::Place,
    }
}

impl App {
    /// A menu choice with what the menu was opened on.
    pub(crate) fn menu_action_on(&mut self, a: MenuAction, target: Option<MenuTarget>) -> Task<Message> {
        match target {
            Some(MenuTarget::Place(p)) => self.place_action(a, p),
            Some(MenuTarget::Tab(i)) => self.tab_action(a, i),
            _ => self.menu_action(a),
        }
    }

    fn place_action(&mut self, a: MenuAction, p: Place) -> Task<Message> {
        let kind = row_kind(&p);
        match a {
            MenuAction::Open => return self.update(Message::Navigate(p.path)),
            MenuAction::OpenInNewTab => {
                self.tabs.open(p.path.clone());
                self.open_dir(p.path, false);
            }
            MenuAction::Terminal => {
                let dir = p.path;
                spawn_io(&self.tx, move || crate::opener::open_terminal(&dir), Message::Toast);
            }
            MenuAction::CopyPath => return iced::clipboard::write(p.path.to_string_lossy().into_owned()),
            MenuAction::Properties => {
                let target = match kind {
                    RowKind::Disk { .. } | RowKind::Network => Target::Disk { mount: p.path, name: p.name },
                    _ => Target::Paths(vec![p.path]),
                };
                self.open_properties(target);
            }
            MenuAction::EmptyTrash => self.ask_empty_trash(),
            MenuAction::Unmount | MenuAction::Eject if kind == (RowKind::Disk { removable: true }) => {
                let eject = a == MenuAction::Eject;
                let mount = p.path;
                if self.listing.dir.starts_with(&mount) {
                    // leave the disk first: an open folder keeps it busy
                    let home = crate::ops::trash::home_dir();
                    self.open_dir(home, true);
                }
                spawn_io(
                    &self.tx,
                    move || {
                        let info = crate::devices::disk_info(&mount).ok_or_else(|| "Not mounted any more".to_string())?;
                        crate::devices::unmount(&crate::devices::Udisks, &info, eject)
                    },
                    |r| Message::Toast(r.unwrap_or_else(|e| format!("Could not unmount: {e}"))),
                );
            }
            _ => {}
        }
        Task::none()
    }

    fn tab_action(&mut self, a: MenuAction, i: usize) -> Task<Message> {
        let Some(dir) = self.tabs.list.get(i).map(|t| t.dir().to_path_buf()) else { return Task::none() };
        match a {
            MenuAction::NewTab => return self.update(Message::NewTab),
            MenuAction::CloseTab => return self.update(Message::CloseTab(i)),
            MenuAction::CloseOtherTabs => {
                // close from the end so the indexes of the ones still to close stay put
                for j in (0..self.tabs.list.len()).rev().filter(|&j| j != i) {
                    let _ = self.update(Message::CloseTab(j));
                }
            }
            MenuAction::Terminal => spawn_io(&self.tx, move || crate::opener::open_terminal(&dir), Message::Toast),
            MenuAction::CopyPath => return iced::clipboard::write(dir.to_string_lossy().into_owned()),
            MenuAction::Properties => self.open_properties(Target::Paths(vec![dir])),
            _ => {}
        }
        Task::none()
    }

    /// Open the Properties window for `target`; its facts come from a worker (folder sizes in a second step).
    pub(crate) fn open_properties(&mut self, target: Target) {
        self.props_gen += 1;
        let gen = self.props_gen;
        let tx = self.tx.clone();
        let home = crate::ops::trash::home_dir();
        let _ = std::thread::Builder::new().name("props".into()).spawn(move || {
            let send = |p: properties::Props| tx.unbounded_send(Message::Props(Arc::new(p), gen)).is_ok();
            match target {
                Target::Disk { mount, name } => {
                    if let Some(info) = crate::devices::disk_info(&mount) {
                        send(properties::disk_props(&info, &name));
                    }
                }
                Target::Paths(paths) => {
                    let first = properties::path_props(&paths, &home, None);
                    let counting = first.counting;
                    if !send(first) || !counting {
                        return;
                    }
                    let dirs: Vec<PathBuf> = paths.iter().filter(|p| p.symlink_metadata().map(|m| m.is_dir()).unwrap_or(false)).cloned().collect();
                    let c = properties::count(&dirs, std::time::Duration::from_secs(8));
                    send(properties::path_props(&paths, &home, Some(c)));
                }
            }
        });
    }

    /// Ask before emptying the Trash (its items are listed on a worker).
    pub(crate) fn ask_empty_trash(&mut self) {
        let files = self.trash.home.join("files");
        spawn_io(&self.tx, move || std::fs::read_dir(&files).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default(), Message::EmptyTrashAsk);
    }

    /// A sidebar row by its name (scripts).
    pub(crate) fn place_named(&self, name: &str) -> Option<Place> {
        self.places.iter().chain(&self.devices).chain(&self.network).chain(std::iter::once(&self.trash_place)).find(|p| p.name == name).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_by_icon() {
        let p = |icon| Place { name: "x".into(), path: "/x".into(), icon, space: None };
        assert_eq!(row_kind(&p(PlaceIcon::Downloads)), RowKind::Place);
        assert_eq!(row_kind(&p(PlaceIcon::Root)), RowKind::Disk { removable: false });
        assert_eq!(row_kind(&p(PlaceIcon::Removable)), RowKind::Disk { removable: true });
        assert_eq!(row_kind(&p(PlaceIcon::Network)), RowKind::Network);
        assert_eq!(row_kind(&p(PlaceIcon::Trash)), RowKind::Trash);
    }
}
