//! The chooser inside Files' `App`: which of Files' messages it takes, changes or refuses (a dialog copies, moves,
//! deletes, renames nothing and opens no tabs or menus), and its own messages (`Msg`).
use super::{accept, allowed, Action, ChooserUi, Selection, Variant, ANSWER};
use crate::app::{App, MenuAction, Message};
use crate::portal::response::ChooserResult;
use crate::ui::file_view::ViewEvent;
use iced::keyboard::key::Named;
use iced::keyboard::Key;
use iced::Task;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// The name field's widget id.
pub const NAME_ID: &str = "chooser-name";

#[derive(Debug, Clone)]
pub enum Msg {
    Name(String),
    Accept,
    Cancel,
    /// Escape, from any widget (a focused field takes the key event)
    Escape,
    Filter(usize),
    Choice(usize, String),
    /// the Replace sheet's answer
    Replace(bool),
    /// a chip's ×: unselect that file
    Unpick(PathBuf),
    NewFolder,
    Counts(u64, Arc<HashMap<u32, u32>>),
}

impl App {
    pub fn chooser_ui(&self) -> Option<&ChooserUi> {
        self.chooser.as_deref()
    }

    /// An item this chooser cannot take (Files' type-to-select skips it).
    pub(crate) fn chooser_disabled(&self, idx: u32) -> bool {
        self.chooser.as_ref().is_some_and(|c| c.disabled.contains(&idx))
    }

    /// Boot work for a chooser window: the preview panel only where the variant has one, list view, the name field
    /// focused with its stem selected.
    pub(crate) fn chooser_boot(&mut self) -> Task<Message> {
        let Some(ui) = self.chooser.as_ref() else { return Task::none() };
        self.info_open = ui.variant.has_preview();
        self.mode = crate::ui::file_view::Mode::List;
        let Some(ui) = self.chooser.as_ref() else { return Task::none() };
        if ui.variant == Variant::Save {
            let end = super::stem_end(&ui.name);
            return Task::batch([iced::widget::operation::focus(NAME_ID), iced::widget::operation::select_range(NAME_ID, 0, end)]);
        }
        Task::none()
    }

    /// What the Recent place lists for this request: the files it can take under the filter that is on (Open), or the
    /// folders recent files are in (Save and the folder variants: a place to save into, or the folder to pick).
    pub(crate) fn recent_want(&self) -> crate::recent::Want {
        use crate::recent::Want;
        match self.chooser.as_ref() {
            Some(ui) if ui.variant.picks_folder() || ui.variant == Variant::Save => Want::Folders,
            Some(ui) => {
                let v = ui.variant;
                let filter = ui.filter.and_then(|i| ui.req.filters.get(i)).cloned();
                Want::Files(Box::new(move |name| allowed(v, filter.as_ref(), name, false)))
            }
            None => Want::Files(Box::new(|_| true)),
        }
    }

    /// The selection as the footer sees it: the files it can take, or the one folder selected.
    pub fn chooser_selection(&self) -> Selection {
        let Some(ui) = self.chooser.as_ref() else { return Selection::default() };
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        // in the list's order, so chips and answers follow what the user sees
        for &idx in &self.listing.order {
            if !self.listing.selected.contains(&idx) || ui.disabled.contains(&idx) {
                continue;
            }
            if self.listing.entry(idx).is_dir() {
                dirs.push(self.listing.path_of(idx));
            } else {
                files.push(self.listing.path_of(idx));
            }
        }
        let folder = (dirs.len() == 1 && files.is_empty()).then(|| dirs.remove(0));
        Selection { files, folder }
    }

    fn chooser_finish(&mut self, r: ChooserResult) -> Task<Message> {
        if let Some(ui) = self.chooser.as_ref() {
            // the files opened or saved go to the desktop's recent files, as GTK's dialog does (not a folder picked)
            if let (ChooserResult::Chosen(c), false) = (&r, ui.variant.picks_folder()) {
                if let Err(e) = crate::recent::record(&c.paths) {
                    eprintln!("minice file chooser: recent files not updated ({e})");
                }
            }
            let _ = ANSWER.set(ui.finish(r));
        }
        iced::exit()
    }

    fn chooser_act(&mut self, a: Action) -> Task<Message> {
        match a {
            Action::Nothing => Task::none(),
            Action::Navigate(p) => {
                self.open_dir(p, true);
                Task::none()
            }
            Action::AskReplace(p) => {
                if let Some(ui) = self.chooser.as_mut() {
                    ui.replace = Some(p);
                }
                Task::none()
            }
            Action::Finish(r) => self.chooser_finish(r),
        }
    }

