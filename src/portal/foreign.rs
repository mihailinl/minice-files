//! The dialog over the app that asked for it: xdg-foreign v2. The app exported its toplevel and passed the handle as
//! `parent_window = "wayland:HANDLE"`; the dialog imports it (`zxdg_importer_v2.import_toplevel`) and makes its own
//! toplevel a child of it (`set_parent_of`). KWin then keeps the dialog above that window and places it on it.
//!
//! Like `dnd.rs`, this binds its own objects on winit's `wl_display` (a foreign display), so nothing here touches
//! winit's state. Keep the returned `Imported` as long as the dialog lives; dropping it unparents the window.
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::xdg::foreign::zv2::client::zxdg_imported_v2::{self, ZxdgImportedV2};
use wayland_protocols::xdg::foreign::zv2::client::zxdg_importer_v2::ZxdgImporterV2;

/// Why a parent could not be set (logged; the dialog then opens on its own, centred).
#[derive(Debug, PartialEq, Eq)]
pub enum NoParent {
    NotWayland,
    NoImporter,
    /// The compositor did not know the handle (the app's window is gone, or the handle is stale).
    Unknown,
}

pub struct Imported {
    conn: Connection,
    importer: ZxdgImporterV2,
    imported: ZxdgImportedV2,
    // the proxies' queue goes after them (libwayland warns about a queue destroyed with proxies on it)
    _queue: EventQueue<State>,
}

impl Drop for Imported {
    fn drop(&mut self) {
        self.imported.destroy();
        self.importer.destroy();
        let _ = self.conn.flush();
    }
}

#[derive(Default)]
pub struct State {
    gone: bool,
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &WlRegistry, _: wayland_client::protocol::wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ZxdgImporterV2, ()> for State {
    fn event(_: &mut Self, _: &ZxdgImporterV2, _: <ZxdgImporterV2 as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ZxdgImportedV2, ()> for State {
    fn event(state: &mut Self, _: &ZxdgImportedV2, event: zxdg_imported_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let zxdg_imported_v2::Event::Destroyed = event {
            state.gone = true;
        }
    }
}

/// Make `window` a child of the toplevel exported as `handle`.
pub fn attach(window: &dyn iced::window::Window, handle: &str) -> Result<Imported, NoParent> {
    let Some(RawDisplayHandle::Wayland(d)) = window.display_handle().ok().map(|h| h.as_raw()) else { return Err(NoParent::NotWayland) };
    let Some(RawWindowHandle::Wayland(h)) = window.window_handle().ok().map(|h| h.as_raw()) else { return Err(NoParent::NotWayland) };
    // SAFETY: winit's display outlives the window, and the window outlives this call; a foreign display is never closed
    // by us. The surface pointer is winit's wl_surface of this window.
    let backend = unsafe { wayland_backend::client::Backend::from_foreign_display(d.display.as_ptr().cast()) };
    let conn = Connection::from_backend(backend);
    let (globals, mut queue) = registry_queue_init::<State>(&conn).map_err(|_| NoParent::NoImporter)?;
    let qh = queue.handle();
    let sid = unsafe { wayland_backend::client::ObjectId::from_ptr(WlSurface::interface(), h.surface.as_ptr().cast()) }.map_err(|_| NoParent::NotWayland)?;
    let surface = WlSurface::from_id(&conn, sid).map_err(|_| NoParent::NotWayland)?;
    let importer: ZxdgImporterV2 = globals.bind(&qh, 1..=1, ()).map_err(|_| NoParent::NoImporter)?;
    let imported = importer.import_toplevel(handle.to_string(), &qh, ());
    imported.set_parent_of(&surface);
    let mut state = State::default();
    // a stale handle answers `destroyed` right away
    let _ = queue.roundtrip(&mut state);
    let gone = state.gone;
    let out = Imported { conn, importer, imported, _queue: queue };
    if gone {
        return Err(NoParent::Unknown);
    }
    Ok(out)
}
