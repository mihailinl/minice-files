//! The keyboard: arrows move the cursor (Shift extends), Enter opens, F2 renames, Delete trashes (Shift: deletes
//! for good after asking), Ctrl+C / X / V / Z / A / D / F / T / W / I, Alt+arrows navigate, typing selects by name,
//! Ctrl+L / F6 edit the location as text (`crate::location`; while that field is open the view gets no keys).
use crate::app::{App, MenuAction, Message};
use crate::location::LocMsg;
use crate::ops::jobs::JobKind;
use crate::ops::Choice;
use crate::ui::file_view::Mode;
use iced::keyboard::{key::Named, Key, Modifiers};
use iced::Task;
use std::time::{Duration, Instant};

impl App {
    pub(crate) fn move_cursor(&mut self, delta: isize, extend: bool) {
        let n = self.listing.order.len();
        if n == 0 {
            return;
        }
        let cur = self.listing.cursor.and_then(|c| self.listing.position(c));
        let pos = match cur {
            None => {
                if delta >= 0 {
                    0
                } else {
                    n - 1
                }
            }
            Some(p) => (p as isize + delta).clamp(0, n as isize - 1) as usize,
        };
        let idx = self.listing.order[pos];
        if extend {
            let a = self.listing.anchor.and_then(|a| self.listing.position(a)).unwrap_or(pos);
            self.listing.selected = (a.min(pos)..=a.max(pos)).map(|p| self.listing.order[p]).collect();
            self.listing.cursor = Some(idx);
        } else {
            self.select_only(idx);
        }
        self.reveal_idx(idx);
    }

