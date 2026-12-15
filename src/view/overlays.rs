//! What floats over the window: the inline rename field, the context menu (240 wide, opens at the pointer and
//! flips left / up at the window's edge), the copy progress toast, the message toast, the conflict and delete
//! dialogs, and the drag preview.
use super::style::{bg, floating, icon_button, label, medium, pill, semibold};
use crate::app::{App, ContextMenu, MenuAction, MenuTarget, Message, RENAME_ID};
use crate::model::SortKey;
use crate::ops::Choice;
use crate::lang::{tr, trf, trn};
use crate::places::human_size;
use crate::ui::file_view::Mode;
use crate::ui::{progress, tiles};
use iced::widget::{button, checkbox, column, container, mouse_area, opaque, pin, row, stack, text_input, Column, Space};
use iced::{border, Alignment, Background, Border, Color, Element, Length, Padding, Point, Shadow, Theme};
use minice_glass::motion::{self, progress as eased};
use minice_glass::{glyph, titlebar};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub const MENU_W: f32 = 240.0;
pub const MENU_IN: Duration = Duration::from_millis(160);
const ITEM_H: f32 = 34.0;
const SEP_H: f32 = 9.0;
const TOAST_W: f32 = 340.0;

/// One menu line: an action with its glyph and shortcut, or a separator.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item {
    Act { glyph: &'static str, label: &'static str, keys: &'static str, action: MenuAction, danger: bool },
    Sep,
}

const fn act(glyph: &'static str, label: &'static str, keys: &'static str, action: MenuAction) -> Item {
    Item::Act { glyph, label, keys, action, danger: false }
}

/// What a menu's lines depend on besides its target.
#[derive(Clone, Copy, Debug)]
pub struct MenuCtx {
    pub in_trash: bool,
    pub mode: Mode,
    pub show_hidden: bool,
    pub sort: SortKey,
    pub tabs: usize,
}

impl MenuCtx {
    pub fn of(app: &App) -> Self {
        Self { in_trash: app.in_trash(), mode: app.mode, show_hidden: app.show_hidden, sort: app.sort.key, tabs: app.tabs.list.len() }
    }
}

const fn danger(glyph: &'static str, label: &'static str, keys: &'static str, action: MenuAction) -> Item {
    Item::Act { glyph, label, keys, action, danger: true }
}

/// The lines of a menu. Items: the handoff's menu for a file or a folder. Everything else was not designed and keeps
/// the same look: empty space (new folder, paste, terminal, view, sort), sidebar rows (open, new tab, terminal, copy
/// the path, properties; a disk that is not a system one adds unmount, lock and eject, one that is not mounted opens or unlocks;
/// the Trash empties), tabs.
pub fn menu_items(target: &MenuTarget, cx: &MenuCtx) -> Vec<Item> {
    use crate::menus::RowKind;
    use MenuAction as A;
    match target {
        MenuTarget::Items { on_dir } => item_menu(*on_dir, cx.in_trash),
        MenuTarget::Background => {
            let mut v = vec![
                act(glyph::NEW_TAB, tr("New folder"), "Ctrl+Shift+N", A::NewFolder),
                act(glyph::COPY, tr("Paste"), "Ctrl+V", A::Paste),
                act(glyph::TERMINAL, tr("Open terminal here"), "", A::Terminal),
                Item::Sep,
                if cx.mode == Mode::Grid { act(glyph::LIST, tr("View as list"), "Ctrl+2", A::ViewList) } else { act(glyph::GRID, tr("View as grid"), "Ctrl+1", A::ViewGrid) },
                act(glyph::INFO, if cx.show_hidden { tr("Hide hidden files") } else { tr("Show hidden files") }, "Ctrl+H", A::ToggleHidden),
                Item::Sep,
            ];
            for (key, label) in [(SortKey::Name, tr("Sort by name")), (SortKey::Size, tr("Sort by size")), (SortKey::Modified, tr("Sort by date")), (SortKey::Kind, tr("Sort by kind"))] {
                v.push(act(if cx.sort == key { glyph::CHECK } else { "" }, label, "", A::Sort(key)));
            }
            if cx.in_trash {
                v.extend([Item::Sep, danger(glyph::TRASH, tr("Empty Trash"), "", A::EmptyTrash)]);
            }
            v
        }
        MenuTarget::Place(p) => {
            let kind = crate::menus::row_kind(p);
            if p.needs_mount() {
                return unmounted_disk_menu(p);
            }
            let mut v = vec![act(glyph::OPEN_WITH, tr("Open"), "", A::Open), act(glyph::NEW_TAB, tr("Open in new tab"), "", A::OpenInNewTab)];
            if kind == RowKind::Trash {
                v.extend([Item::Sep, danger(glyph::TRASH, tr("Empty Trash"), "", A::EmptyTrash)]);
                return v;
            }
            v.push(act(glyph::TERMINAL, tr("Open terminal here"), "", A::Terminal));
            v.push(Item::Sep);
            if let Some(vol) = p.volume.as_ref().filter(|_| kind == (RowKind::Disk { removable: true })) {
                v.push(act(glyph::DRIVE, tr("Unmount"), "", A::Unmount));
                if vol.crypto.is_some() {
                    v.push(act(glyph::LOCK, tr("Lock"), "", A::Lock));
                }
                if vol.can_eject() {
                    v.push(act(glyph::EJECT, tr("Eject"), "", A::Eject));
                }
                v.push(Item::Sep);
            }
            let copy = if matches!(kind, RowKind::Disk { .. } | RowKind::Network) { tr("Copy mount path") } else { tr("Copy path") };
            v.extend([act(glyph::LINK, copy, "", A::CopyPath), act(glyph::INFO, tr("Properties"), "", A::Properties)]);
            v
        }
        MenuTarget::Tab(_) => {
            let mut v = vec![act(glyph::PLUS, tr("New tab"), "Ctrl+T", A::NewTab)];
            if cx.tabs > 1 {
                v.push(act(glyph::CLOSE, tr("Close tab"), "Ctrl+W", A::CloseTab));
                v.push(act(glyph::CLOSE, tr("Close other tabs"), "", A::CloseOtherTabs));
            }
            v.extend([Item::Sep, act(glyph::TERMINAL, tr("Open terminal here"), "", A::Terminal), act(glyph::LINK, tr("Copy path"), "", A::CopyPath), act(glyph::INFO, tr("Properties"), "", A::Properties)]);
            v
        }
    }
}

