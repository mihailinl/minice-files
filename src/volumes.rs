//! What Files does with UDisks' disks: keeps the Devices rows live (`udisks::bus::watch` on a worker), mounts a disk
//! that is clicked, asks for a locked disk's passphrase (the dialog in `view::overlays`), and runs Unmount, Lock and
//! Eject from a row's menu. Every D-Bus call runs on a worker; the passphrase only lives in [`UnlockDialog`] and the
//! worker's copy, both zeroed when dropped.
use crate::lang::{tr, trf, trk};
use crate::app::{spawn_io, App, MenuAction, Message, UnlockDialog, UnlockMsg};
use crate::places::{self, Place};
use crate::udisks::{self, BusError, DiskBus, Secret, VolState, Volume};
use iced::Task;
use std::path::PathBuf;
use std::sync::Arc;

pub const PASS_ID: &str = "passphrase";

impl App {
    /// Connect to UDisks2 and follow it (a worker for the app's life). Without UDisks the Devices rows are mountinfo's.
    pub(crate) fn spawn_disks(&self) {
        let tx = self.tx.clone();
        let slot = self.disk_bus.clone();
        let _ = std::thread::Builder::new().name("udisks".into()).spawn(move || {
            let Ok(bus) = udisks::bus::Bus::connect() else { return };
            let bus = Arc::new(bus);
            let _ = slot.set(bus.clone());
            udisks::bus::watch(&bus, |v| tx.unbounded_send(Message::Volumes(Arc::new(v))).is_ok());
        });
    }

    fn bus(&self) -> Option<Arc<dyn DiskBus>> {
        self.disk_bus.get().cloned()
    }

    pub(crate) fn set_volumes(&mut self, v: Vec<Volume>) {
        // a stick pulled out while its passphrase was asked: the question goes with it
        if let Some(d) = &self.unlock {
            if !v.iter().any(|x| x.crypto.as_ref().map(|c| &c.container) == d.volume.crypto.as_ref().map(|c| &c.container)) {
                self.unlock = None;
            }
        }
        self.volumes = v;
        self.devices = places::merge_devices(&self.mounted, &self.volumes);
    }

    /// A click on a disk row that is not mounted.
    pub(crate) fn open_volume(&mut self, p: Place) -> Task<Message> {
        self.close_menus();
        let Some(vol) = p.volume.map(|v| *v) else { return self.update(Message::Navigate(p.path)) };
        match &vol.state {
            VolState::Mounted(m) => self.update(Message::Navigate(m.clone())),
            VolState::Locked => {
                self.unlock = Some(UnlockDialog { volume: vol, pass: Secret::default(), show: false, error: None, busy: false });
                iced::widget::operation::focus(PASS_ID)
            }
            VolState::Unmounted => {
                let Some(bus) = self.bus() else { return Task::none() };
                spawn_io(&self.tx, move || udisks::open(bus.as_ref(), &vol, None), Message::VolumeOpened);
                Task::none()
            }
        }
    }

    pub(crate) fn on_unlock(&mut self, m: UnlockMsg) -> Task<Message> {
        let Some(d) = self.unlock.as_mut() else { return Task::none() };
        match m {
            UnlockMsg::Input(s) => {
                if !d.busy {
                    d.pass = s;
                    d.error = None;
                }
            }
            UnlockMsg::Show(on) => d.show = on,
            UnlockMsg::Cancel => {
                if !d.busy {
                    self.unlock = None;
                }
            }
            UnlockMsg::Submit => {
                if d.busy || d.pass.is_empty() {
                    return Task::none();
                }
                let Some(bus) = self.disk_bus.get().cloned() else {
                    d.error = Some(tr("The disk service is not available").into());
                    return Task::none();
                };
                d.busy = true;
                d.error = None;
                let (vol, pass) = (d.volume.clone(), d.pass.clone());
                spawn_io(&self.tx, move || udisks::open(bus.as_ref(), &vol, Some(&pass)), Message::VolumeOpened);
            }
        }
        Task::none()
    }

    pub(crate) fn volume_opened(&mut self, r: Result<PathBuf, BusError>) -> Task<Message> {
        match (r, self.unlock.as_mut()) {
            (Ok(mount), _) => {
                self.unlock = None;
                self.open_dir(mount, true);
            }
            (Err(BusError::WrongPassphrase), Some(d)) => {
                d.busy = false;
                d.pass = Secret::default();
                d.error = Some(tr("Wrong passphrase. Try again.").into());
                return iced::widget::operation::focus(PASS_ID);
            }
            (Err(BusError::Cancelled), Some(d)) => d.busy = false,
            (Err(e), Some(d)) => {
                d.busy = false;
                d.error = Some(e.to_string());
            }
            (Err(BusError::Cancelled), None) => {}
            (Err(e), None) => self.toast(trf("Could not open the disk: {error}", &[("error", &e.to_string())])),
        }
        Task::none()
    }

    /// Unmount, Lock or Eject from a disk row's menu.
    pub(crate) fn disk_action(&mut self, a: MenuAction, p: &Place) {
        let (Some(vol), Some(bus)) = (p.volume.as_deref().cloned(), self.bus()) else { return };
        if let Some(m) = vol.mount_point() {
            if self.listing.dir.starts_with(m) {
                // leave the disk first: an open folder keeps it busy
                self.open_dir(crate::ops::trash::home_dir(), true);
            }
        }
        let what = match a {
            MenuAction::Unmount => trk!("Could not unmount: {error}"),
            MenuAction::Lock => trk!("Could not lock: {error}"),
            _ => trk!("Could not eject: {error}"),
        };
        spawn_io(
            &self.tx,
            move || match a {
                MenuAction::Unmount => udisks::unmount(bus.as_ref(), &vol),
                MenuAction::Lock => udisks::lock(bus.as_ref(), &vol),
                _ => udisks::eject(bus.as_ref(), &vol),
            },
            move |r| match r {
                Ok(s) => Message::Toast(s),
                Err(BusError::Cancelled) => Message::Toast(tr("Cancelled").into()),
                Err(e) => Message::Toast(trf(what, &[("error", &e.to_string())])),
            },
        );
    }
}