    pub(crate) fn on_key(&mut self, key: Key, mods: Modifiers, text: Option<String>) -> Task<Message> {
        self.mods = mods;
        let ctrl = mods.control();
        if self.unlock.is_some() {
            // the passphrase field takes the typing; Enter is its submit
            if let Key::Named(Named::Escape) = key {
                return self.update(Message::Unlock(crate::app::UnlockMsg::Cancel));
            }
            return Task::none();
        }
        if let Some(c) = self.conflicts.front() {
            let _ = c;
            if let Key::Named(Named::Escape) = key {
                return self.update(Message::Answer(Choice::Cancel));
            }
            return Task::none();
        }
        if self.props.is_some() && self.conflicts.is_empty() && self.confirm_delete.is_none() && self.launch_ask.is_none() {
            if let Key::Named(Named::Escape | Named::Enter) = key {
                return self.update(Message::CloseProps);
            }
            return Task::none();
        }
        if self.confirm_delete.is_some() {
            match key {
                Key::Named(Named::Escape) => return self.update(Message::ConfirmDelete(false)),
                Key::Named(Named::Enter) => return self.update(Message::ConfirmDelete(true)),
                _ => return Task::none(),
            }
        }
        if let Some(q) = &self.launch_ask {
            match key {
                Key::Named(Named::Escape) => return self.update(Message::LaunchReply(crate::opener::Reply::Cancel)),
                Key::Named(Named::Enter) => return self.update(Message::LaunchReply(q.default_reply())),
                _ => return Task::none(),
            }
        }
        if self.renaming.is_some() {
            if let Key::Named(Named::Escape) = key {
                self.renaming = None;
            }
            return Task::none();
        }
        if self.location.is_some() {
            // the location field has the keyboard: what it leaves alone (arrows, F-keys, Tab) is not the view's either
            return match crate::location::key_while_editing(&key, mods) {
                Some(m) => self.on_location(m),
                None => Task::none(),
            };
        }
        let cols = self.geom.get().cols.max(1) as isize;
        let grid = self.mode == Mode::Grid;
        match key.as_ref() {
            Key::Named(Named::ArrowDown) if mods.alt() => {
                if let Some(&i) = self.listing.selected.iter().next() {
                    self.open_idx(i);
                }
            }
            Key::Named(Named::ArrowUp) if mods.alt() && !crate::recent::is_dir(&self.listing.dir) => {
                if let Some(p) = self.listing.dir.parent() {
                    let p = p.to_path_buf();
                    self.open_dir(p, true);
                }
            }
            Key::Named(Named::ArrowLeft) if mods.alt() => return self.update(Message::Back),
            Key::Named(Named::ArrowRight) if mods.alt() => return self.update(Message::Forward),
            Key::Named(Named::ArrowDown) => self.move_cursor(if grid { cols } else { 1 }, mods.shift()),
            Key::Named(Named::ArrowUp) => self.move_cursor(if grid { -cols } else { -1 }, mods.shift()),
            Key::Named(Named::ArrowRight) if grid => self.move_cursor(1, mods.shift()),
            Key::Named(Named::ArrowLeft) if grid => self.move_cursor(-1, mods.shift()),
            Key::Named(Named::Home) => self.move_cursor(-(self.listing.order.len() as isize), mods.shift()),
            Key::Named(Named::End) => self.move_cursor(self.listing.order.len() as isize, mods.shift()),
            Key::Named(Named::PageDown) => {
                let rows = (self.geom.get().bounds.height / crate::ui::file_view::ROW_H).max(1.0) as isize;
                self.move_cursor(if grid { cols * 4 } else { rows }, mods.shift())
            }
            Key::Named(Named::PageUp) => {
                let rows = (self.geom.get().bounds.height / crate::ui::file_view::ROW_H).max(1.0) as isize;
                self.move_cursor(-(if grid { cols * 4 } else { rows }), mods.shift())
            }
            Key::Named(Named::Enter) if mods.alt() => return self.menu_action(MenuAction::Properties),
            Key::Named(Named::Enter) => {
                if self.listing.selected.len() == 1 {
                    let i = *self.listing.selected.iter().next().unwrap();
                    self.open_idx(i);
                }
            }
            Key::Named(Named::Backspace) => return self.update(Message::Back),
            Key::Named(Named::F2) => return self.menu_action(MenuAction::Rename),
            Key::Named(Named::F5) => self.reload(),
            Key::Named(Named::F6) => return self.on_location(LocMsg::Open),
            Key::Named(Named::Delete) => return self.menu_action(if mods.shift() { MenuAction::DeletePermanently } else { MenuAction::Trash }),
            Key::Named(Named::Escape) => {
                if self.context.is_some() {
                    self.close_menus();
                } else if !self.search.is_empty() {
                    self.search.clear();
                    self.listing.set_filter("");
                } else {
                    self.listing.selected.clear();
                }
            }
            Key::Character(c) if ctrl && mods.alt() && c.eq_ignore_ascii_case("c") => return self.menu_action(MenuAction::CopyPath),
            Key::Character(c) if ctrl => match c.to_lowercase().as_str() {
                "c" => return self.menu_action(MenuAction::Copy),
                "x" => return self.menu_action(MenuAction::Cut),
                "v" => return self.menu_action(MenuAction::Paste),
                "a" => {
                    self.listing.selected = self.listing.order.iter().copied().collect();
                }
                "n" if mods.shift() => return self.menu_action(MenuAction::NewFolder),
                "f" => return iced::widget::operation::focus(crate::app::SEARCH_ID),
                "l" => return self.on_location(LocMsg::Open),
                "t" => return self.update(Message::NewTab),
                "w" => return self.update(Message::CloseTab(self.tabs.active)),
                "i" => return self.update(Message::ToggleInfo),
                "h" => return self.menu_action(MenuAction::ToggleHidden),
                "z" => {
                    if let Some(u) = self.undo.take() {
                        self.start_job(JobKind::Undo(u));
                    }
                }
                "d" => return self.menu_action(MenuAction::Duplicate),
                "1" => self.mode = Mode::Grid,
                "2" => self.mode = Mode::List,
                "r" => self.reload(),
                _ => {}
            },
            _ => {
                // type to select
                if let Some(t) = text.filter(|t| !ctrl && !mods.alt() && t.chars().all(|c| !c.is_control())) {
                    if self.typeahead.1.elapsed() > Duration::from_millis(900) {
                        self.typeahead.0.clear();
                    }
                    self.typeahead.0.push_str(&t.to_lowercase());
                    self.typeahead.1 = Instant::now();
                    let prefix = self.typeahead.0.clone();
                    if let Some(&idx) = self.listing.order.iter().find(|&&i| !self.chooser_disabled(i) && self.listing.entry(i).name.to_lowercase().starts_with(&prefix)) {
                        self.select_only(idx);
                        self.reveal_idx(idx);
                    }
                }
            }
        }
        Task::none()
    }

}