    fn chooser_accept(&mut self) -> Task<Message> {
        let Some(ui) = self.chooser.as_ref() else { return Task::none() };
        // Enter on the Replace sheet presses its filled button (the user already chose this name once)
        if ui.replace.is_some() {
            return self.chooser_msg(Msg::Replace(true));
        }
        let sel = self.chooser_selection();
        let a = accept(ui.variant, &self.listing.dir, &sel, &ui.name, |p| std::fs::metadata(p).ok().map(|m| m.is_dir()));
        self.chooser_act(a)
    }

    /// Files' messages in a chooser window: `Some` = handled (or refused) here, `None` = Files handles it as usual.
    pub(crate) fn chooser_gate(&mut self, msg: &Message) -> Option<Task<Message>> {
        let ui = self.chooser.as_ref()?;
        let v = ui.variant;
        let none = Some(Task::none());
        match msg {
            Message::Chooser(m) => Some(self.chooser_msg(m.clone())),
            Message::View(ev) => match ev {
                ViewEvent::Select { pos: Some(p), mods } => {
                    let idx = *self.listing.order.get(*p)?;
                    if ui.disabled.contains(&idx) {
                        return none;
                    }
                    let e = self.listing.entry(idx);
                    let (is_dir, name) = (e.is_dir(), e.name.to_string());
                    if let Some(ui) = self.chooser.as_mut() {
                        if v == Variant::Save && !is_dir {
                            // a click on a file copies its name
                            ui.name = name;
                            ui.name_touched = true;
                        }
                    }
                    if v == Variant::OpenMany && !is_dir && !mods.shift() {
                        // a click checks or unchecks, like Ctrl+click; a folder still selects alone
                        let dirs: Vec<u32> = self.listing.selected.iter().copied().filter(|i| self.listing.entry(*i).is_dir()).collect();
                        for d in dirs {
                            self.listing.selected.remove(&d);
                        }
                        let ctrl = iced::keyboard::Modifiers::CTRL;
                        return Some(self.on_view(ViewEvent::Select { pos: Some(*p), mods: ctrl }));
                    }
                    None
                }
                ViewEvent::Open(p) => {
                    let idx = *self.listing.order.get(*p)?;
                    if ui.disabled.contains(&idx) {
                        return none;
                    }
                    let e = self.listing.entry(idx);
                    if e.is_dir() {
                        return None;
                    }
                    let path = self.listing.path_of(idx);
                    match v {
                        // double-click on a file in Save: that name, after asking
                        Variant::Save => {
                            if let Some(ui) = self.chooser.as_mut() {
                                ui.name = e.name.to_string();
                                ui.name_touched = true;
                            }
                            Some(self.chooser_act(Action::AskReplace(path)))
                        }
                        Variant::Open => Some(self.chooser_finish(ChooserResult::Chosen(crate::portal::response::Chosen { paths: vec![path], ..Default::default() }))),
                        _ => none,
                    }
                }
                ViewEvent::Band(_) if v != Variant::OpenMany => none,
                ViewEvent::Context { .. } | ViewEvent::DragStart { .. } => none,
                _ => None,
            },
            // the location field has the keyboard: Files' own handling (Enter there is the field's, not Accept)
            Message::Key(..) if self.location.is_some() => None,
            Message::Key(key, mods, _) => {
                let ctrl = mods.control();
                match key.as_ref() {
                    Key::Named(Named::Enter) if !mods.alt() && self.renaming.is_none() => Some(self.chooser_accept()),
                    // Escape arrives as Msg::Escape from every widget (see `chooser_subscription`)
                    Key::Named(Named::Escape) => none,
                    Key::Named(Named::Delete | Named::F2) => none,
                    Key::Named(Named::Enter) if mods.alt() => none,
                    Key::Character(c) if ctrl => match c.to_lowercase().as_str() {
                        "a" if v == Variant::OpenMany => None,
                        "n" if mods.shift() && v.can_create() => Some(self.chooser_msg(Msg::NewFolder)),
                        "f" | "h" | "1" | "2" | "r" | "l" => None,
                        _ => none,
                    },
                    _ => None,
                }
            }
            Message::Win(minice_glass::WinAction::Close) => Some(self.chooser_finish(ChooserResult::Cancelled)),
            Message::Win(_) | Message::ToggleMaximize | Message::WindowMenu => none,
            Message::Tab(_) | Message::CloseTab(_) | Message::NewTab | Message::ToggleInfo | Message::Menu(_) | Message::PlaceMenu(..) | Message::TabMenu(..) => none,
            Message::Opened(_) | Message::LaunchReply(_) => none,
            Message::Dnd(_) | Message::StartJob(_) | Message::Reveal(_) | Message::Pasted(_) | Message::PastedUris(_) | Message::EmptyTrashAsk(_) | Message::Props(..) | Message::DropDecided(..) => none,
            Message::Created(Ok(p)) => {
                if let Some(ui) = self.chooser.as_mut() {
                    ui.created = Some(p.clone());
                }
                None
            }
            Message::Renamed(_) => {
                if let Some(ui) = self.chooser.as_mut() {
                    ui.created = None;
                }
                None
            }
            _ => None,
        }
    }

