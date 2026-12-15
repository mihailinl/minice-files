//! The header row (54 high) and the tabs row (34) under it (handoff §2, §4): the app tile and window buttons where
//! the desktop's layout puts them, back / forward, the location capsule with crumbs, search, the grid/list switch and
//! the information panel toggle.
use crate::lang::{tr, trf};
use super::style::{bg, capsule, icon_button, medium, round};
use crate::app::{App, Message, SEARCH_ID};
use crate::location::{LocMsg, LOCATION_ID};
use crate::ops::trash::home_dir;
use crate::ui::file_view::Mode;
use crate::ui::{SIDEBAR_W, TABS_H};
use iced::widget::{button, container, mouse_area, row, stack, text_input, Row, Space};
use iced::{border, mouse, Alignment, Background, Border, Color, Element, Length, Padding, Shadow, Theme};
use minice_glass::{glyph, titlebar, Tokens};
use std::path::{Path, PathBuf};

/// The crumbs of a folder: (name, path) from its root (Home, or `/`) down to it.
pub fn crumbs(dir: &Path, home: &Path, trash_files: &Path) -> Vec<(String, PathBuf)> {
    if crate::recent::is_dir(dir) {
        return vec![(tr("Recent").into(), dir.to_path_buf())];
    }
    let (root, root_name) = if dir.starts_with(trash_files) {
        (trash_files.to_path_buf(), tr("Trash").to_string())
    } else if dir.starts_with(home) {
        (home.to_path_buf(), tr("Home").to_string())
    } else {
        (PathBuf::from("/"), tr("System").to_string())
    };
    let mut v = vec![(root_name, root.clone())];
    let mut cur = root;
    if let Ok(rest) = dir.strip_prefix(&v[0].1) {
        for c in rest.components() {
            cur = cur.join(c);
            v.push((c.as_os_str().to_string_lossy().into_owned(), cur.clone()));
        }
    }
    v
}

/// The crumbs that fit `room` px (the last ones; a leading ellipsis stands for the rest): rough widths of 14 px
/// medium text plus a button's padding and a chevron.
pub fn fit_crumbs(c: &[(String, PathBuf)], room: f32) -> (bool, usize) {
    let width = |s: &str| s.chars().count() as f32 * 8.2 + 16.0 + 16.0;
    let mut used = 0.0;
    let mut first = c.len();
    while first > 0 {
        let w = width(&c[first - 1].0);
        if used + w > room && first < c.len() {
            break;
        }
        used += w;
        first -= 1;
    }
    (first > 0, first)
}

/// The sizes of the location / search / view-switch row: Files' header, or the file chooser's toolbar (§6).
#[derive(Clone, Copy)]
pub struct Bar {
    /// capsule height, crumb text size, crumb button height
    pub h: f32,
    pub text: f32,
    pub crumb_h: f32,
    pub search_w: f32,
    /// a view-switch segment
    pub seg: (f32, f32),
    pub seg_pad: f32,
}

impl Bar {
    pub const FILES: Bar = Bar { h: 34.0, text: 14.0, crumb_h: 26.0, search_w: 210.0, seg: (32.0, 28.0), seg_pad: 3.0 };
    pub const CHOOSER: Bar = Bar { h: 32.0, text: 13.0, crumb_h: 24.0, search_w: 190.0, seg: (30.0, 28.0), seg_pad: 2.0 };
}

