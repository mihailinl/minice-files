//! Drag and drop and the file clipboard on Wayland, through the app's OWN objects on iced's connection.
//!
//! winit (and so iced 0.14) has no Wayland drag and drop: no drops from other apps, no drags out. This module
//! wraps winit's `wl_display` as a foreign display (`wayland-backend` client_system), binds its own `wl_seat`,
//! `wl_pointer`/`wl_keyboard` (for input serials) and `wl_data_device`, and runs its own event queue on a
//! thread, so nothing here can stall the UI thread. It provides:
//! - drop targets: `text/uri-list` offers entering the window, as `DndEvent::Enter/Motion/Leave/Drop`;
//! - drag sources: `start_drag` (call it while the button that started the drag is still held, e.g. when the
//!   pointer leaves the window during an in-app drag);
//! - the file clipboard: `set_selection` offers text/uri-list, x-special/gnome-copied-files and
//!   application/x-kde-cutselection like Dolphin and Nautilus do, `read_selection_uris` reads them back.
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::{Arc, Mutex};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::protocol::wl_data_source::{self, WlDataSource};
use wayland_client::protocol::wl_keyboard::{self, WlKeyboard};
use wayland_client::protocol::wl_pointer::{self, WlPointer};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_seat::{self, WlSeat};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{event_created_child, Connection, Dispatch, Proxy, QueueHandle, WEnum};

pub const URI_LIST: &str = "text/uri-list";
/// Marks drags from a minice app; `own_mime()` adds our pid, so a drag that left our window and came back is
/// recognised as ours (and one from another instance is not).
pub const OWN_MIME: &str = "application/x-minice-drag-pid-";

fn own_mime() -> String {
    format!("{OWN_MIME}{}", std::process::id())
}
const GNOME_COPIED: &str = "x-special/gnome-copied-files";
const KDE_CUT: &str = "application/x-kde-cutselection";
const TEXT: &str = "text/plain;charset=utf-8";

#[derive(Debug, Clone)]
pub enum DndEvent {
    /// An offer with files entered our window (surface-local logical coordinates).
    Enter { x: f32, y: f32 },
    Motion { x: f32, y: f32 },
    Leave,
    /// `action` is what the receiver must do (the negotiated action; anything but Move is done as Copy, and the
    /// offer was finished with exactly that action).
    ///
    /// For a negotiated Move the offer is still open: `reply` decides by the Finder rule (move only within one
    /// filesystem, copy across) once the receiver knows the target folder, and finishes the offer with that.
    Drop { x: f32, y: f32, uris: Vec<String>, own: bool, action: DropAction, reply: Option<Arc<DropReply>> },
    /// The clipboard changed; `ours` = it holds what this process put there.
    Selection { ours: bool },
    /// Our drag ended on a target that took it.
    SourceFinished { moved: bool },
    /// Our drag was cancelled (or dropped where nothing accepted it).
    SourceCancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropAction {
    Copy,
    Move,
}

/// What a receiver does for a negotiated action: Move only when Move was negotiated, everything else copies.
pub fn performed(negotiated: Option<DndAction>) -> DropAction {
    if negotiated == Some(DndAction::Move) {
        DropAction::Move
    } else {
        DropAction::Copy
    }
}

/// The Finder rule for a negotiated Move: it stays a move only when every source is on the target's filesystem
/// (by `st_dev`); across devices (a USB stick, another disk, anything unknown) it is a copy.
pub fn finder_rule(negotiated: DropAction, src_devs: &[Option<u64>], dst_dev: Option<u64>) -> DropAction {
    match (negotiated, dst_dev) {
        (DropAction::Move, Some(d)) if !src_devs.is_empty() && src_devs.iter().all(|s| *s == Some(d)) => DropAction::Move,
        _ => DropAction::Copy,
    }
}

/// An offer with a negotiated Move, kept open until the receiver knows where the files go.
/// Dropping it unanswered finishes the offer as a Copy (the source never deletes).
pub struct DropReply {
    conn: Connection,
    offer: Mutex<Option<WlDataOffer>>,
}

impl std::fmt::Debug for DropReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DropReply")
    }
}

