//! The D-Bus side: `org.freedesktop.impl.portal.FileChooser` at `/org/freedesktop/portal/desktop` under the name
//! `org.freedesktop.impl.portal.desktop.minice`, which xdg-desktop-portal calls when `portals.conf` picks `minice` for
//! file choosers. Each call registers an `org.freedesktop.impl.portal.Request` at the handle the frontend gave (its
//! `Close` dismisses the dialog), asks the `Chooser`, and answers with the response code and results.
use super::chooser::Chooser;
use super::memory::Memory;
use super::request::{parse, Method, Options};
use super::response::{self, Results};
use iced::futures::channel::oneshot;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use zbus::object_server::ObjectServer;
use zbus::zvariant::OwnedObjectPath;

pub const BUS_NAME: &str = "org.freedesktop.impl.portal.desktop.minice";
pub const OBJECT: &str = "/org/freedesktop/portal/desktop";

pub struct FileChooser {
    chooser: Arc<dyn Chooser>,
    memory: Arc<Memory>,
    home: PathBuf,
}

impl FileChooser {
    pub fn new(chooser: Arc<dyn Chooser>, memory: Arc<Memory>, home: PathBuf) -> FileChooser {
        FileChooser { chooser, memory, home }
    }

    #[allow(clippy::too_many_arguments)]
    async fn call(&self, server: &ObjectServer, method: Method, handle: OwnedObjectPath, app_id: String, parent_window: String, title: String, options: Options) -> (u32, Results) {
        let t0 = std::time::Instant::now();
        let req = parse(method, &app_id, &parent_window, &title, &options, self.memory.folder(&app_id), &self.home, |p| p.is_dir());
        let (close, closed) = oneshot::channel();
        let registered = server.at(&handle, Request { close: Mutex::new(Some(close)) }).await.unwrap_or(false);
        let result = self.chooser.choose(req.clone(), closed).await;
        if registered {
            let _ = server.remove::<Request, _>(&handle).await;
        }
        if let Some(folder) = response::folder_to_remember(&req, &result) {
            self.memory.remember(&app_id, &folder);
        }
        let (code, results) = response::build(&req, &result);
        // one line per request, no paths or names (they are the user's)
        let why = match &result {
            response::ChooserResult::Failed(e) => format!(" ({e})"),
            _ => String::new(),
        };
        let parent = match req.parent {
            super::request::Parent::None => "none",
            super::request::Parent::Wayland(_) => "wayland",
            super::request::Parent::X11(_) => "x11",
        };
        eprintln!("minice file chooser: {method:?} for {app_id:?} (parent {parent}) -> {code}{why}, {} uri(s), {} ms", uri_count(&results), t0.elapsed().as_millis());
        (code, results)
    }
}

fn uri_count(r: &Results) -> usize {
    r.get("uris").and_then(|v| v.try_clone().ok()).and_then(|v| Vec::<String>::try_from(v).ok()).map_or(0, |u| u.len())
}

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl FileChooser {
    async fn open_file(&self, #[zbus(object_server)] server: &ObjectServer, handle: OwnedObjectPath, app_id: String, parent_window: String, title: String, options: Options) -> (u32, Results) {
        self.call(server, Method::OpenFile, handle, app_id, parent_window, title, options).await
    }

    async fn save_file(&self, #[zbus(object_server)] server: &ObjectServer, handle: OwnedObjectPath, app_id: String, parent_window: String, title: String, options: Options) -> (u32, Results) {
        self.call(server, Method::SaveFile, handle, app_id, parent_window, title, options).await
    }

    async fn save_files(&self, #[zbus(object_server)] server: &ObjectServer, handle: OwnedObjectPath, app_id: String, parent_window: String, title: String, options: Options) -> (u32, Results) {
        self.call(server, Method::SaveFiles, handle, app_id, parent_window, title, options).await
    }
}