/// The location capsule: the place glyph and the crumbs that fit `room` px; a click beside the crumbs (or on the
/// current folder's) turns it into a text field (`crate::location`).
pub fn location(app: &App, bar: Bar, room: f32) -> Element<'_, Message> {
    if let Some(edit) = &app.location {
        return location_field(app, edit, bar);
    }
    let t = &app.glass.tokens;
    let home = home_dir();
    let all = crumbs(&app.listing.dir, &home, &app.trash.home.join("files"));
    let (cut, first) = fit_crumbs(&all, room);
    let mut loc = Row::new().spacing(2).align_y(Alignment::Center).push(glyph::icon(app.location_glyph(), 16.0, 1.6, t.muted)).push(Space::new().width(4));
    if cut {
        loc = loc.push(medium("\u{2026}", bar.text, t.muted)).push(glyph::icon(glyph::CRUMB, 14.0, 1.6, t.muted));
    }
    let n = all.len();
    for (i, (name, path)) in all.into_iter().enumerate().skip(first) {
        let last = i + 1 == n;
        let caption = if last { super::style::semibold(name, bar.text, t.ink) } else { medium(name, bar.text, t.muted) };
        loc = loc.push(round(container(caption).padding([0, 8]), (!last).then(|| Message::Navigate(path)), Length::Shrink, bar.crumb_h, None, t));
        if !last {
            loc = loc.push(glyph::icon(glyph::CRUMB, 14.0, 1.6, t.muted));
        }
    }
    let pad_l = if bar.h < 34.0 { 10.0 } else { 12.0 };
    let capsule = capsule(container(loc).padding(Padding { top: 0.0, right: 6.0, bottom: 0.0, left: pad_l }).center_y(bar.h).clip(true), bar.h, t.field).width(Length::Fill);
    // the crumbs' buttons take their own clicks first
    mouse_area(capsule).on_press(Message::Location(LocMsg::Open)).interaction(mouse::Interaction::Text).into()
}

/// The capsule as a field: the same size and glyph, the path as text, a red ring and hint after an Enter that led
/// nowhere. The field fills the capsule (a click on the glyph stays in it); the glyph and hint lie over it.
fn location_field<'a>(app: &'a App, edit: &'a crate::location::Edit, bar: Bar) -> Element<'a, Message> {
    let t = &app.glass.tokens;
    let (ink, muted, accent, field, danger) = (t.ink, t.muted, t.accent, t.field, t.danger_text);
    let pad_l = if bar.h < 34.0 { 10.0 } else { 12.0 };
    let hint = edit.error.map(|p| p.hint());
    let hint_w = hint.map_or(0.0, |h| h.chars().count() as f32 * (bar.text - 1.0) * 0.56 + 14.0);
    let input = text_input(tr("Type a path"), &edit.text)
        .id(LOCATION_ID)
        .on_input(|s| Message::Location(LocMsg::Input(s)))
        .on_submit(Message::Location(LocMsg::Submit))
        .size(bar.text.max(13.0))
        .padding(Padding { top: 0.0, right: 12.0 + hint_w, bottom: 0.0, left: pad_l + 16.0 + 8.0 })
        .width(Length::Fill)
        .style(move |_: &Theme, _| text_input::Style {
            background: Background::Color(Color::TRANSPARENT),
            border: Border::default(),
            icon: muted,
            placeholder: Color { a: muted.a * 0.8, ..muted },
            value: ink,
            selection: Color { a: 0.45, ..accent },
        });
    let mut over = Row::new().align_y(Alignment::Center).push(Space::new().width(pad_l)).push(glyph::icon(app.location_glyph(), 16.0, 1.6, muted)).push(Space::new().width(Length::Fill));
    if let Some(h) = hint {
        over = over.push(medium(h, bar.text - 1.0, danger)).push(Space::new().width(12));
    }
    let ring = if hint.is_some() { danger } else { accent };
    container(stack![container(input).center_y(bar.h), container(over).center_y(bar.h)])
        .width(Length::Fill)
        .height(bar.h)
        .style(move |_| container::Style { background: bg(field), border: Border { radius: (bar.h / 2.0).into(), width: 1.0, color: ring }, ..Default::default() })
        .into()
}

