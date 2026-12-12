//! TEMPORARY placeholder dialog: NOT the Minice file chooser. The real dialog is still being designed by the owner;
//! this exists only so the portal round trip can be tested (a path field, the folder's entries, a filter list,
//! Cancel / accept). Plain iced widgets, no glass, no overwrite prompt. `install.sh --file-dialogs` refuses to install
//! while this is the dialog (`IS_PLACEHOLDER`), so it never reaches a real desktop.
//!
//! The replacement keeps `run(req) -> ChooserResult` (see `chooser.rs` for the process protocol) and should cover what
//! the request carries: mode (open / open several / choose folder / save / save several), title, accept label,
//! filters + current filter, choices (combo boxes and check boxes), start folder and suggested name, parent.
use super::foreign;
use super::request::{ChooserRequest, Mode};
use super::response::{ChooserResult, Chosen};
use iced::widget::{button, column, container, pick_list, row, scrollable, text, text_input};
use iced::{keyboard, window, Element, Event, Length, Size, Subscription, Task};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

/// The dialog is the placeholder (checked by `minice-files --chooser-ui-kind` and install.sh).
pub const IS_PLACEHOLDER: bool = true;

static ANSWER: OnceLock<ChooserResult> = OnceLock::new();

/// Show the dialog for `req` and return what the user did (Cancelled when the window was closed).
pub fn run(req: ChooserRequest) -> ChooserResult {
    let title = format!("[placeholder] {}", if req.title.is_empty() { default_title(&req.mode) } else { req.title.clone() });
    let boot = Mutex::new(Some(req));
    let r = iced::application(move || Dialog::boot(boot.lock().unwrap().take().expect("boot once")), Dialog::update, Dialog::view)
        .title(move |_: &Dialog| title.clone())
        .subscription(Dialog::subscription)
        .window(window::Settings {
            size: Size::new(900.0, 600.0),
            platform_specific: window::settings::PlatformSpecific { application_id: "org.minice.FileChooser".into(), ..Default::default() },
            ..Default::default()
        })
        .run();
    match (ANSWER.get(), r) {
        (Some(a), _) => a.clone(),
        (None, Ok(())) => ChooserResult::Cancelled,
        (None, Err(e)) => ChooserResult::Failed(format!("the dialog window failed: {e}")),
    }
}

fn default_title(mode: &Mode) -> String {
    match mode {
        Mode::Open { directory: true, .. } => "Choose Folder",
        Mode::Open { multiple: true, .. } => "Open Files",
        Mode::Open { .. } => "Open File",
        Mode::Save { .. } => "Save File",
        Mode::SaveFiles { .. } => "Save Files",
    }
    .into()
}

#[derive(Clone)]
struct Parent(#[allow(dead_code)] Arc<foreign::Imported>);

impl std::fmt::Debug for Parent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Parent")
    }
}

#[derive(Debug, Clone)]
enum Msg {
    Field(String),
    Entry(String, bool),
    Up,
    Filter(FilterItem),
    Accept,
    Cancel,
    Parent(Option<Parent>),
}

#[derive(Debug, Clone, PartialEq)]
struct FilterItem(usize, String);

impl std::fmt::Display for FilterItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}

struct Dialog {
    req: ChooserRequest,
    dir: PathBuf,
    field: String,
    filter: Option<usize>,
    entries: Vec<(String, bool)>,
    _parent: Option<Parent>,
}

impl Dialog {
    fn boot(req: ChooserRequest) -> (Dialog, Task<Msg>) {
        let field = match &req.mode {
            Mode::Save { name, .. } => name.clone(),
            _ => String::new(),
        };
        let mut d = Dialog { dir: req.start_folder.clone(), filter: req.current_filter, field, entries: Vec::new(), req, _parent: None };
        d.list();
        let task = match d.req.parent.clone() {
            super::request::Parent::Wayland(handle) => window::latest().and_then(move |id| {
                let handle = handle.clone();
                window::run(id, move |w| match foreign::attach(w, &handle) {
                    Ok(i) => Some(Parent(Arc::new(i))),
                    Err(e) => {
                        eprintln!("minice file chooser: no parent window ({e:?})");
                        None
                    }
                })
            }),
            _ => Task::none(),
        };
        (d, Task::batch([task.map(Msg::Parent), iced::widget::operation::focus("field")]))
    }