/// The request object of one open dialog.
struct Request {
    close: Mutex<Option<oneshot::Sender<()>>>,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl Request {
    fn close(&self) {
        if let Some(tx) = self.close.lock().ok().and_then(|mut c| c.take()) {
            let _ = tx.send(());
        }
    }
}

/// Serve on `builder`'s bus (the session bus, or a test bus), owning `BUS_NAME`.
pub fn serve(builder: zbus::blocking::connection::Builder<'_>, chooser: Arc<dyn Chooser>, memory: Arc<Memory>, home: PathBuf) -> zbus::Result<zbus::blocking::Connection> {
    builder.serve_at(OBJECT, FileChooser::new(chooser, memory, home))?.name(BUS_NAME)?.build()
}

#[cfg(test)]
mod tests {
    //! The service on a private dbus-daemon, called like xdg-desktop-portal calls it, with a fake dialog.
    use super::super::chooser::{BoxFuture, Cancel};
    use super::super::request::{ChooserRequest, Mode};
    use super::super::response::{ChooserResult, Chosen};
    use super::*;
    use crate::ops::testutil::tempdir;
    use crate::testbus::Daemon;
    use std::collections::HashMap;
    use zbus::zvariant::{OwnedValue, Value};

    type Answer = Box<dyn Fn(ChooserRequest, Cancel) -> BoxFuture<ChooserResult> + Send + Sync>;
    struct Fake(Answer, Mutex<Vec<ChooserRequest>>);

    impl Chooser for Fake {
        fn choose(&self, req: ChooserRequest, cancel: Cancel) -> BoxFuture<ChooserResult> {
            self.1.lock().unwrap().push(req.clone());
            (self.0)(req, cancel)
        }
    }

    /// Picks `<start folder>/<name>` (the suggested name for Save, "picked.txt" otherwise).
    fn picks() -> Answer {
        Box::new(|req, _| {
            let name = match &req.mode {
                Mode::Save { name, .. } => name.clone(),
                Mode::SaveFiles { .. } => String::new(),
                _ => "picked.txt".into(),
            };
            let p = if name.is_empty() { req.start_folder.clone() } else { req.start_folder.join(name) };
            Box::pin(async move { ChooserResult::Chosen(Chosen { paths: vec![p], ..Default::default() }) })
        })
    }

    /// Waits for Close.
    fn waits() -> Answer {
        Box::new(|_, cancel| {
            Box::pin(async move {
                let _ = cancel.await;
                ChooserResult::Cancelled
            })
        })
    }

    struct Bus {
        _daemon: Daemon,
        _service: zbus::blocking::Connection,
        client: zbus::blocking::Connection,
        fake: Arc<Fake>,
        dir: PathBuf,
    }

    fn bus(tag: &str, answer: Answer) -> Bus {
        let dir = tempdir(tag);
        let daemon = Daemon::start(dir.join("bus"));
        let fake = Arc::new(Fake(answer, Mutex::new(Vec::new())));
        let memory = Arc::new(Memory::at(dir.join("state/file-chooser.json")));
        std::fs::create_dir_all(dir.join("home/Docs")).unwrap();
        let builder = zbus::blocking::connection::Builder::address(daemon.address.as_str()).unwrap();
        let service = serve(builder, fake.clone(), memory, dir.join("home")).unwrap();
        let client = zbus::blocking::connection::Builder::address(daemon.address.as_str()).unwrap().build().unwrap();
        Bus { _daemon: daemon, _service: service, client, fake, dir }
    }

    fn call(client: &zbus::blocking::Connection, method: &str, handle: &str, app: &str, options: HashMap<&str, Value<'_>>) -> (u32, HashMap<String, OwnedValue>) {
        let path = zbus::zvariant::ObjectPath::try_from(handle).unwrap();
        let reply = client.call_method(Some(BUS_NAME), OBJECT, Some("org.freedesktop.impl.portal.FileChooser"), method, &(path, app, "", "Title", options)).unwrap();
        reply.body().deserialize().unwrap()
    }

    fn uris(r: &HashMap<String, OwnedValue>) -> Vec<String> {
        Vec::<String>::try_from(r["uris"].try_clone().unwrap()).unwrap()
    }

