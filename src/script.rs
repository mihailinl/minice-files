//! Scripted runs for screenshots and measurements (`--script FILE`, one command per line): `cd DIR`, `view list`,
//! `select NAME...`, `context X Y`, `info`, `tab`, `zoom Z`, `search TEXT`, `rename`, `copyjob DST SRC...`,
//! `pause [off]`, `key K`, `shot NAME` (the window's own pixels), `wait MS`, `quit`, `context-bg X Y`,
//! `place-menu NAME X Y`, `tab-menu I X Y`, `props`, `place-props NAME`, `place-click NAME`, `pass TEXT`,
//! `pass-show [off]`, `pass-submit`, `chooser-name TEXT`, `chooser-accept`, `open NAME` (a double-click),
//! `launch-reply run|open|cancel`, `key escape|down|right|end|pagedown|delete|shift-delete|CHAR`, `location`, `location-text TEXT`, `location-enter`, ...
use crate::app::{spawn_io, App, ContextMenu, Drag, MenuTarget, Message};
use crate::location::LocMsg;
use crate::ops::jobs::JobKind;
use crate::ops::Choice;
use crate::ui::file_view::Mode;
use iced::keyboard::{key::Named, Key, Modifiers};
use iced::{window, Point, Size, Task};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

impl App {
    pub(crate) fn script_step(&mut self) -> Task<Message> {
        let Some(line) = self.script.pop_front() else { return Task::none() };
        let words = split_quoted(&line);
        let cmd = words.first().map(String::as_str).unwrap_or("");
        let arg: Vec<&str> = words.iter().skip(1).map(String::as_str).collect();
        let next = |ms: u64| delay(ms, Message::Script);
        eprintln!("minice-files: script: {line}");
        match cmd {
            "wait" => return next(arg.first().and_then(|a| a.parse().ok()).unwrap_or(300)),
            "shot" => {
                let name = arg.first().unwrap_or(&"shot").to_string();
                if let Some(id) = self.window {
                    return Task::batch([window::screenshot(id).map(move |s| Message::Shot(name.clone(), s)), next(150)]);
                }
            }
            "cd" => {
                let p = PathBuf::from(arg.join(" "));
                self.open_dir(p, true);
            }
            "view" => self.mode = if arg.first() == Some(&"list") { Mode::List } else { Mode::Grid },
            "select" => {
                for a in arg {
                    if let Some(i) = self.listing.index_of_name(a) {
                        self.listing.selected.insert(i);
                        self.listing.cursor = Some(i);
                        self.reveal_idx(i);
                    }
                }
            }
            "open" => {
                // open NAME: a double-click on it (a folder opens, a file opens or runs, or asks first)
                if let Some(i) = self.listing.index_of_name(&arg.join(" ")) {
                    self.open_idx(i);
                }
                return next(400);
            }
            "launch-reply" => {
                use crate::opener::Reply;
                let r = match arg.first().copied() {
                    Some("run") => Reply::Run,
                    Some("open") => Reply::Open,
                    _ => Reply::Cancel,
                };
                return Task::batch([self.update(Message::LaunchReply(r)), next(300)]);
            }
            "selectn" => {
                let n: usize = arg.first().and_then(|a| a.parse().ok()).unwrap_or(1);
                self.listing.selected = self.listing.order.iter().take(n).copied().collect();
            }
            "drop" => {
                // drop <dst>  <src...>: a Drop job like a mouse drop
                if let Some((dst, srcs)) = arg.split_first() {
                    let srcs: Vec<PathBuf> = srcs.iter().map(PathBuf::from).collect();
                    self.start_job(JobKind::Drop { srcs, dst: PathBuf::from(dst) });
                }
            }
            "copyjob" => {
                // copyjob <dst> <src...>: an explicit copy (a drop on the same filesystem would move)
                if let Some((dst, srcs)) = arg.split_first() {
                    let srcs: Vec<PathBuf> = srcs.iter().map(PathBuf::from).collect();
                    self.start_job(JobKind::Copy { srcs, dst: PathBuf::from(dst) });
                }
            }
            "copydir" => {
                // copydir <dst> <srcdir>: copy every entry of srcdir (listed on a worker), like a big drop
                if let (Some(dst), Some(src)) = (arg.first(), arg.get(1)) {
                    let (dst, src) = (PathBuf::from(dst), PathBuf::from(src));
                    spawn_io(&self.tx, move || std::fs::read_dir(&src).map(|r| r.flatten().map(|e| e.path()).collect::<Vec<_>>()).unwrap_or_default(), move |srcs| Message::StartJob(Arc::new(JobKind::Copy { srcs, dst })));
                }
            }
            "pss" => {
                let label = arg.first().unwrap_or(&"").to_string();
                std::thread::spawn(move || {
                    let s = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
                    let kb = |k: &str| s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).unwrap_or("?").to_string();
                    eprintln!("minice-files trace: pss {label}: Pss {} kB, Rss {} kB, Anon {} kB", kb("Pss:"), kb("Rss:"), kb("Pss_Anon:"));
                });
            }
            "info" => return Task::batch([self.update(Message::ToggleInfo), next(400)]),
            "tab" => return Task::batch([self.update(Message::NewTab), next(300)]),
            "zoom" => self.zoom = arg.first().and_then(|a| a.parse().ok()).unwrap_or(0.5),
            "winsize" => {
                // winsize WxH: resize the window (narrow/wide shots)
                if let (Some(id), Some((w, h))) = (self.window, arg.first().and_then(|a| a.split_once('x'))) {
                    if let (Ok(w), Ok(h)) = (w.parse(), h.parse()) {
                        return Task::batch([window::resize(id, Size::new(w, h)), next(600)]);
                    }
                }
            }
            "answer" => {
                let c = match arg.first().copied() {
                    Some("replace") => Choice::Replace,
                    Some("keep") => Choice::KeepBoth,
                    Some("skip") => Choice::Skip,
                    _ => Choice::Cancel,
                };
                if arg.get(1) == Some(&"all") {
                    self.apply_all = true;
                }
                return Task::batch([self.update(Message::Answer(c)), next(250)]);
            }
            "context" => {
                let on_dir = self.listing.selected.iter().next().map(|&i| self.listing.entry(i).is_dir()).unwrap_or(false);
                self.context = Some(ContextMenu { at: point(&arg, 0), target: MenuTarget::Items { on_dir }, opened: Instant::now() })
            }
            // `context-bg X Y`: the empty-space menu; `place-menu NAME X Y`: a sidebar row's; `tab-menu I X Y`
            "context-bg" => self.context = Some(ContextMenu { at: point(&arg, 0), target: MenuTarget::Background, opened: Instant::now() }),
            "place-menu" => {
                if let Some(p) = self.place_named(arg.first().copied().unwrap_or("")) {
                    self.context = Some(ContextMenu { at: point(&arg, 1), target: MenuTarget::Place(p), opened: Instant::now() });
                }
            }
            "tab-menu" => {
                let i = arg.first().and_then(|a| a.parse().ok()).unwrap_or(0);
                self.context = Some(ContextMenu { at: point(&arg, 1), target: MenuTarget::Tab(i), opened: Instant::now() });
            }
            // `props`: Properties of the selection; `place-props NAME`: of a sidebar row (a disk)
            "place-click" => {
                // a left click on a sidebar row: a disk that is not mounted mounts, a locked one asks its passphrase
                if let Some(p) = self.place_named(arg.first().copied().unwrap_or("")) {
                    let m = if p.needs_mount() { Message::OpenVolume(Box::new(p)) } else { Message::Navigate(p.path) };
                    return Task::batch([self.update(m), next(300)]);
                }
            }
            // the passphrase dialog: type into it, show / hide it, submit (only ever against a fake UDisks2)
            "pass" => return Task::batch([self.update(Message::Unlock(crate::app::UnlockMsg::Input(crate::udisks::Secret::new(arg.join(" "))))), next(100)]),
            "pass-show" => return Task::batch([self.update(Message::Unlock(crate::app::UnlockMsg::Show(arg.first() != Some(&"off")))), next(100)]),
            "pass-submit" => return Task::batch([self.update(Message::Unlock(crate::app::UnlockMsg::Submit)), next(600)]),
            "props" => return Task::batch([self.menu_action(crate::app::MenuAction::Properties), next(300)]),
            "place-props" => {
                if let Some(p) = self.place_named(arg.first().copied().unwrap_or("")) {
                    return Task::batch([self.menu_action_on(crate::app::MenuAction::Properties, Some(MenuTarget::Place(p))), next(300)]);
                }
            }
            "pause" => {
                if let Some(j) = self.jobs.first() {
                    j.pause.store(arg.first() != Some(&"off"), std::sync::atomic::Ordering::Relaxed);
                }
            }
            "close-menus" => self.close_menus(),
            "hover-drag" => {
                // hover-drag x y: show an internal drag preview at (x, y)
                let paths = self.listing.selected_paths();
                let idxs = self.listing.selected.clone();
                let lead = idxs.iter().next().map(|&i| (self.listing.entry(i).is_dir(), self.listing.entry(i).kind, self.listing.entry(i).name.to_string()));
                let p = Point::new(arg.first().and_then(|a| a.parse().ok()).unwrap_or(400.0), arg.get(1).and_then(|a| a.parse().ok()).unwrap_or(300.0));
                self.drag = Some(Drag { paths, idxs, pos: p, copy: false, lead, external: false });
            }
            "end-drag" => self.drag = None,
            "rename" => {
                if let Some(&i) = self.listing.selected.iter().next() {
                    return Task::batch([self.start_rename(i), next(300)]);
                }
            }
            "search" => {
                self.search = arg.join(" ");
                self.listing.set_filter(&self.search);
            }
            "key" => {
                let k = arg.first().copied().unwrap_or("");
                let (mods, key) = match k {
                    "escape" => (Modifiers::empty(), Key::Named(Named::Escape)),
                    "down" => (Modifiers::empty(), Key::Named(Named::ArrowDown)),
                    "right" => (Modifiers::empty(), Key::Named(Named::ArrowRight)),
                    "end" => (Modifiers::empty(), Key::Named(Named::End)),
                    "pagedown" => (Modifiers::empty(), Key::Named(Named::PageDown)),
                    "delete" => (Modifiers::empty(), Key::Named(Named::Delete)),
                    "shift-delete" => (Modifiers::SHIFT, Key::Named(Named::Delete)),
                    _ => (Modifiers::empty(), Key::Character(k.into())),
                };
                let t = self.on_key(key, mods, None);
                return Task::batch([t, next(200)]);
            }
            // the location bar's field: open it (Ctrl+L), type into it, press Enter (`crate::location`)
            "location" => return Task::batch([self.update(Message::Location(LocMsg::Open)), next(200)]),
            "location-text" => return Task::batch([self.update(Message::Location(LocMsg::Input(arg.join(" ")))), next(100)]),
            "location-enter" => return Task::batch([self.update(Message::Location(LocMsg::Submit)), next(400)]),
            "quit" => return iced::exit(),
            // the file chooser: type into the name field, press the accept button
            "chooser-name" => return Task::batch([self.update(Message::Chooser(crate::portal::dialog::update::Msg::Name(arg.join(" ")))), next(100)]),
            "chooser-accept" => return Task::batch([self.update(Message::Chooser(crate::portal::dialog::update::Msg::Accept)), next(300)]),
            _ => eprintln!("minice-files: unknown script command {cmd}"),
        }
        next(250)
    }
}


/// Split a script line on spaces, keeping "double quoted" words together.
pub(crate) fn split_quoted(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut q = false;
    for c in s.chars() {
        match c {
            '"' => q = !q,
            ' ' | '\t' if !q => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn delay(ms: u64, m: Message) -> Task<Message> {
    Task::perform(
        async move {
            let (tx, rx) = iced::futures::channel::oneshot::channel();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(ms));
                let _ = tx.send(());
            });
            let _ = rx.await;
        },
        move |_| m.clone(),
    )
}

/// `arg[i]`, `arg[i + 1]` as a point (the menu's position), default (500, 300).
fn point(arg: &[&str], i: usize) -> Point {
    Point::new(arg.get(i).and_then(|a| a.parse().ok()).unwrap_or(500.0), arg.get(i + 1).and_then(|a| a.parse().ok()).unwrap_or(300.0))
}
