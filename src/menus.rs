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
    /// a disk; `removable`: not a system disk, so it can be unmounted, locked and ejected (UDisks knows it)
    Disk { removable: bool },
    Network,
    Trash,
}

pub fn row_kind(p: &Place) -> RowKind {
    match p.icon {
        PlaceIcon::Trash => RowKind::Trash,
        PlaceIcon::Network => RowKind::Network,
        PlaceIcon::Root | PlaceIcon::Drive | PlaceIcon::Removable => RowKind::Disk { removable: p.volume.as_ref().is_some_and(|v| v.can_control()) },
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
        if p.needs_mount() && matches!(a, MenuAction::Open | MenuAction::OpenInNewTab) {
            return self.update(Message::OpenVolume(Box::new(p)));
        }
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
                    RowKind::Disk { .. } | RowKind::Network => Target::Disk { mount: p.path, name: p.name, volume: p.volume },
                    _ => Target::Paths(vec![p.path]),
                };
                self.open_properties(target);
            }
            MenuAction::EmptyTrash => self.ask_empty_trash(),
            MenuAction::Unmount | MenuAction::Lock | MenuAction::Eject if kind == (RowKind::Disk { removable: true }) => self.disk_action(a, &p),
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
                Target::Disk { mount, name, volume } => {
                    // a mounted disk: what the kernel says about it; one that is not mounted (or locked): UDisks' facts
                    let info = (!mount.as_os_str().is_empty()).then(|| crate::devices::disk_info(&mount)).flatten();
                    match (info, volume) {
                        (Some(info), v) => send(properties::disk_props(&info, &name, v.as_deref())),
                        (None, Some(v)) => send(properties::volume_props(&v, &name)),
                        (None, None) => true,
                    };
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
        let p = |icon| Place { name: "x".into(), path: "/x".into(), icon, space: None, volume: None };
        assert_eq!(row_kind(&p(PlaceIcon::Downloads)), RowKind::Place);
        assert_eq!(row_kind(&p(PlaceIcon::Root)), RowKind::Disk { removable: false });
        // without UDisks' word a disk is not offered for unmounting
        assert_eq!(row_kind(&p(PlaceIcon::Removable)), RowKind::Disk { removable: false });
        let (blocks, drives) = crate::udisks::tests::owner_blocks();
        let vols = crate::udisks::volumes(&blocks, &drives);
        let stick = Place { volume: vols.iter().find(|v| !v.system).cloned().map(Box::new), ..p(PlaceIcon::Removable) };
        assert_eq!(row_kind(&stick), RowKind::Disk { removable: true });
        let buildfs = Place { volume: vols.iter().find(|v| v.name == "buildfs").cloned().map(Box::new), ..p(PlaceIcon::Drive) };
        assert_eq!(row_kind(&buildfs), RowKind::Disk { removable: false }, "system partitions are never unmounted from here");
        assert_eq!(row_kind(&p(PlaceIcon::Network)), RowKind::Network);
        assert_eq!(row_kind(&p(PlaceIcon::Trash)), RowKind::Trash);
    }
}