/// Search: "Search <folder>", an accent ring while it has text.
pub fn search(app: &App, bar: Bar) -> Element<'_, Message> {
    let t = &app.glass.tokens;
    let (ink, muted, accent, field) = (t.ink, t.muted, t.accent, t.field);
    let ring = !app.search.is_empty();
    let input = text_input(&trf("Search {place}", &[("place", &app.title())]), &app.search).id(SEARCH_ID).on_input(Message::Search).size(bar.text.max(13.0)).padding(0).width(Length::Fill).style(move |_: &Theme, _| text_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        icon: muted,
        placeholder: Color { a: muted.a * 0.8, ..muted },
        value: ink,
        selection: Color { a: 0.45, ..accent },
    });
    container(row![glyph::icon(glyph::SEARCH, 16.0, 1.6, muted), input].spacing(8).align_y(Alignment::Center))
        .padding([0, 12])
        .width(bar.search_w)
        .height(bar.h)
        .center_y(bar.h)
        .style(move |_| container::Style { background: bg(field), border: Border { radius: (bar.h / 2.0).into(), width: if ring { 1.0 } else { 0.0 }, color: accent }, ..Default::default() })
        .into()
}

/// The grid / list switch (the chooser puts list first: its default view).
pub fn view_switch(app: &App, bar: Bar) -> Element<'_, Message> {
    let t = &app.glass.tokens;
    let field = t.field;
    let grid = seg(glyph::GRID, app.mode == Mode::Grid, Message::SetMode(Mode::Grid), bar.seg, t);
    let list = seg(glyph::LIST, app.mode == Mode::List, Message::SetMode(Mode::List), bar.seg, t);
    let pair = if app.chooser.is_some() { row![list, grid] } else { row![grid, list] };
    container(pair.spacing(2))
        .padding(bar.seg_pad)
        .style(move |_| container::Style { background: bg(field), border: border::rounded(17), ..Default::default() })
        .into()
}

fn seg<'a>(d: &'static str, on: bool, msg: Message, size: (f32, f32), t: &Tokens) -> Element<'a, Message> {
    let (ink, muted, lit, hover) = (t.ink, t.muted, t.white(0.14), t.white(0.08));
    button(container(glyph::icon(d, 16.0, 1.6, if on { ink } else { muted })).center(Length::Fill))
        .width(size.0)
        .height(size.1)
        .padding(0)
        .on_press(msg)
        .style(move |_: &Theme, st| button::Style {
            background: if on {
                bg(lit)
            } else if matches!(st, button::Status::Hovered) {
                bg(hover)
            } else {
                None
            },
            text_color: ink,
            border: if on { Border { radius: 14.0.into(), width: 1.0, color: Color { a: 0.1, ..Color::WHITE } } } else { border::rounded(14) },
            shadow: Shadow::default(),
            snap: true,
        })
        .into()
}

pub fn view(app: &App) -> Element<'_, Message> {
    let g = &app.glass;
    let t = &g.tokens;
    let tile = titlebar::app_tile(t, "honey", glyph::FOLDER).into();
    let left = titlebar::window_buttons(&g.plan.left, g.style, t, g.active, Message::Win).into();
    let right = titlebar::window_buttons(&g.plan.right, g.style, t, g.active, Message::Win).into();

    let dim = Color { a: t.ink.a * 0.35, ..t.ink };
    let nav = row![
        Space::new().width(4),
        icon_button(glyph::BACK, 18.0, 1.6, if app.can_back() { t.ink } else { dim }, app.can_back().then_some(Message::Back), 32.0, None, t),
        icon_button(glyph::FORWARD, 18.0, 1.6, if app.can_forward() { t.ink } else { dim }, app.can_forward().then_some(Message::Forward), 32.0, None, t),
    ]
    .spacing(2)
    .align_y(Alignment::Center);

    let fixed = 12.0 + 4.0 + 12.0 + 8.0 + 210.0 + 8.0 + 70.0 + 8.0 + 34.0 + 8.0 + 80.0 + 28.0 + 8.0 + 120.0;
    let room = (app.win_size.width.max(900.0) - fixed - titlebar::group_width(g.style, g.plan.left.len() + g.plan.right.len())).max(120.0);
    let loc = location(app, Bar::FILES, room);
    let search = search(app, Bar::FILES);
    let views = view_switch(app, Bar::FILES);
    let info = icon_button(glyph::PANEL, 18.0, 1.6, t.ink, Some(Message::ToggleInfo), 34.0, app.info_open.then(|| t.white(0.12)), t);

    let controls: Vec<Element<'_, Message>> = vec![nav.into(), loc, search, views, info];
    titlebar::arrange(&g.plan, tile, left, right, controls).width(Length::Fill).into()
}