    fn list(&mut self) {
        let mut e: Vec<(String, bool)> = std::fs::read_dir(&self.dir)
            .map(|rd| rd.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.path().is_dir())).filter(|(n, _)| !n.starts_with('.')).collect())
            .unwrap_or_default();
        let filter = self.filter.and_then(|i| self.req.filters.get(i));
        let dirs_only = matches!(self.req.mode, Mode::Open { directory: true, .. } | Mode::SaveFiles { .. });
        e.retain(|(n, is_dir)| *is_dir || (!dirs_only && filter.is_none_or(|f| f.matches(n, None) || f.patterns.iter().all(|p| matches!(p, super::request::Pattern::Mime(_))))));
        e.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
        self.entries = e;
    }

    fn finish(&self, r: ChooserResult) -> Task<Msg> {
        let _ = ANSWER.set(r);
        iced::exit()
    }

    fn picked(&self) -> Vec<PathBuf> {
        let parts: Vec<&str> = self.field.split(';').map(str::trim).filter(|s| !s.is_empty()).collect();
        if parts.is_empty() {
            // nothing typed: a folder dialog takes the folder it shows
            return match self.req.mode {
                Mode::Open { directory: true, .. } | Mode::SaveFiles { .. } => vec![self.dir.clone()],
                _ => Vec::new(),
            };
        }
        parts.iter().map(|p| self.dir.join(p)).collect()
    }

    fn update(&mut self, m: Msg) -> Task<Msg> {
        match m {
            Msg::Field(s) => self.field = s,
            Msg::Entry(name, true) => {
                self.dir.push(name);
                self.field.clear();
                self.list();
            }
            Msg::Entry(name, false) => self.field = name,
            Msg::Up => {
                if self.dir.pop() {
                    self.list();
                }
            }
            Msg::Filter(FilterItem(i, _)) => {
                self.filter = Some(i);
                self.list();
            }
            Msg::Parent(p) => self._parent = p,
            Msg::Cancel => return self.finish(ChooserResult::Cancelled),
            Msg::Accept => {
                let paths = self.picked();
                if paths.is_empty() {
                    return Task::none();
                }
                let choices = self.req.choices.iter().map(|c| (c.id.clone(), c.selected.clone())).collect();
                return self.finish(ChooserResult::Chosen(Chosen { paths, choices, filter: self.filter }));
            }
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Msg> {
        let accept = self.req.accept_label.clone().map(|l| l.replace('_', "")).unwrap_or_else(|| {
            match self.req.mode {
                Mode::Open { directory: true, .. } | Mode::SaveFiles { .. } => "Choose",
                Mode::Open { .. } => "Open",
                Mode::Save { .. } => "Save",
            }
            .into()
        });
        let items = column(self.entries.iter().map(|(n, d)| {
            let label = if *d { format!("{n}/") } else { n.clone() };
            button(text(label)).width(Length::Fill).style(button::text).on_press(Msg::Entry(n.clone(), *d)).into()
        }));
        let filters: Vec<FilterItem> = self.req.filters.iter().enumerate().map(|(i, f)| FilterItem(i, f.name.clone())).collect();
        let current = self.filter.and_then(|i| filters.get(i).cloned());
        let mut bottom = row![text_input("name or path (several: a; b)", &self.field).id("field").on_input(Msg::Field).on_submit(Msg::Accept)].spacing(8);
        if !filters.is_empty() {
            bottom = bottom.push(pick_list(filters, current, Msg::Filter));
        }
        bottom = bottom.push(button(text("Cancel")).on_press(Msg::Cancel)).push(button(text(accept)).on_press(Msg::Accept));
        container(
            column![
                text("TEMPORARY PLACEHOLDER - the Minice file chooser is not designed yet").size(13),
                row![button(text("Up")).on_press(Msg::Up), text(self.dir.display().to_string())].spacing(8),
                scrollable(items).height(Length::Fill),
                bottom,
            ]
            .spacing(8),
        )
        .padding(12)
        .into()
    }

    fn subscription(&self) -> Subscription<Msg> {
        iced::event::listen_with(|e, _, _| match e {
            Event::Keyboard(keyboard::Event::KeyPressed { key: keyboard::Key::Named(keyboard::key::Named::Escape), .. }) => Some(Msg::Cancel),
            _ => None,
        })
    }
}