/// A disk that is not mounted: Open mounts it (Unlock asks for the passphrase first); Lock a LUKS volume that is
/// unlocked but not mounted; Eject; Properties.
fn unmounted_disk_menu(p: &crate::places::Place) -> Vec<Item> {
    use MenuAction as A;
    let Some(vol) = &p.volume else { return Vec::new() };
    let locked = vol.state == crate::udisks::VolState::Locked;
    let mut v = vec![if locked { act(glyph::UNLOCK, tr("Unlock\u{2026}"), "", A::Open) } else { act(glyph::OPEN_WITH, tr("Open"), "", A::Open) }];
    if !locked {
        v.push(act(glyph::NEW_TAB, tr("Open in new tab"), "", A::OpenInNewTab));
    }
    v.push(Item::Sep);
    if vol.can_control() {
        if vol.crypto.is_some() && !locked {
            v.push(act(glyph::LOCK, tr("Lock"), "", A::Lock));
        }
        if vol.can_eject() {
            v.push(act(glyph::EJECT, tr("Eject"), "", A::Eject));
        }
    }
    if v.last() != Some(&Item::Sep) {
        v.push(Item::Sep);
    }
    v.push(act(glyph::INFO, tr("Properties"), "", A::Properties));
    v
}

/// The handoff's menu for a file or a folder.
fn item_menu(on_dir: bool, in_trash: bool) -> Vec<Item> {
    use MenuAction as A;
    let mut v = vec![act(glyph::OPEN_WITH, tr("Open"), "Enter", A::Open)];
    if on_dir {
        v.push(act(glyph::NEW_TAB, tr("Open in new tab"), "", A::OpenInNewTab));
        v.push(act(glyph::TERMINAL, tr("Open terminal here"), "", A::Terminal));
    } else {
        v.push(act(glyph::OPEN_WITH, tr("Open with\u{2026}"), "", A::OpenWith));
        v.push(act(glyph::ZIP, tr("Compress"), "", A::Compress));
    }
    v.extend([
        Item::Sep,
        act(glyph::COPY, tr("Copy"), "Ctrl+C", A::Copy),
        act(glyph::CUT, tr("Cut"), "Ctrl+X", A::Cut),
        act(glyph::RENAME, tr("Rename"), "F2", A::Rename),
        act(glyph::LINK, tr("Copy path"), "Ctrl+Alt+C", A::CopyPath),
        Item::Sep,
        act(glyph::INFO, tr("Properties"), "Alt+Enter", A::Properties),
        Item::Sep,
    ]);
    v.push(if in_trash {
        Item::Act { glyph: glyph::TRASH, label: tr("Delete permanently"), keys: "Del", action: A::DeletePermanently, danger: true }
    } else {
        Item::Act { glyph: glyph::TRASH, label: tr("Move to Trash"), keys: "Del", action: A::Trash, danger: true }
    });
    v
}

