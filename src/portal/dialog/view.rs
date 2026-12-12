//! The dialog's window (§6, 940 × 600): header 52 (close button only, the asking app's tile, title and name),
//! toolbar 44 (back / forward, crumbs, search 190, list / grid, New folder), sidebar 184, the list (or grid), the
//! preview 220 in the Open variants, and the footer 68 under a hairline. Files' pieces where Files has them.
use super::update::{Msg, NAME_ID};
use super::{accept_label, ChooserUi, Variant};
use crate::app::{App, Message};
use crate::ui::file_view::{self, ChooserLook, Mode};
use crate::ui::tiles;
use crate::view::header::{self, Bar};
use crate::view::style::{bg, icon_button, label, medium, semibold};
use crate::view::{info_panel, sidebar};
use iced::widget::{button, checkbox, column, container, mouse_area, opaque, pick_list, row, stack, text, text_input, Row, Space};
use iced::{border, Alignment, Background, Border, Color, Element, Length, Padding, Shadow, Theme};
use minice_glass::fonts::{MONO, SEMIBOLD};
use minice_glass::{frame, glyph, titlebar, Slot, Tokens};

const FOOTER_H: f32 = 68.0;
const PREVIEW_W: f32 = 220.0;

/// A footer list item: an index and what it shows.
#[derive(Clone, Debug, PartialEq)]
struct Item(usize, String);

impl std::fmt::Display for Item {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}

fn c(m: Msg) -> Message {
    Message::Chooser(m)
}

/// A pill button of the footer: Cancel on `field`, the accent button, the sheet's buttons. `min_w`: a short caption
/// gets more padding (an estimate of 14 px Geist, ~7.8 px a character).
#[allow(clippy::too_many_arguments)]
fn pill<'a>(caption: String, msg: Option<Message>, fill: Color, ink: Color, strong: bool, pad: f32, min_w: f32, t: &Tokens) -> Element<'a, Message> {
    let hover = minice_glass::color::over(t.white(0.08), fill);
    let est = caption.chars().count() as f32 * 7.8;
    let pad = pad.max(((min_w - est) / 2.0).floor());
    let txt = if strong { semibold(caption, 14.0, ink) } else { medium(caption, 14.0, ink) };
    let off = msg.is_none();
    let b = button(container(txt).center_y(36).padding([0.0, pad]))
        .height(36)
        .padding(0)
        .style(move |_: &Theme, st| button::Style {
            background: bg(if off {
                Color { a: fill.a * 0.45, ..fill }
            } else if matches!(st, button::Status::Hovered | button::Status::Pressed) {
                hover
            } else {
                fill
            }),
            text_color: ink,
            border: border::rounded(18),
            shadow: Shadow::default(),
            snap: true,
        });
    match msg {
        Some(m) => b.on_press(m).into(),
        None => b.into(),
    }
}

/// The field look of the footer (36 high, radius 10, `field`), around any content.
fn field_box<'a>(content: impl Into<Element<'a, Message>>, ring: Option<Color>, t: &Tokens) -> container::Container<'a, Message> {
    let fill = t.field;
    container(content).height(36).center_y(36).padding([0, 12]).style(move |_| container::Style {
        background: bg(fill),
        border: Border { radius: 10.0.into(), width: if ring.is_some() { 1.5 } else { 0.0 }, color: ring.unwrap_or(Color::TRANSPARENT) },
        ..Default::default()
    })
}

fn list_style(t: &Tokens) -> impl Fn(&Theme, pick_list::Status) -> pick_list::Style + 'static {
    let (fill, ink, muted, hover) = (t.field, t.ink, t.muted, t.white(0.11));
    move |_, st| pick_list::Style {
        text_color: ink,
        placeholder_color: muted,
        handle_color: muted,
        background: Background::Color(if matches!(st, pick_list::Status::Hovered | pick_list::Status::Opened { .. }) { minice_glass::color::over(hover, fill) } else { fill }),
        border: Border { radius: 10.0.into(), width: 0.0, color: Color::TRANSPARENT },
    }
}