impl DropReply {
    /// Decide Move or Copy for `srcs` dropped into `dst` (stat calls: run it on a worker) and finish the offer with it.
    pub fn decide(&self, srcs: &[std::path::PathBuf], dst: &std::path::Path) -> DropAction {
        use std::os::unix::fs::MetadataExt;
        let dev = |p: &std::path::Path| std::fs::symlink_metadata(p).ok().map(|m| m.dev());
        let devs: Vec<Option<u64>> = srcs.iter().map(|s| dev(s)).collect();
        let action = finder_rule(DropAction::Move, &devs, std::fs::metadata(dst).ok().map(|m| m.dev()));
        self.finish(action);
        action
    }

    fn finish(&self, action: DropAction) {
        let Some(offer) = self.offer.lock().ok().and_then(|mut o| o.take()) else { return };
        if action == DropAction::Copy {
            offer.set_actions(DndAction::Copy, DndAction::Copy);
        }
        offer.finish();
        offer.destroy();
        let _ = self.conn.flush();
    }
}

impl Drop for DropReply {
    fn drop(&mut self) {
        self.finish(DropAction::Copy);
    }
}

type Sink = Box<dyn Fn(DndEvent) + Send + Sync>;

#[derive(Default)]
struct Shared {
    sink: Option<Sink>,
    press_serial: Option<u32>,
    input_serial: Option<u32>,
    offer: Option<WlDataOffer>,
    offer_pos: (f32, f32),
    offer_own: bool,
    selection: Option<WlDataOffer>,
    source: Option<WlDataSource>,
    clip_source: Option<WlDataSource>,
}

struct State {
    shared: Arc<Mutex<Shared>>,
    surface: WlSurface,
    seat: WlSeat,
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
}

/// Payloads a source serves, by mime type.
struct SourceData(Vec<(String, Vec<u8>)>);

#[derive(Default)]
struct OfferData(Mutex<Vec<String>>, Mutex<Option<DndAction>>);

#[derive(Clone)]
pub struct Dnd {
    conn: Connection,
    qh: QueueHandle<State>,
    shared: Arc<Mutex<Shared>>,
    surface: WlSurface,
    device: WlDataDevice,
    manager: WlDataDeviceManager,
}

impl std::fmt::Debug for Dnd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Dnd")
    }
}

fn emit(shared: &Arc<Mutex<Shared>>, e: DndEvent) {
    if let Ok(s) = shared.lock() {
        if let Some(sink) = &s.sink {
            sink(e);
        }
    }
}