pub fn menu_height(items: &[Item]) -> f32 {
    let n = items.len() as f32;
    12.0 + items.iter().map(|i| if *i == Item::Sep { SEP_H } else { ITEM_H }).sum::<f32>() + (n - 1.0).max(0.0)
}

/// Where the menu opens: at the pointer, flipped left / up when it would leave the window (4 px margin).
pub fn menu_origin(at: Point, size: (f32, f32), window: (f32, f32)) -> Point {
    let (w, h) = size;
    let x = if at.x + w + 4.0 > window.0 { (at.x - w).max(4.0) } else { at.x };
    let y = if at.y + h + 4.0 > window.1 { (at.y - h).max(4.0) } else { at.y };
    Point::new(x, y)
}

fn menu<'a>(app: &'a App, cm: &ContextMenu, now: Instant) -> Element<'a, Message> {
    let p = eased(cm.opened, MENU_IN, now);
    let t = &app.glass.tokens.faded(p);
    let items = menu_items(&cm.target, &MenuCtx::of(app));
    let mut col = Column::new().spacing(1);
    for it in &items {
        match *it {
            Item::Sep => col = col.push(container(container(Space::new()).width(Length::Fill).height(1).style({
                let c = t.white(0.08);
                move |_| container::Style { background: bg(c), ..Default::default() }
            })).padding([4, 8])),
            Item::Act { glyph: g, label: l, keys, action, danger } => {
                let (ink, sub) = if danger { (t.danger_text, t.danger_text) } else { (t.ink, t.muted) };
                let hover = t.white(0.08);
                let line = row![glyph::icon(g, 18.0, 1.6, if danger { ink } else { t.muted }), label(l, 14.0, ink).width(Length::Fill), label(keys, 12.0, sub)].spacing(12).align_y(Alignment::Center);
                col = col.push(button(container(line).center_y(Length::Fill).padding([0, 10])).width(Length::Fill).height(ITEM_H).padding(0).on_press(Message::Menu(action)).style(move |_: &Theme, st| button::Style {
                    background: if matches!(st, button::Status::Hovered | button::Status::Pressed) { bg(hover) } else { None },
                    text_color: ink,
                    border: border::rounded(10),
                    shadow: Shadow::default(),
                    snap: true,
                }));
            }
        }
    }
    let h = menu_height(&items);
    let o = menu_origin(cm.at, (MENU_W, h), (app.win_size.width, app.win_size.height));
    let style = floating(t, 16.0);
    let lift = 4.0 * (1.0 - p);
    pin(opaque(container(col).padding(6).width(MENU_W).style(move |_| style))).x(o.x).y(o.y + if o.y < cm.at.y { lift } else { -lift }).into()
}

/// "1.2 GB of 3.4 GB · 48 s left"
pub fn progress_text(done: u64, total: u64, items_done: u64, items_total: u64, elapsed: Duration, preparing: bool) -> String {
    if preparing && total == 0 {
        return tr("Preparing\u{2026}").into();
    }
    if total == 0 {
        return trf("{done} of {total} items", &[("done", &items_done.to_string()), ("total", &items_total.to_string())]);
    }
    let mut s = trf("{done} of {total}", &[("done", &human_size(done)), ("total", &human_size(total))]);
    let secs = elapsed.as_secs_f64();
    if done > 0 && secs > 0.5 && done < total {
        let left = (total - done) as f64 / (done as f64 / secs);
        s.push_str(" \u{b7} ");
        s.push_str(&if left < 60.0 {
            trf("{n} s left", &[("n", &(left.ceil() as u64).to_string())])
        } else if left < 3600.0 {
            trf("{n} min left", &[("n", &((left / 60.0).ceil() as u64).to_string())])
        } else {
            trf("{n} h left", &[("n", &crate::lang::decimal(format!("{:.1}", left / 3600.0)))])
        });
    }
    s
}