fn menu_style(t: &Tokens) -> impl Fn(&Theme) -> iced::overlay::menu::Style + 'static {
    let (menu, ink, plate, edge) = (t.menu, t.ink, t.white(0.11), t.white(0.12));
    move |_| iced::overlay::menu::Style {
        background: Background::Color(menu),
        border: Border { radius: 12.0.into(), width: 1.0, color: edge },
        text_color: ink,
        selected_text_color: ink,
        selected_background: Background::Color(plate),
        shadow: Shadow { color: Color { a: 0.5, ..Color::BLACK }, offset: iced::Vector::new(0.0, 12.0), blur_radius: 32.0 },
    }
}

impl App {
    pub fn chooser_view(&self) -> Element<'_, Message> {
        let ui = self.chooser.as_deref().expect("chooser mode");
        let t = &self.glass.tokens;
        let main = column![
            frame::drag_region(self.chooser_header(ui), Message::DragWindow, Message::DragWindow, None),
            self.chooser_toolbar(ui),
            self.chooser_body(ui),
            self.chooser_footer(ui),
        ];
        let mut layers: Vec<Element<'_, Message>> = vec![main.into()];
        // Files' overlays that a chooser uses: the inline name field of a new folder
        layers.extend(crate::view::overlays::view(self, std::time::Instant::now()));
        if let Some(target) = &ui.replace {
            layers.push(self.replace_sheet(ui, target, t));
        }
        let all = stack(layers).width(Length::Fill).height(Length::Fill);
        // §6 motion: the dialog rises 10 px and scales from 96 % as it opens (none with reduced motion)
        let risen = self.motion.risen(minice_glass::motion::reduced(), std::time::Instant::now());
        minice_glass::rise::rise(frame::glass_frame(all, self.glass.frame_look(), Message::Resize), risen).into()
    }

    fn chooser_header<'a>(&'a self, ui: &'a ChooserUi) -> Element<'a, Message> {
        let g = &self.glass;
        let t = &g.tokens;
        let close_left = g.plan.left.contains(&Slot::Close);
        let close = || -> Element<'a, Message> { titlebar::window_buttons(&[Slot::Close], g.style, t, g.active, Message::Win).into() };
        let tile: Element<'a, Message> = match ui.asker.icon.as_ref() {
            Some(p) => titlebar::tile(t, "silver", "", 26.0, 8.0, 14.0, true).icon(titlebar::TileIcon::from_path(p.clone()), 18.0).into(),
            None => titlebar::tile(t, "lavender", glyph::FOLDER, 26.0, 8.0, 14.0, true).into(),
        };
        let mut r = Row::new().spacing(10).align_y(Alignment::Center).height(52);
        if close_left {
            r = r.push(close());
        }
        r = r.push(tile).push(text(ui.title()).size(15).font(SEMIBOLD).color(t.ink).wrapping(text::Wrapping::None));
        if !ui.asker.name.is_empty() {
            r = r.push(label(ui.asker.name.clone(), 13.0, t.muted));
        }
        r = r.push(Space::new().width(Length::Fill));
        if !close_left {
            r = r.push(close());
        }
        let pad = if close_left { Padding { top: 0.0, right: 16.0, bottom: 0.0, left: 12.0 } } else { Padding { top: 0.0, right: 12.0, bottom: 0.0, left: 16.0 } };
        container(r).padding(pad).width(Length::Fill).into()
    }

    fn chooser_toolbar<'a>(&'a self, ui: &'a ChooserUi) -> Element<'a, Message> {
        let t = &self.glass.tokens;
        let dim = Color { a: t.ink.a * 0.35, ..t.ink };
        let back = icon_button(glyph::BACK, 18.0, 1.6, if self.can_back() { t.ink } else { dim }, self.can_back().then_some(Message::Back), 32.0, None, t);
        let fwd = icon_button(glyph::FORWARD, 18.0, 1.6, if self.can_forward() { t.ink } else { dim }, self.can_forward().then_some(Message::Forward), 32.0, None, t);
        let create = ui.variant.can_create();
        let room = (self.win_size.width.max(super::W) - 24.0 - 64.0 - 190.0 - 66.0 - if create { 40.0 } else { 0.0 } - 5.0 * 8.0 - 40.0).max(120.0);
        let mut r = row![back, fwd, header::location(self, Bar::CHOOSER, room), header::search(self, Bar::CHOOSER), header::view_switch(self, Bar::CHOOSER)].spacing(8).align_y(Alignment::Center);
        if create {
            r = r.push(icon_button(glyph::NEW_FOLDER, 18.0, 1.6, t.ink, Some(c(Msg::NewFolder)), 32.0, Some(t.field), t));
        }
        container(r).height(44).padding(Padding { top: 0.0, right: 12.0, bottom: 8.0, left: 12.0 }).center_y(44).width(Length::Fill).into()
    }

    fn chooser_body<'a>(&'a self, ui: &'a ChooserUi) -> Element<'a, Message> {
        let t = &self.glass.tokens;
        let look = ChooserLook { disabled: &ui.disabled, checks: ui.variant == Variant::OpenMany, counts: &ui.counts };
        let tile = if self.mode == Mode::Grid { 52.0 } else { file_view::TILE };
        let fv = file_view::file_view(&self.listing, t, &self.thumbs, &self.specials, self.mode, tile, self.geom.clone(), Message::View)
            .focused(self.glass.active)
            .reveal(self.reveal.0, self.reveal.1)
            .renaming(self.renaming.as_ref().map(|r| r.0))
            .chooser(look);
        let mut pane_layers: Vec<Element<'a, Message>> = vec![fv.into()];
        let empty = if let Some(e) = &self.listing.error {
            Some(format!("Can't open this folder: {e}"))
        } else if self.listing.complete && self.listing.order.is_empty() {
            Some(if self.search.is_empty() { "Empty folder".to_string() } else { "No matches".to_string() })
        } else {
            None
        };
        if let Some(m) = empty {
            let top = if self.mode == Mode::List { 34.0 } else { 0.0 };
            pane_layers.push(container(label(m, 13.0, t.muted)).padding(Padding { top, ..Default::default() }).center(Length::Fill).into());
        }
        let (view_c, ring) = (t.view, t.white(0.05));
        let pane = container(stack(pane_layers).width(Length::Fill).height(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .clip(true)
            .style(move |_| container::Style { background: bg(view_c), border: Border { radius: 16.0.into(), width: 1.0, color: ring }, ..Default::default() });
        let mut r = row![sidebar::chooser_view(self), pane].spacing(10).height(Length::Fill);
        if ui.variant.has_preview() {
            r = r.push(self.chooser_preview(ui));
        }
        container(r).padding([0, 12]).height(Length::Fill).into()
    }

    fn chooser_preview<'a>(&'a self, ui: &'a ChooserUi) -> Element<'a, Message> {
        let t = &self.glass.tokens;
        let (path, kind) = self.info_target();
        let info = self.info.as_ref().filter(|i| i.path == path);
        let is_dir = info.map(|i| i.is_dir).unwrap_or(kind == crate::kind::Kind::Folder);
        let name = if path == self.listing.dir { self.title() } else { path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() };
        let boxed = info_panel::preview_box(self, &path, kind, &name, is_dir, info, 150.0, (72.0, 22.0, 32.0), 1.0);
        let n = self.chooser_selection().files.len();
        let boxed: Element<'a, Message> = if ui.variant == Variant::OpenMany && n > 1 {
            let (shade, ink) = (Color { a: 0.55, ..Color::BLACK }, t.ink);
            let badge = container(medium(format!("{n} selected"), 12.0, ink)).padding([4, 10]).style(move |_| container::Style { background: bg(shade), border: border::rounded(999), ..Default::default() });
            stack![boxed, container(badge).align_right(Length::Fill).align_bottom(150).padding(10)].into()
        } else {
            boxed
        };
        let meta = if crate::recent::is_dir(&path) {
            // the Recent place itself: how many it lists
            match self.listing.order.len() {
                1 => "1 item".to_string(),
                n => format!("{n} items"),
            }
        } else if is_dir {
            match info.and_then(|i| i.items) {
                Some(1) => "1 item".to_string(),
                Some(n) => format!("{n} items"),
                None => String::new(),
            }
        } else {
            let mut m = kind.label_for(&name, false);
            if let Some(s) = info.and_then(|i| i.size) {
                m = format!("{m} \u{b7} {}", crate::places::human_size(s));
            }
            if let Some((w, h)) = info.and_then(|i| i.dims) {
                m = format!("{m} \u{b7} {w} \u{d7} {h}");
            }
            m
        };
        let words = column![semibold(name, 14.0, t.ink).wrapping(text::Wrapping::WordOrGlyph), label(meta, 12.0, t.muted)].spacing(3).padding([0, 2]);
        container(column![boxed, words].spacing(12)).width(PREVIEW_W).height(Length::Fill).into()
    }

    fn chooser_footer<'a>(&'a self, ui: &'a ChooserUi) -> Element<'a, Message> {
        let t = &self.glass.tokens;
        let sel = self.chooser_selection();
        let home = crate::ops::trash::home_dir();
        let mut r = Row::new().spacing(10).align_y(Alignment::Center);
        match ui.variant {
            Variant::Save => {
                let input = text_input("Name", &ui.name).id(NAME_ID).on_input(|s| c(Msg::Name(s))).on_submit(c(Msg::Accept)).size(14).padding(0).width(Length::Fill).style(field_input(t));
                r = r.push(label("Name", 13.0, t.muted)).push(field_box(input, Some(t.accent), t).width(Length::Fill));
            }
            Variant::OpenMany => {
                let count = if sel.files.is_empty() { "Nothing selected".to_string() } else { format!("{} selected", sel.files.len()) };
                let mut chips = Row::new().spacing(6).align_y(Alignment::Center).push(medium(count, 13.0, t.ink));
                for p in sel.files.iter().take(2) {
                    chips = chips.push(chip(p, t));
                }
                if sel.files.len() > 2 {
                    chips = chips.push(label(format!("+{}", sel.files.len() - 2), 12.0, t.muted));
                }
                r = r.push(container(chips).width(Length::Fill).clip(true));
            }
            Variant::Folder | Variant::SaveMany => {
                let target = sel.folder.clone().unwrap_or_else(|| self.listing.dir.clone());
                // in Recent nothing is the folder until one is selected
                let (shown, ink) = if crate::recent::is_dir(&target) { ("Select a folder".to_string(), t.muted) } else { (super::tilde(&target, &home), t.ink) };
                let path = row![glyph::icon(glyph::FOLDER, 16.0, 1.6, t.muted), text(shown).size(13).font(MONO).color(ink).wrapping(text::Wrapping::None)].spacing(8).align_y(Alignment::Center);
                if ui.variant == Variant::SaveMany {
                    r = r.push(save_many_tiles(ui, t)).push(label(save_many_label(ui), 13.0, t.muted));
                } else {
                    r = r.push(label("Folder", 13.0, t.muted));
                }
                r = r.push(field_box(container(path).clip(true), None, t).width(Length::Fill));
            }
            Variant::Open => {
                r = r.push(Space::new().width(Length::Fill));
            }
        }
        // the app's extra controls, left of the type list
        for (i, ch) in ui.req.choices.iter().enumerate() {
            let value = ui.choices.get(i).cloned().unwrap_or_default();
            if ch.is_check_box() {
                let on = value == "true";
                let (accent, ring, on_accent, ink) = (t.accent, t.white(0.32), t.on_accent, t.ink);
                r = r.push(
                    checkbox(on)
                        .label(ch.label.clone())
                        .on_toggle(move |b| c(Msg::Choice(i, if b { "true".into() } else { "false".into() })))
                        .size(18)
                        .text_size(13)
                        .style(move |_: &Theme, _| checkbox::Style {
                            background: Background::Color(if on { accent } else { Color::TRANSPARENT }),
                            icon_color: on_accent,
                            border: Border { radius: 6.0.into(), width: if on { 0.0 } else { 1.5 }, color: ring },
                            text_color: Some(ink),
                        }),
                );
            } else {
                let items: Vec<Item> = ch.options.iter().enumerate().map(|(k, (_, l))| Item(k, l.clone())).collect();
                let cur = ch.options.iter().position(|(id, _)| *id == value).and_then(|k| items.get(k).cloned());
                let ids: Vec<String> = ch.options.iter().map(|(id, _)| id.clone()).collect();
                r = r.push(
                    pick_list(items, cur, move |it: Item| c(Msg::Choice(i, ids[it.0].clone())))
                        .placeholder(ch.label.clone())
                        .text_size(13)
                        .padding(Padding { top: 0.0, right: 10.0, bottom: 0.0, left: 12.0 })
                        .width(150)
                        .style(list_style(t))
                        .menu_style(menu_style(t)),
                );
            }
        }
        if ui.variant.has_types() && !ui.req.filters.is_empty() {
            let items: Vec<Item> = ui.req.filters.iter().enumerate().map(|(i, f)| Item(i, f.name.clone())).collect();
            let cur = ui.filter.and_then(|i| items.get(i).cloned());
            r = r.push(
                container(
                    pick_list(items, cur, |it: Item| c(Msg::Filter(it.0)))
                        .placeholder("All files")
                        .text_size(13)
                        .padding(Padding { top: 9.0, right: 10.0, bottom: 9.0, left: 12.0 })
                        .width(180)
                        .style(list_style(t))
                        .menu_style(menu_style(t)),
                )
                .height(36)
                .center_y(36),
            );
        }
        let (caption, off) = accept_label(&ui.req, ui.variant, &self.listing.dir, &sel, &ui.name);
        r = r.push(pill("Cancel".into(), Some(c(Msg::Cancel)), t.field, t.ink, false, 18.0, 0.0, t));
        r = r.push(pill(caption, (!off).then(|| c(Msg::Accept)), t.accent, t.on_accent, true, 20.0, 96.0, t));
        let rule = t.white(0.06);
        column![
            Space::new().height(10),
            container(Space::new()).width(Length::Fill).height(1).style(move |_| container::Style { background: bg(rule), ..Default::default() }),
            container(r).height(FOOTER_H - 1.0).padding([0, 16]).center_y(FOOTER_H - 1.0).width(Length::Fill),
        ]
        .into()
    }

    fn replace_sheet<'a>(&'a self, _ui: &'a ChooserUi, target: &std::path::Path, t: &Tokens) -> Element<'a, Message> {
        let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let place = target.parent().map(|p| self.dir_name(p)).unwrap_or_else(|| "/".into());
        let warn = titlebar::tile(t, "honey", glyph::WARNING, 40.0, 12.0, 20.0, false);
        let title = text(format!("Replace \u{201C}{name}\u{201D}?")).size(16).font(SEMIBOLD).color(t.ink).wrapping(text::Wrapping::WordOrGlyph).line_height(1.35);
        let body = text(format!("A file with this name already exists in {place}. Replacing it overwrites its contents.")).size(14).color(t.muted).line_height(1.5).wrapping(text::Wrapping::WordOrGlyph);
        let danger_ink = Color::from_rgb8(0x1a, 0x0b, 0x0e);
        let buttons = row![
            Space::new().width(Length::Fill),
            pill("Cancel".into(), Some(c(Msg::Replace(false))), t.field, t.ink, false, 16.0, 0.0, t),
            pill("Replace".into(), Some(c(Msg::Replace(true))), t.danger, danger_ink, true, 16.0, 0.0, t),
        ]
        .spacing(8);
        let card_bg = minice_glass::color::over(t.white(0.05), t.clay);
        let card = container(column![row![warn, title].spacing(12).align_y(Alignment::Center), body, buttons].spacing(16))
            .padding(20)
            .width(400)
            .style(move |_| container::Style {
                background: bg(card_bg),
                border: Border { radius: 22.0.into(), width: 1.0, color: Color { a: 0.12, ..Color::WHITE } },
                shadow: Shadow { color: Color::from_rgba8(4, 5, 8, 0.8), offset: iced::Vector::new(0.0, 24.0), blur_radius: 60.0 },
                ..Default::default()
            });
        let dim = Color { a: 0.25, ..Color::BLACK };
        let r = self.glass.radius();
        opaque(mouse_area(container(card).center(Length::Fill).style(move |_| container::Style { background: bg(dim), border: border::rounded(r), ..Default::default() })).on_press(c(Msg::Replace(false))))
    }
}