/// The tabs row: capsules with the folder's glyph, its name and a close button, then "+".
pub fn tabs(app: &App) -> Element<'_, Message> {
    let t = &app.glass.tokens;
    let many = app.tabs.list.len() > 1;
    let mut r = Row::new().spacing(4).align_y(Alignment::Center);
    for (i, tab) in app.tabs.list.iter().enumerate() {
        let on = i == app.tabs.active;
        let color = if on { t.ink } else { t.muted };
        let name = app.dir_name(tab.dir());
        let face = row![glyph::icon(app.dir_glyph(tab.dir()), 14.0, 1.7, color), medium(name, 13.0, color)].spacing(7).align_y(Alignment::Center);
        let hover = t.white(0.06);
        let select = button(container(face).center_y(28).padding(Padding { top: 0.0, right: 4.0, bottom: 0.0, left: 8.0 })).height(28).padding(0).on_press(Message::Tab(i)).style(move |_: &Theme, st| button::Style {
            background: if !on && matches!(st, button::Status::Hovered) { bg(hover) } else { None },
            text_color: color,
            border: border::rounded(14),
            shadow: Shadow::default(),
            snap: true,
        });
        let mut cap = row![select].spacing(2).align_y(Alignment::Center);
        if many {
            let x = Color { a: color.a * 0.7, ..color };
            cap = cap.push(icon_button(glyph::CLOSE, 12.0, 1.8, x, Some(Message::CloseTab(i)), 22.0, None, t));
        }
        let lit = t.white(0.12);
        let edge = t.white(0.14);
        let cap = container(cap).height(28).padding(Padding { top: 0.0, right: if many { 3.0 } else { 6.0 }, bottom: 0.0, left: 4.0 }).center_y(28).style(move |_| container::Style {
            background: if on { bg(lit) } else { None },
            border: Border { radius: 14.0.into(), width: if on { 1.0 } else { 0.0 }, color: edge },
            ..Default::default()
        });
        r = r.push(crate::ui::right_click::right_click(cap, move |at| Message::TabMenu(i, at)));
    }
    r = r.push(icon_button(glyph::PLUS, 15.0, 1.7, t.muted, Some(Message::NewTab), 28.0, None, t));
    container(r).height(TABS_H).width(Length::Fill).padding(Padding { top: 0.0, right: 14.0, bottom: 6.0, left: SIDEBAR_W + 8.0 }).align_y(Alignment::Center).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crumbs_from_home_root_and_trash() {
        let h = Path::new("/home/u");
        let tr = Path::new("/home/u/.local/share/Trash/files");
        let c = crumbs(Path::new("/home/u/Projects/astra"), h, tr);
        assert_eq!(c.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), vec!["Home", "Projects", "astra"]);
        assert_eq!(c[1].1, PathBuf::from("/home/u/Projects"));
        let c = crumbs(Path::new("/mnt/Storage"), h, tr);
        assert_eq!(c.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), vec!["System", "mnt", "Storage"]);
        let c = crumbs(Path::new("/home/u/.local/share/Trash/files/old"), h, tr);
        assert_eq!(c.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), vec!["Trash", "old"]);
        assert_eq!(crumbs(h, h, tr).len(), 1);
        assert_eq!(crumbs(&crate::recent::dir(), h, tr), vec![("Recent".to_string(), crate::recent::dir())]);
    }

    #[test]
    fn crumbs_fit_from_the_end() {
        let c: Vec<(String, PathBuf)> = ["Home", "Projects", "astra", "crates", "core"].iter().map(|s| (s.to_string(), PathBuf::from(s))).collect();
        assert_eq!(fit_crumbs(&c, 10_000.0), (false, 0));
        let (cut, first) = fit_crumbs(&c, 150.0);
        assert!(cut && first >= 3, "{first}");
        // the current folder always shows, even when nothing fits
        assert_eq!(fit_crumbs(&c, 1.0), (true, 4));
    }
}