fn copy_toast(app: &App, now: Instant) -> Option<Element<'_, Message>> {
    let v = app.motion.toast.value(now);
    if v <= 0.001 {
        return None;
    }
    let job = app.toast_job()?;
    let t = &app.glass.tokens.faded(v);
    let pr = &job.progress;
    let paused = job.pause.load(Ordering::Relaxed);
    let detail = progress_text(
        pr.done_bytes.load(Ordering::Relaxed),
        pr.total_bytes.load(Ordering::Relaxed),
        pr.done_items.load(Ordering::Relaxed),
        pr.total_items.load(Ordering::Relaxed),
        job.started.elapsed(),
        pr.preparing.load(Ordering::Relaxed),
    );
    let detail = if paused { tr("Paused").to_string() } else { detail };
    let (soft, accent) = (t.accent_soft, t.accent);
    let g = match job.kind {
        "move" => glyph::CUT,
        "compress" => glyph::ZIP,
        _ => glyph::COPY,
    };
    let badge = container(glyph::icon(g, 18.0, 1.6, accent)).width(36).height(36).center(36).style(move |_| container::Style { background: bg(soft), border: border::rounded(11), ..Default::default() });
    let title = job.title.replace(['\u{201C}', '\u{201D}', '\u{AB}', '\u{BB}'], "");
    let words = column![medium(title, 14.0, t.ink).wrapping(iced::widget::text::Wrapping::None), label(detail, 12.0, t.muted)].width(Length::Fill).clip(true);
    let head = row![
        badge,
        words,
        icon_button(if paused { glyph::PLAY } else { glyph::PAUSE }, 16.0, 1.8, t.ink, Some(Message::PauseJob(job.id)), 30.0, None, t),
        icon_button(glyph::CLOSE, 16.0, 1.8, t.ink, Some(Message::CancelJob(job.id)), 30.0, None, t),
    ]
    .spacing(12)
    .align_y(Alignment::Center);
    let bar = progress::bar(pr.fraction(), t.accent, t.white(0.09), job.started, !paused);
    let style = floating(t, 18.0);
    let card = container(column![head, bar].spacing(12)).padding(14).width(TOAST_W).style(move |_| style);
    let right = app.win_size.width - app.pane_right() + 20.0;
    let rise = 12.0 * (1.0 - v);
    Some(container(opaque(card)).width(Length::Fill).height(Length::Fill).align_x(Alignment::End).align_y(Alignment::End).padding(Padding { top: 0.0, right, bottom: 56.0 - rise, left: 0.0 }).into())
}

fn dialog<'a>(app: &'a App, tile: Element<'a, Message>, title: String, body: String, extra: Option<Element<'a, Message>>, buttons: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    dialog_w(app, 380.0, tile, title, body, extra, buttons)
}

/// [`dialog`] of another width (long button captions).
fn dialog_w<'a>(app: &'a App, width: f32, tile: Element<'a, Message>, title: String, body: String, extra: Option<Element<'a, Message>>, buttons: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    let t = &app.glass.tokens;
    let mut col = column![tile, semibold(title, 15.0, t.ink).wrapping(iced::widget::text::Wrapping::WordOrGlyph), label(body, 13.0, t.muted).wrapping(iced::widget::text::Wrapping::WordOrGlyph)].spacing(10).align_x(Alignment::Center);
    if let Some(e) = extra {
        col = col.push(e);
    }
    col = col.push(Space::new().height(4)).push(row(buttons).spacing(6));
    let style = floating(t, 20.0);
    let card = container(col).padding(20).width(width).style(move |_| style);
    let dim = Color { a: 0.35, ..Color::BLACK };
    let r = app.glass.radius();
    opaque(container(card).center(Length::Fill).style(move |_| container::Style { background: bg(dim), border: border::rounded(r), ..Default::default() }))
}