fn field_input(t: &Tokens) -> impl Fn(&Theme, text_input::Status) -> text_input::Style + 'static {
    let (ink, muted, accent) = (t.ink, t.muted, t.accent);
    move |_, _| text_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        icon: muted,
        placeholder: Color { a: muted.a * 0.8, ..muted },
        value: ink,
        selection: Color { a: 0.3, ..accent },
    }
}

/// A removable chip: the file's name and a ×.
fn chip<'a>(p: &std::path::Path, t: &Tokens) -> Element<'a, Message> {
    let mut name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // 170 wide at most: ~20 characters of 12 px Geist, then an ellipsis
    if name.chars().count() > 20 {
        name = name.chars().take(19).collect::<String>() + "\u{2026}";
    }
    let (fill, muted) = (t.field, t.muted);
    let x = button(glyph::icon(glyph::CLOSE, 12.0, 1.8, muted)).padding(2).on_press(c(Msg::Unpick(p.to_path_buf()))).style(|_: &Theme, _| button::Style::default());
    container(row![label(name, 12.0, t.ink).width(Length::Shrink), x].spacing(6).align_y(Alignment::Center))
        .height(28)
        .max_width(170)
        .center_y(28)
        .padding(Padding { top: 0.0, right: 6.0, bottom: 0.0, left: 10.0 })
        .clip(true)
        .style(move |_| container::Style { background: bg(fill), border: border::rounded(999), ..Default::default() })
        .into()
}