    pub(crate) fn chooser_msg(&mut self, m: Msg) -> Task<Message> {
        let Some(ui) = self.chooser.as_mut() else { return Task::none() };
        match m {
            Msg::Name(s) => {
                ui.name = s;
                ui.name_touched = true;
            }
            Msg::Accept => return self.chooser_accept(),
            Msg::Cancel => return self.chooser_finish(ChooserResult::Cancelled),
            Msg::Escape => {
                if self.location.is_some() {
                    return self.on_location(crate::location::LocMsg::Cancel);
                } else if ui.replace.is_some() {
                    ui.replace = None;
                } else if self.renaming.is_some() {
                    self.renaming = None;
                    // a folder this dialog just made and the user did not name: gone again (only while empty)
                    if let Some(p) = ui.created.take() {
                        let _ = std::fs::remove_dir(&p);
                    }
                } else if !self.search.is_empty() {
                    self.search.clear();
                    self.listing.set_filter("");
                } else {
                    return self.chooser_finish(ChooserResult::Cancelled);
                }
            }
            Msg::Filter(i) => {
                ui.filter = Some(i);
                // Recent lists only what the filter takes: list it again
                if crate::recent::is_dir(&self.listing.dir) {
                    self.reload();
                }
            }
            Msg::Choice(i, value) => {
                if let Some(c) = ui.choices.get_mut(i) {
                    *c = value;
                }
            }
            Msg::Replace(yes) => {
                let target = ui.replace.take();
                if let (true, Some(p)) = (yes, target) {
                    return self.chooser_finish(ChooserResult::Chosen(crate::portal::response::Chosen { paths: vec![p], ..Default::default() }));
                }
            }
            Msg::Unpick(p) => {
                if let Some(idx) = p.file_name().and_then(|n| self.listing.index_of_name(&n.to_string_lossy())) {
                    self.listing.selected.remove(&idx);
                }
            }
            Msg::NewFolder => {
                if ui.variant.can_create() {
                    return self.menu_action(MenuAction::NewFolder);
                }
            }
            Msg::Counts(gen, counts) => {
                if gen == self.listing.gen {
                    ui.counts = Arc::try_unwrap(counts).unwrap_or_else(|a| (*a).clone());
                }
            }
        }
        Task::none()
    }

    /// After every message: keep the inert items and the folder counts in step with the listing.
    pub(crate) fn chooser_after(&mut self) {
        let Some(ui) = self.chooser.as_mut() else { return };
        let key = (self.listing.gen, self.listing.entries.len(), ui.filter);
        if key != ui.disabled_key {
            ui.disabled_key = key;
            let v = ui.variant;
            let filter = ui.filter.and_then(|i| ui.req.filters.get(i)).cloned();
            ui.disabled = (0..self.listing.entries.len() as u32).filter(|&i| {
                let e = self.listing.entry(i);
                !allowed(v, filter.as_ref(), &e.name, e.is_dir())
            }).collect();
            let disabled = &ui.disabled;
            self.listing.selected.retain(|i| !disabled.contains(i));
        }
        if self.listing.complete && ui.counts_gen != self.listing.gen {
            ui.counts_gen = self.listing.gen;
            ui.counts.clear();
            let gen = self.listing.gen;
            let dirs: Vec<(u32, PathBuf)> = (0..self.listing.entries.len() as u32).filter(|&i| self.listing.entry(i).is_dir()).take(400).map(|i| (i, self.listing.path_of(i))).collect();
            if !dirs.is_empty() {
                crate::app::spawn_io(
                    &self.tx,
                    move || {
                        let counts: HashMap<u32, u32> = dirs
                            .into_iter()
                            .filter_map(|(i, p)| {
                                let n = std::fs::read_dir(&p).ok()?.take(100_000).flatten().filter(|e| !e.file_name().as_encoded_bytes().starts_with(b".")).count();
                                Some((i, n as u32))
                            })
                            .collect();
                        (gen, Arc::new(counts))
                    },
                    |(gen, c)| Message::Chooser(Msg::Counts(gen, c)),
                );
            }
        }
    }

    /// Escape from any widget (a focused text field captures the key, so Files' own key subscription misses it).
    pub fn chooser_subscription(&self) -> iced::Subscription<Message> {
        iced::event::listen_with(|e, _status, _id| match e {
            iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { key: Key::Named(Named::Escape), .. }) => Some(Message::Chooser(Msg::Escape)),
            _ => None,
        })
    }
}