fn conflict<'a>(app: &'a App, c: &'a crate::ops::Conflict) -> Element<'a, Message> {
    let t = &app.glass.tokens;
    let name = c.dst.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let place = c.dst.parent().map(|p| app.dir_name(p)).unwrap_or_else(|| "/".into());
    let title = trf("\u{201C}{name}\u{201D} already exists in {place}", &[("name", &name), ("place", &place)]);
    let body = if c.dst_is_dir { tr("Replacing it moves the existing folder and everything in it to the Trash.") } else { tr("Replacing it moves the existing item to the Trash.") }.to_string();
    let kind = crate::kind::from_name(&name).unwrap_or(crate::kind::Kind::Generic);
    let (hue, g) = tiles::tile(kind, &name, c.dst_is_dir, tiles::Special::None);
    let tile = titlebar::tile(t, hue, g, 52.0, 15.0, 24.0, true).into();
    let extra: Option<Element<'_, Message>> = (c.remaining > 0).then(|| checkbox(app.apply_all).label(trf("Apply to all ({n} more)", &[("n", &c.remaining.to_string())])).on_toggle(Message::ApplyAll).size(15).text_size(13).into());
    let b = |l: &str, ch: Choice, primary: bool| -> Element<'_, Message> {
        if primary {
            pill(l.into(), Message::Answer(ch), t.accent, t.on_accent, true, true, t)
        } else {
            pill(l.into(), Message::Answer(ch), t.field, t.ink, false, true, t)
        }
    };
    let captions = [(tr("Stop"), Choice::Cancel, false), (tr("Skip"), Choice::Skip, false), (tr("Keep both"), Choice::KeepBoth, false), (tr("Replace"), Choice::Replace, true)];
    // captions longer than English's (Russian is ~50 % longer here): a wider card, each button as wide as its caption
    let long = captions.iter().map(|c| c.0.chars().count()).sum::<usize>() > 26;
    let buttons = captions
        .into_iter()
        .map(|(l, ch, primary)| if long { container(b(l, ch, primary)).width(Length::FillPortion(l.chars().count() as u16 + 8)).into() } else { b(l, ch, primary) })
        .collect();
    dialog_w(app, if long { 460.0 } else { 380.0 }, tile, title, body, extra, buttons)
}

fn delete<'a>(app: &'a App, n: usize, first: String) -> Element<'a, Message> {
    let t = &app.glass.tokens;
    if app.confirm_empty {
        let tile = titlebar::tile(t, "strawberry", glyph::TRASH, 52.0, 15.0, 24.0, true).into();
        let title = trn("Empty the Trash? {n} item is in it.|Empty the Trash? {n} items are in it.", n as u64);
        let buttons = vec![pill(tr("Cancel").into(), Message::ConfirmDelete(false), t.field, t.ink, false, true, t), pill(tr("Empty Trash").into(), Message::ConfirmDelete(true), t.danger, Color::WHITE, true, true, t)];
        return dialog(app, tile, title, tr("They will be gone for good: this cannot be undone.").into(), None, buttons);
    }
    let title = if n == 1 { trf("Delete \u{201C}{first}\u{201D}?", &[("first", &first)]) } else { trn("Delete {n} item?|Delete {n} items?", n as u64) };
    let tile = titlebar::tile(t, "strawberry", glyph::TRASH, 52.0, 15.0, 24.0, true).into();
    let buttons = vec![pill(tr("Cancel").into(), Message::ConfirmDelete(false), t.field, t.ink, false, true, t), pill(tr("Delete").into(), Message::ConfirmDelete(true), t.danger, Color::WHITE, true, true, t)];
    dialog(app, tile, title, tr("It will be gone for good: this cannot be undone.").into(), None, buttons)
}

/// The question before running something (`crate::opener::Question`): the file's own tile (a warning for a program
/// without its exec bit), the default answer last and in the accent, like the other dialogs. Enter takes it, Esc cancels.
/// Its captions are long ("Make executable and run"): a wider card, each button as wide as its caption needs.
fn launch<'a>(app: &'a App, q: &'a crate::opener::Question) -> Element<'a, Message> {
    use crate::opener::{Ask, Reply};
    let t = &app.glass.tokens;
    let name = q.name();
    let (hue, g) = match q.ask {
        Ask::UnmarkedProgram => ("honey", glyph::WARNING),
        _ => tiles::tile(crate::kind::from_name(&name).unwrap_or(crate::kind::Kind::Code), &name, false, tiles::Special::None),
    };
    let tile = titlebar::tile(t, hue, g, 52.0, 15.0, 24.0, true).into();
    let last = q.buttons().len() - 1;
    let buttons = q
        .buttons()
        .iter()
        .enumerate()
        .map(|(i, &(l, r))| {
            let l = tr(l);
            let b = if i == last && r != Reply::Cancel { pill(l.into(), Message::LaunchReply(r), t.accent, t.on_accent, true, true, t) } else { pill(l.into(), Message::LaunchReply(r), t.field, t.ink, false, true, t) };
            container(b).width(Length::FillPortion(l.chars().count() as u16 + 8)).into()
        })
        .collect();
    dialog_w(app, 420.0, tile, q.title(), q.body(), None, buttons)
}