/// "4 photos to" / "3 files to".
fn save_many_label(ui: &ChooserUi) -> String {
    let files = match &ui.req.mode {
        crate::portal::request::Mode::SaveFiles { files } => files.clone(),
        _ => Vec::new(),
    };
    let images = !files.is_empty() && files.iter().all(|f| crate::kind::from_name(&f.to_string_lossy()) == Some(crate::kind::Kind::Image));
    let n = files.len();
    match (n, images) {
        (1, true) => "1 photo to".into(),
        (1, false) => "1 file to".into(),
        (n, true) => format!("{n} photos to"),
        (n, false) => format!("{n} files to"),
    }
}

/// The first three files' tiles, overlapping (the mockup's stack of thumbnails).
fn save_many_tiles<'a>(ui: &ChooserUi, t: &Tokens) -> Element<'a, Message> {
    let files = match &ui.req.mode {
        crate::portal::request::Mode::SaveFiles { files } => files.clone(),
        _ => Vec::new(),
    };
    let mut layers: Vec<Element<'a, Message>> = Vec::new();
    for (i, f) in files.iter().take(3).enumerate() {
        let name = f.to_string_lossy().into_owned();
        let kind = crate::kind::from_name(&name).unwrap_or(crate::kind::Kind::Generic);
        let (hue, g) = tiles::tile(kind, &name, false, tiles::Special::None);
        let tile: Element<'a, Message> = titlebar::tile(t, hue, g, 30.0, 9.0, 14.0, true).into();
        layers.push(container(tile).padding(Padding { left: i as f32 * 18.0, ..Default::default() }).into());
    }
    let w = 30.0 + 18.0 * (files.len().min(3).saturating_sub(1)) as f32;
    stack(layers).width(w).height(30).into()
}