    #[test]
    fn open_save_and_save_files_over_dbus() {
        let b = bus("portal-calls", picks());
        let docs = format!("{}/home/Docs\0", b.dir.display());
        let opts = HashMap::from([("current_folder", Value::from(docs.as_bytes().to_vec())), ("multiple", Value::from(true))]);
        let (code, res) = call(&b.client, "OpenFile", "/org/freedesktop/portal/desktop/request/1_1/t1", "org.example.A", opts);
        assert_eq!(code, 0);
        assert_eq!(uris(&res), vec![format!("file://{}/home/Docs/picked.txt", b.dir.display())]);
        let seen = b.fake.1.lock().unwrap().last().cloned().unwrap();
        assert_eq!(seen.mode, Mode::Open { multiple: true, directory: false });
        assert_eq!((seen.app_id.as_str(), seen.title.as_str()), ("org.example.A", "Title"));

        let opts = HashMap::from([("current_name", Value::from("report 1.pdf"))]);
        let (code, res) = call(&b.client, "SaveFile", "/org/freedesktop/portal/desktop/request/1_1/t2", "org.example.B", opts);
        assert_eq!(code, 0);
        assert_eq!(uris(&res), vec![format!("file://{}/home/report%201.pdf", b.dir.display())]);

        let files = Value::from(vec![b"a.txt\0".to_vec(), b"b.txt\0".to_vec()]);
        let (code, res) = call(&b.client, "SaveFiles", "/org/freedesktop/portal/desktop/request/1_1/t3", "org.example.B", HashMap::from([("files", files)]));
        assert_eq!(code, 0);
        assert_eq!(uris(&res), vec![format!("file://{}/home/a.txt", b.dir.display()), format!("file://{}/home/b.txt", b.dir.display())]);
    }

    #[test]
    fn each_app_starts_where_it_last_chose() {
        let b = bus("portal-memory", picks());
        let docs = format!("{}/home/Docs\0", b.dir.display());
        call(&b.client, "OpenFile", "/r/1", "org.example.A", HashMap::from([("current_folder", Value::from(docs.as_bytes().to_vec()))]));
        call(&b.client, "OpenFile", "/r/2", "org.example.A", HashMap::new());
        call(&b.client, "OpenFile", "/r/3", "org.example.Other", HashMap::new());
        let seen: Vec<PathBuf> = b.fake.1.lock().unwrap().iter().map(|r| r.start_folder.clone()).collect();
        assert_eq!(seen, vec![b.dir.join("home/Docs"), b.dir.join("home/Docs"), b.dir.join("home")]);
    }

    #[test]
    fn close_dismisses_the_dialog_and_calls_run_side_by_side() {
        let b = bus("portal-close", waits());
        let addr = b._daemon.address.clone();
        // two dialogs open at once, each waiting
        let pending: Vec<_> = (1..=2)
            .map(|i| {
                let client = zbus::blocking::connection::Builder::address(addr.as_str()).unwrap().build().unwrap();
                std::thread::spawn(move || call(&client, "OpenFile", &format!("/org/freedesktop/portal/desktop/request/1_9/w{i}"), "app", HashMap::new()))
            })
            .collect();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while b.fake.1.lock().unwrap().len() < 2 {
            assert!(std::time::Instant::now() < deadline, "both requests reach the chooser");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        for i in 1..=2 {
            b.client.call_method(Some(BUS_NAME), format!("/org/freedesktop/portal/desktop/request/1_9/w{i}").as_str(), Some("org.freedesktop.impl.portal.Request"), "Close", &()).unwrap();
        }
        for p in pending {
            let (code, res) = p.join().unwrap();
            assert_eq!((code, res.len()), (1, 0), "closed = cancelled, no results");
        }
        // the request object is gone with its dialog
        assert!(b.client.call_method(Some(BUS_NAME), "/org/freedesktop/portal/desktop/request/1_9/w1", Some("org.freedesktop.impl.portal.Request"), "Close", &()).is_err());
    }
}