/// A locked disk's passphrase: the field (dots, or the text while the eye is on), the error line after a wrong one,
/// Cancel and Unlock. Enter unlocks, Esc cancels.
fn unlock<'a>(app: &'a App, d: &'a crate::app::UnlockDialog) -> Element<'a, Message> {
    use crate::app::UnlockMsg as U;
    let t = &app.glass.tokens;
    let tile = titlebar::tile(t, "silver", glyph::LOCK, 52.0, 15.0, 24.0, true).into();
    let title = trf("Unlock \u{201C}{name}\u{201D}", &[("name", &d.volume.name)]);
    let what = match (d.volume.model(), d.volume.connection()) {
        (Some(m), Some(c)) => format!("{m}, {c}"),
        (Some(m), None) => m,
        _ => d.volume.device.clone(),
    };
    let body = format!("{}\n{what} \u{b7} {}", tr("This disk is encrypted. Enter its passphrase to open it."), human_size(d.volume.size));
    let (field, ink, accent, muted) = (t.field, t.ink, t.accent, t.muted);
    let err = d.error.is_some();
    let ring = if err { t.danger } else { accent };
    let mut input = text_input(tr("Passphrase"), d.pass.expose()).id(crate::volumes::PASS_ID).secure(!d.show).size(14).padding([8, 12]).width(Length::Fill).style(move |_: &Theme, st| text_input::Style {
        background: Background::Color(field),
        border: Border { radius: 12.0.into(), width: if matches!(st, text_input::Status::Focused { .. }) || err { 1.5 } else { 0.0 }, color: ring },
        icon: ink,
        placeholder: muted,
        value: ink,
        selection: Color { a: 0.45, ..accent },
    });
    if !d.busy {
        input = input.on_input(|s| Message::Unlock(U::Input(crate::udisks::Secret::new(s)))).on_submit(Message::Unlock(U::Submit));
    }
    let eye = icon_button(if d.show { glyph::EYE_OFF } else { glyph::EYE }, 16.0, 1.6, t.muted, Some(Message::Unlock(U::Show(!d.show))), 34.0, None, t);
    let mut extra = column![row![input, eye].spacing(6).align_y(Alignment::Center)].spacing(8).width(Length::Fill);
    if let Some(e) = &d.error {
        extra = extra.push(label(e.as_str(), 12.0, t.danger_text));
    }
    let unlock_label = if d.busy { tr("Unlocking\u{2026}") } else { tr("Unlock") };
    let primary = if d.busy || d.pass.is_empty() { Color { a: t.accent.a * 0.45, ..t.accent } } else { t.accent };
    let buttons = vec![pill(tr("Cancel").into(), Message::Unlock(U::Cancel), t.field, t.ink, false, true, t), pill(unlock_label.into(), Message::Unlock(U::Submit), primary, t.on_accent, true, true, t)];
    dialog(app, tile, title, body, Some(extra.into()), buttons)
}