impl Dnd {
    /// Attach to a window's Wayland connection. None on X11 or when the compositor lacks a data device.
    pub fn attach(w: &dyn iced::window::Window) -> Option<Dnd> {
        let RawDisplayHandle::Wayland(d) = w.display_handle().ok()?.as_raw() else { return None };
        let RawWindowHandle::Wayland(h) = w.window_handle().ok()?.as_raw() else { return None };
        // SAFETY: the display pointer comes from winit and outlives the window (and this object, which the app
        // drops with the window). Foreign means we never close it.
        let backend = unsafe { wayland_backend::client::Backend::from_foreign_display(d.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        let (globals, mut queue) = registry_queue_init::<State>(&conn).ok()?;
        let qh = queue.handle();
        // SAFETY: winit's wl_surface pointer, valid while the window lives.
        let sid = unsafe { wayland_backend::client::ObjectId::from_ptr(WlSurface::interface(), h.surface.as_ptr().cast()) }.ok()?;
        let surface = WlSurface::from_id(&conn, sid).ok()?;
        let seat: WlSeat = globals.bind(&qh, 1..=7, ()).ok()?;
        let manager: WlDataDeviceManager = globals.bind(&qh, 1..=3, ()).ok()?;
        let device = manager.get_data_device(&seat, &qh, ());
        let shared = Arc::new(Mutex::new(Shared::default()));
        let mut state = State { shared: shared.clone(), surface: surface.clone(), seat, pointer: None, keyboard: None };
        queue.roundtrip(&mut state).ok()?;
        std::thread::Builder::new()
            .name("wl-dnd".into())
            .spawn(move || loop {
                if queue.blocking_dispatch(&mut state).is_err() {
                    return;
                }
            })
            .ok()?;
        Some(Dnd { conn, qh, shared, surface, device, manager })
    }

    pub fn set_sink(&self, f: impl Fn(DndEvent) + Send + Sync + 'static) {
        if let Ok(mut s) = self.shared.lock() {
            s.sink = Some(Box::new(f));
        }
    }

    fn uri_payloads(uris: &[String], cut: bool) -> Vec<(String, Vec<u8>)> {
        let list: String = uris.iter().map(|u| format!("{u}\r\n")).collect();
        let gnome = format!("{}\n{}", if cut { "cut" } else { "copy" }, uris.join("\n"));
        let text = uris.iter().map(|u| uri_to_text(u)).collect::<Vec<_>>().join("\n");
        vec![
            (URI_LIST.into(), list.into_bytes()),
            (GNOME_COPIED.into(), gnome.into_bytes()),
            (KDE_CUT.into(), if cut { b"1".to_vec() } else { b"0".to_vec() }),
            (TEXT.into(), text.clone().into_bytes()),
            ("UTF8_STRING".into(), text.into_bytes()),
        ]
    }

    /// Start a system drag of `uris` from our window, using the serial of the button press that is still
    /// held. Returns false when there is no such press.
    pub fn start_drag(&self, uris: &[String], copy: bool) -> bool {
        let Ok(mut s) = self.shared.lock() else { return false };
        let Some(serial) = s.press_serial else { return false };
        let mut payloads = Self::uri_payloads(uris, false);
        payloads.push((own_mime(), std::process::id().to_string().into_bytes()));
        let src = self.manager.create_data_source(&self.qh, SourceData(payloads.iter().map(|(m, d)| (m.clone(), d.clone())).collect()));
        for (m, _) in &payloads {
            src.offer(m.clone());
        }
        if src.version() >= 3 {
            src.set_actions(if copy { DndAction::Copy } else { DndAction::Copy | DndAction::Move });
        }
        self.device.start_drag(Some(&src), &self.surface, None, serial);
        s.source = Some(src);
        drop(s);
        let _ = self.conn.flush();
        true
    }

    /// Put files on the clipboard the way Dolphin/Nautilus read them.
    pub fn set_selection(&self, uris: &[String], cut: bool) -> bool {
        let Ok(mut s) = self.shared.lock() else { return false };
        let Some(serial) = s.input_serial.or(s.press_serial) else { return false };
        let mut payloads = Self::uri_payloads(uris, cut);
        payloads.push((own_mime(), std::process::id().to_string().into_bytes()));
        let src = self.manager.create_data_source(&self.qh, SourceData(payloads.iter().map(|(m, d)| (m.clone(), d.clone())).collect()));
        for (m, _) in &payloads {
            src.offer(m.clone());
        }
        self.device.set_selection(Some(&src), serial);
        if let Some(old) = s.clip_source.replace(src) {
            old.destroy();
        }
        drop(s);
        let _ = self.conn.flush();
        true
    }

    /// Empty the clipboard (after pasting a cut, as KIO does), so a second paste can't move gone or new items.
    pub fn clear_selection(&self) -> bool {
        let Ok(mut s) = self.shared.lock() else { return false };
        let Some(serial) = s.input_serial.or(s.press_serial) else { return false };
        self.device.set_selection(None, serial);
        if let Some(old) = s.clip_source.take() {
            old.destroy();
        }
        drop(s);
        let _ = self.conn.flush();
        true
    }

    /// The clipboard's files (text/uri-list), and whether they were cut. Blocking: call it from a worker.
    pub fn read_selection_uris(&self) -> Option<(Vec<String>, bool)> {
        let offer = self.shared.lock().ok()?.selection.clone()?;
        let mimes = offer.data::<OfferData>().map(|d| d.0.lock().map(|v| v.clone()).unwrap_or_default()).unwrap_or_default();
        if !mimes.iter().any(|m| m == URI_LIST) {
            return None;
        }
        let list = receive(&self.conn, &offer, URI_LIST)?;
        let cut = if mimes.iter().any(|m| m == KDE_CUT) {
            receive(&self.conn, &offer, KDE_CUT).map(|b| b.first() == Some(&b'1')).unwrap_or(false)
        } else if mimes.iter().any(|m| m == GNOME_COPIED) {
            receive(&self.conn, &offer, GNOME_COPIED).map(|b| b.starts_with(b"cut")).unwrap_or(false)
        } else {
            false
        };
        Some((parse_uri_list(&String::from_utf8_lossy(&list)), cut))
    }
}

fn uri_to_text(u: &str) -> String {
    u.strip_prefix("file://").map(|p| String::from_utf8_lossy(&percent_decode(p)).into_owned()).unwrap_or_else(|| u.to_string())
}

fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

pub fn parse_uri_list(s: &str) -> Vec<String> {
    s.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_string).collect()
}

/// Read one mime type of an offer through a pipe (blocking, with a 3 s cap so a dead source cannot hang us).
fn receive(conn: &Connection, offer: &WlDataOffer, mime: &str) -> Option<Vec<u8>> {
    let mut fds = [0; 2];
    // SAFETY: pipe2 fills two fds.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return None;
    }
    // SAFETY: fresh fds we own.
    let (r, w) = unsafe { (std::fs::File::from(OwnedFd::from_raw_fd(fds[0])), OwnedFd::from_raw_fd(fds[1])) };
    offer.receive(mime.into(), w.as_fd());
    drop(w);
    let _ = conn.flush();
    let mut out = Vec::new();
    let mut r = r;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut buf = [0u8; 8192];
    loop {
        let mut p = libc::pollfd { fd: std::os::fd::AsRawFd::as_raw_fd(&r), events: libc::POLLIN, revents: 0 };
        let left = deadline.saturating_duration_since(std::time::Instant::now()).as_millis() as i32;
        if left <= 0 {
            return None;
        }
        // SAFETY: one valid pollfd.
        if unsafe { libc::poll(&mut p, 1, left) } <= 0 {
            return None;
        }
        match r.read(&mut buf) {
            Ok(0) => return Some(out),
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

use std::os::fd::FromRawFd;

// ---- dispatch -------------------------------------------------------------------------------------------

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &WlRegistry, _: wayland_client::protocol::wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlSeat, ()> for State {
    fn event(st: &mut Self, seat: &WlSeat, ev: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(c) } = ev {
            if c.contains(wl_seat::Capability::Pointer) && st.pointer.is_none() {
                st.pointer = Some(seat.get_pointer(qh, ()));
            }
            if c.contains(wl_seat::Capability::Keyboard) && st.keyboard.is_none() {
                st.keyboard = Some(seat.get_keyboard(qh, ()));
            }
        }
        let _ = &st.seat;
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(st: &mut Self, _: &WlPointer, ev: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_pointer::Event::Button { serial, button, state: WEnum::Value(s), .. } = ev {
            if let Ok(mut sh) = st.shared.lock() {
                sh.input_serial = Some(serial);
                if button == 0x110 {
                    sh.press_serial = if s == wl_pointer::ButtonState::Pressed { Some(serial) } else { None };
                }
            }
        }
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(st: &mut Self, _: &WlKeyboard, ev: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let serial = match ev {
            wl_keyboard::Event::Key { serial, .. } | wl_keyboard::Event::Enter { serial, .. } => serial,
            _ => return,
        };
        if let Ok(mut sh) = st.shared.lock() {
            sh.input_serial = Some(serial);
        }
    }
}

impl Dispatch<WlDataDeviceManager, ()> for State {
    fn event(_: &mut Self, _: &WlDataDeviceManager, _: <WlDataDeviceManager as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(st: &mut Self, _: &WlDataDevice, ev: wl_data_device::Event, _: &(), conn: &Connection, _: &QueueHandle<Self>) {
        match ev {
            wl_data_device::Event::Enter { serial, surface, x, y, id } => {
                let ours = surface == st.surface;
                let Some(offer) = id else { return };
                let mimes = offer.data::<OfferData>().map(|d| d.0.lock().map(|v| v.clone()).unwrap_or_default()).unwrap_or_default();
                let files = ours && mimes.iter().any(|m| m == URI_LIST);
                if files {
                    offer.accept(serial, Some(URI_LIST.into()));
                    if offer.version() >= 3 {
                        offer.set_actions(DndAction::Copy | DndAction::Move, DndAction::Move);
                    }
                    if let Ok(mut sh) = st.shared.lock() {
                        sh.offer = Some(offer);
                        sh.offer_pos = (x as f32, y as f32);
                        sh.offer_own = mimes.iter().any(|m| *m == own_mime());
                    }
                    emit(&st.shared, DndEvent::Enter { x: x as f32, y: y as f32 });
                } else {
                    offer.accept(serial, None);
                }
            }
            wl_data_device::Event::Motion { x, y, .. } => {
                let active = st.shared.lock().map(|mut s| {
                    s.offer_pos = (x as f32, y as f32);
                    s.offer.is_some()
                });
                if active.unwrap_or(false) {
                    emit(&st.shared, DndEvent::Motion { x: x as f32, y: y as f32 });
                }
            }
            wl_data_device::Event::Leave => {
                let had = st.shared.lock().ok().and_then(|mut s| s.offer.take());
                if let Some(o) = had {
                    o.destroy();
                    emit(&st.shared, DndEvent::Leave);
                }
            }
            wl_data_device::Event::Drop => {
                let (offer, (x, y), own) = match st.shared.lock() {
                    Ok(mut s) => (s.offer.take(), s.offer_pos, s.offer_own),
                    Err(_) => return,
                };
                let Some(offer) = offer else { return };
                // read the list on a thread: the source may be this very process (whose queue is this one)
                let (conn, shared) = (conn.clone(), st.shared.clone());
                let negotiated = offer.data::<OfferData>().and_then(|d| d.1.lock().ok().and_then(|a| *a));
                let action = performed(negotiated);
                std::thread::spawn(move || {
                    let uris = receive(&conn, &offer, URI_LIST).map(|b| parse_uri_list(&String::from_utf8_lossy(&b))).unwrap_or_default();
                    if action == DropAction::Move && offer.version() >= 3 {
                        // the receiver picks the folder; DropReply finishes the offer with what is really done
                        let reply = Arc::new(DropReply { conn: conn.clone(), offer: Mutex::new(Some(offer)) });
                        emit(&shared, DndEvent::Drop { x, y, uris, own, action, reply: Some(reply) });
                        return;
                    }
                    if offer.version() >= 3 {
                        // finish with what we will actually do, so a source never deletes after a copy
                        if action == DropAction::Copy && negotiated != Some(DndAction::Copy) {
                            offer.set_actions(DndAction::Copy, DndAction::Copy);
                        }
                        offer.finish();
                    }
                    offer.destroy();
                    let _ = conn.flush();
                    // a pre-v3 offer has no finish/actions: never treat it as a move
                    emit(&shared, DndEvent::Drop { x, y, uris, own, action: DropAction::Copy, reply: None });
                });
            }
            wl_data_device::Event::Selection { id } => {
                let ours = id.as_ref().and_then(|o| o.data::<OfferData>()).map(|d| d.0.lock().map(|v| v.iter().any(|m| *m == own_mime())).unwrap_or(false)).unwrap_or(false);
                if let Ok(mut s) = st.shared.lock() {
                    if let Some(old) = std::mem::replace(&mut s.selection, id) {
                        old.destroy();
                    }
                }
                emit(&st.shared, DndEvent::Selection { ours });
            }
            _ => {}
        }
    }
    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, OfferData::default()),
    ]);
}

impl Dispatch<WlDataOffer, OfferData> for State {
    fn event(_: &mut Self, _: &WlDataOffer, ev: wl_data_offer::Event, data: &OfferData, _: &Connection, _: &QueueHandle<Self>) {
        match ev {
            wl_data_offer::Event::Offer { mime_type } => {
                if let Ok(mut v) = data.0.lock() {
                    v.push(mime_type);
                }
            }
            // the compositor's negotiated action (the last one before the drop counts)
            wl_data_offer::Event::Action { dnd_action: WEnum::Value(a) } => {
                if let Ok(mut v) = data.1.lock() {
                    *v = Some(a);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlDataSource, SourceData> for State {
    fn event(st: &mut Self, src: &WlDataSource, ev: wl_data_source::Event, data: &SourceData, _: &Connection, _: &QueueHandle<Self>) {
        match ev {
            wl_data_source::Event::Send { mime_type, fd } => {
                if let Some((_, bytes)) = data.0.iter().find(|(m, _)| *m == mime_type) {
                    let bytes = bytes.clone();
                    // never block the queue on a slow reader
                    std::thread::spawn(move || {
                        let mut f = std::fs::File::from(fd);
                        let _ = f.write_all(&bytes);
                    });
                }
            }
            wl_data_source::Event::DndFinished => {
                let moved = false;
                if let Ok(mut s) = st.shared.lock() {
                    s.source = None;
                }
                src.destroy();
                emit(&st.shared, DndEvent::SourceFinished { moved });
            }
            wl_data_source::Event::Cancelled => {
                let was_drag = st.shared.lock().map(|mut s| {
                    if s.source.as_ref() == Some(src) {
                        s.source = None;
                        true
                    } else {
                        if s.clip_source.as_ref() == Some(src) {
                            s.clip_source = None;
                        }
                        false
                    }
                });
                src.destroy();
                if was_drag.unwrap_or(false) {
                    emit(&st.shared, DndEvent::SourceCancelled);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payloads_match_other_file_managers() {
        let p = Dnd::uri_payloads(&["file:///home/u/a%20b.txt".into(), "file:///x".into()], true);
        let get = |m: &str| String::from_utf8(p.iter().find(|(k, _)| k == m).unwrap().1.clone()).unwrap();
        assert_eq!(get(URI_LIST), "file:///home/u/a%20b.txt\r\nfile:///x\r\n");
        assert_eq!(get(GNOME_COPIED), "cut\nfile:///home/u/a%20b.txt\nfile:///x");
        assert_eq!(get(KDE_CUT), "1");
        assert_eq!(get(TEXT), "/home/u/a b.txt\n/x");
        assert_eq!(parse_uri_list("# c\r\nfile:///a\r\n\r\n"), vec!["file:///a".to_string()]);
    }

    #[test]
    fn a_negotiated_move_moves_only_within_one_filesystem() {
        use DropAction::*;
        assert_eq!(finder_rule(Move, &[Some(1), Some(1)], Some(1)), Move);
        assert_eq!(finder_rule(Move, &[Some(1), Some(2)], Some(1)), Copy, "one item from a USB stick");
        assert_eq!(finder_rule(Move, &[Some(2)], Some(1)), Copy);
        assert_eq!(finder_rule(Move, &[None], Some(1)), Copy);
        assert_eq!(finder_rule(Move, &[Some(1)], None), Copy);
        assert_eq!(finder_rule(Move, &[], Some(1)), Copy);
        assert_eq!(finder_rule(Copy, &[Some(1)], Some(1)), Copy);
    }

    #[test]
    fn only_a_negotiated_move_moves() {
        assert_eq!(performed(Some(DndAction::Move)), DropAction::Move);
        assert_eq!(performed(Some(DndAction::Copy)), DropAction::Copy);
        assert_eq!(performed(Some(DndAction::Ask)), DropAction::Copy);
        assert_eq!(performed(None), DropAction::Copy);
    }
}