pub fn view(app: &App, now: Instant) -> Vec<Element<'_, Message>> {
    let t = &app.glass.tokens;
    let mut v: Vec<Element<'_, Message>> = Vec::new();
    // inline rename over the label
    if let Some((idx, name)) = &app.renaming {
        if let Some(pos) = app.listing.position(*idx) {
            let mut r = app.geom.get().label_rect(pos);
            if app.mode == Mode::Grid {
                // wider than the cell, centred on it, so a long name is readable while editing
                let w = 230.0f32;
                r.x = (r.x + r.width / 2.0 - w / 2.0).max(crate::ui::SIDEBAR_W + 4.0);
                r.width = w;
            }
            let (menu, ink, accent, muted) = (t.menu, t.ink, t.accent, t.muted);
            let input = text_input("", name).id(RENAME_ID).on_input(Message::RenameInput).on_submit(Message::RenameCommit).size(13).padding([4, 6]).width(r.width).style(move |_: &Theme, _| text_input::Style {
                background: Background::Color(menu),
                border: Border { radius: 8.0.into(), width: 2.0, color: accent },
                icon: ink,
                placeholder: muted,
                value: ink,
                selection: Color { a: 0.45, ..accent },
            });
            v.push(pin(input).x(r.x).y(r.y).into());
        }
    }
    if let Some(cm) = &app.context {
        // a click anywhere else closes the menu (and does nothing else)
        v.push(opaque(mouse_area(Space::new().width(Length::Fill).height(Length::Fill)).on_press(Message::CloseMenus).on_right_press(Message::CloseMenus)));
        v.push(menu(app, cm, now));
    }
    if let Some(d) = app.drag.as_ref().filter(|d| !d.external) {
        let (hue, g) = match &d.lead {
            Some((is_dir, kind, name)) => tiles::tile(*kind, name, *is_dir, tiles::Special::None),
            None => ("silver", glyph::DOC),
        };
        let mut prev = stack![container(titlebar::tile(t, hue, g, 52.0, 15.0, 24.0, true)).padding(4)];
        if d.paths.len() > 1 {
            let (a, on) = (t.accent, t.on_accent);
            prev = prev.push(pin(container(semibold(d.paths.len().to_string(), 11.0, on)).padding([1, 6]).style(move |_| container::Style { background: bg(a), border: border::rounded(9), ..Default::default() })).x(40).y(0));
        }
        if d.copy {
            let g2 = minice_glass::tokens::hue("matcha").0;
            prev = prev.push(pin(container(semibold("+", 12.0, Color::WHITE)).padding([0, 5]).style(move |_| container::Style { background: bg(g2), border: border::rounded(9), ..Default::default() })).x(0).y(40));
        }
        v.push(pin(prev.width(64).height(64)).x(d.pos.x - 30.0).y(d.pos.y - 34.0).into());
    }
    if let Some(c) = copy_toast(app, now) {
        v.push(c);
    }
    if let Some((msg, born)) = &app.toast {
        let p = motion::progress(*born, Duration::from_millis(320), now);
        let tf = t.faded(p);
        let style = floating(&tf, 18.0);
        let pill = container(label(msg.as_str(), 13.0, tf.ink)).padding([9, 16]).style(move |_| style);
        let up = if app.toast_job().is_some() && app.motion.toast.target() > 0.0 { 56.0 + 100.0 } else { 56.0 };
        v.push(container(pill).width(Length::Fill).height(Length::Fill).align_x(Alignment::Center).align_y(Alignment::End).padding(Padding { bottom: up - 12.0 * (1.0 - p), left: crate::ui::SIDEBAR_W, ..Padding::ZERO }).into());
    }
    if let Some(p) = &app.props {
        v.push(super::properties::view(app, p));
    }
    if let Some(d) = &app.unlock {
        v.push(unlock(app, d));
    } else if let Some(c) = app.conflicts.front() {
        v.push(conflict(app, &c.conflict));
    } else if let Some(p) = &app.confirm_delete {
        v.push(delete(app, p.len(), p.first().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    } else if let Some(q) = &app.launch_ask {
        v.push(launch(app, q));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menus_match_the_handoff() {
        let names = |v: &[Item]| v.iter().map(|i| if let Item::Act { label, .. } = i { *label } else { "-" }).collect::<Vec<_>>();
        let cx = MenuCtx { in_trash: false, mode: Mode::Grid, show_hidden: false, sort: SortKey::Name, tabs: 1 };
        let file = menu_items(&MenuTarget::Items { on_dir: false }, &cx);
        assert_eq!(names(&file), vec!["Open", "Open with\u{2026}", "Compress", "-", "Copy", "Cut", "Rename", "Copy path", "-", "Properties", "-", "Move to Trash"]);
        let dir = menu_items(&MenuTarget::Items { on_dir: true }, &cx);
        assert_eq!(names(&dir)[..3], ["Open", "Open in new tab", "Open terminal here"]);
        assert!(matches!(file.last(), Some(Item::Act { danger: true, .. })));
        let trash = menu_items(&MenuTarget::Items { on_dir: false }, &MenuCtx { in_trash: true, ..cx });
        assert!(matches!(trash.last(), Some(Item::Act { action: MenuAction::DeletePermanently, .. })));
        // 9 items, 3 rules, 11 gaps, 12 padding
        assert_eq!(menu_height(&file), 12.0 + 9.0 * ITEM_H + 3.0 * SEP_H + 11.0);
    }

    #[test]
    fn menus_for_rows_tabs_and_empty_space() {
        use crate::places::{Place, PlaceIcon};
        let names = |v: &[Item]| v.iter().filter_map(|i| if let Item::Act { label, .. } = i { Some(*label) } else { None }).collect::<Vec<_>>();
        let cx = MenuCtx { in_trash: false, mode: Mode::Grid, show_hidden: false, sort: SortKey::Size, tabs: 1 };
        let row = |icon| MenuTarget::Place(Place { name: "x".into(), path: "/x".into(), icon, space: None, volume: None });
        let (mut blocks, drives) = crate::udisks::tests::owner_blocks();
        let vols = crate::udisks::volumes(&blocks, &drives);
        let disk = |v: &crate::udisks::Volume| {
            let path = v.mount_point().map(|p| p.to_path_buf()).unwrap_or_default();
            MenuTarget::Place(Place { name: v.name.clone(), path, icon: PlaceIcon::Removable, space: None, volume: Some(Box::new(v.clone())) })
        };
        let locked = vols.iter().find(|v| v.crypto.is_some()).unwrap();
        assert_eq!(names(&menu_items(&disk(locked), &cx)), ["Unlock\u{2026}", "Eject", "Properties"]);
        crate::udisks::tests::unlock_stick(&mut blocks, None);
        let vols2 = crate::udisks::volumes(&blocks, &drives);
        let unlocked = vols2.iter().find(|v| v.crypto.is_some()).unwrap();
        let m = menu_items(&disk(unlocked), &cx);
        assert_eq!(names(&m), ["Open", "Open in new tab", "Lock", "Eject", "Properties"]);
        assert!(!m.windows(2).any(|w| w == [Item::Sep, Item::Sep]), "no double rules");
        let (mut blocks, _) = crate::udisks::tests::owner_blocks();
        crate::udisks::tests::unlock_stick(&mut blocks, Some("/run/media/u/KEYS"));
        let vols3 = crate::udisks::volumes(&blocks, &drives);
        let mounted = vols3.iter().find(|v| v.crypto.is_some()).unwrap();
        assert_eq!(names(&menu_items(&disk(mounted), &cx)), ["Open", "Open in new tab", "Open terminal here", "Unmount", "Lock", "Eject", "Copy mount path", "Properties"]);
        // without UDisks, or a system partition (the system, buildfs): never offered for unmounting
        for t in [row(PlaceIcon::Removable), row(PlaceIcon::Drive), disk(vols.iter().find(|v| v.name == "buildfs").unwrap())] {
            let fixed = names(&menu_items(&t, &cx));
            assert!(!fixed.contains(&"Unmount") && !fixed.contains(&"Eject") && !fixed.contains(&"Lock") && fixed.contains(&"Properties"));
        }
        assert_eq!(names(&menu_items(&row(PlaceIcon::Downloads), &cx))[3], "Copy path");
        let trash = menu_items(&row(PlaceIcon::Trash), &cx);
        assert!(matches!(trash.last(), Some(Item::Act { action: MenuAction::EmptyTrash, danger: true, .. })));
        // empty space: the sort lines, the current one checked
        let bg = menu_items(&MenuTarget::Background, &cx);
        let checked: Vec<&str> = bg.iter().filter_map(|i| if let Item::Act { glyph, label, .. } = i { (*glyph == glyph::CHECK).then_some(*label) } else { None }).collect();
        assert_eq!(checked, ["Sort by size"]);
        assert!(!names(&bg).contains(&"Empty Trash"));
        assert!(names(&menu_items(&MenuTarget::Background, &MenuCtx { in_trash: true, ..cx })).contains(&"Empty Trash"));
        // one tab cannot be closed
        assert!(!names(&menu_items(&MenuTarget::Tab(0), &cx)).contains(&"Close tab"));
        assert!(names(&menu_items(&MenuTarget::Tab(0), &MenuCtx { tabs: 2, ..cx })).contains(&"Close other tabs"));
    }

    #[test]
    fn menu_flips_at_the_edges() {
        let w = (1180.0, 740.0);
        assert_eq!(menu_origin(Point::new(700.0, 100.0), (240.0, 350.0), w), Point::new(700.0, 100.0));
        assert_eq!(menu_origin(Point::new(1000.0, 100.0), (240.0, 350.0), w), Point::new(760.0, 100.0));
        assert_eq!(menu_origin(Point::new(500.0, 600.0), (240.0, 350.0), w), Point::new(500.0, 250.0));
        assert_eq!(menu_origin(Point::new(100.0, 300.0), (240.0, 900.0), w).y, 4.0, "taller than the window: from the top");
    }

    #[test]
    fn progress_line() {
        let gb = 1_000_000_000;
        assert_eq!(progress_text(1_200_000_000, 3_400_000_000, 1, 3, Duration::from_secs(26), false), "1.2 GB of 3.4 GB \u{b7} 48 s left");
        assert_eq!(progress_text(gb, 10 * gb, 0, 1, Duration::from_secs(60), false), "1 GB of 10 GB \u{b7} 9 min left");
        assert_eq!(progress_text(0, 0, 0, 0, Duration::ZERO, true), "Preparing\u{2026}");
        assert_eq!(progress_text(0, 0, 2, 5, Duration::ZERO, false), "2 of 5 items");
    }
}
