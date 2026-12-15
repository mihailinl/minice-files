//! The sidebar (218 wide): Places, Devices with a 3 px usage meter, Network, and the Trash pinned to the bottom. The
//! active row has a white 11 % plate and an accent glyph. [`rows`] gives the same rows' positions for drop hit tests.
use crate::lang::tr;
use super::style::{bg, label};
use crate::app::{App, Message};
use crate::places::Place;
use crate::ui::tiles::place_glyph;
use crate::ui::{BODY_PAD, HEADER_H, SIDEBAR_W, TABS_H};
use iced::widget::{button, column, container, row, Column, Space};
use iced::{border, Alignment, Border, Color, Element, Length, Padding, Shadow, Theme};
use minice_glass::glyph;

const FIRST_LABEL_H: f32 = 28.0;
const LABEL_H: f32 = 36.0;
const ROW_H: f32 = 32.0;
const DEVICE_H: f32 = 40.0;
const GAP: f32 = 1.0;
/// The column's bottom padding.
const PAD_B: f32 = 4.0;

/// (window y of the row's top, row height, place) for every row, in drawing order.
pub fn rows(app: &App) -> Vec<(f32, f32, &Place)> {
    let mut y = HEADER_H + TABS_H + FIRST_LABEL_H;
    let mut out = Vec::new();
    for p in &app.places {
        out.push((y, ROW_H, p));
        y += ROW_H + GAP;
    }
    if !app.devices.is_empty() {
        y += LABEL_H;
        for p in &app.devices {
            out.push((y, DEVICE_H, p));
            y += DEVICE_H + GAP;
        }
    }
    if !app.network.is_empty() {
        y += LABEL_H;
        for p in &app.network {
            out.push((y, ROW_H, p));
            y += ROW_H + GAP;
        }
    }
    out
}

/// The Trash row's top (window y): pinned above the bottom padding.
pub fn trash_y(app: &App) -> f32 {
    app.win_size.height - BODY_PAD - PAD_B - ROW_H
}

fn section<'a>(title: &'a str, first: bool, muted: Color) -> Element<'a, Message> {
    container(label(title, 12.0, muted)).height(if first { FIRST_LABEL_H } else { LABEL_H }).padding(Padding { top: if first { 4.0 } else { 12.0 }, right: 10.0, bottom: 6.0, left: 10.0 }).into()
}

/// What a Devices row shows under its name: the usage meter (fraction used, nearly full) or, for a disk that is not
/// mounted, a caption ("Locked · 30.8 GB").
enum Under {
    Meter(f32, bool),
    Caption(String),
}

fn under(p: &Place) -> Under {
    if let Some(v) = p.volume.as_ref().filter(|_| p.needs_mount()) {
        let state = if v.state == crate::udisks::VolState::Locked { tr("Locked") } else { tr("Not mounted") };
        return Under::Caption(format!("{state} \u{b7} {}", crate::places::human_size(v.size)));
    }
    let (used, total) = p.space.map(|(free, total)| (total.saturating_sub(free), total)).unwrap_or((0, 0));
    let f = if total > 0 { used as f32 / total as f32 } else { 0.0 };
    Under::Meter(f.clamp(0.0, 1.0), crate::places::nearly_full(used, total))
}

fn place_row<'a>(app: &'a App, p: &'a Place, h: f32, under: Option<Under>) -> Element<'a, Message> {
    let chooser = app.chooser.is_some();
    let t = &app.glass.tokens;
    let current = !p.path.as_os_str().is_empty() && app.listing.dir == p.path;
    let target = app.drag.as_ref().map(|d| d.pos).or(app.drop_hover).is_some_and(|pos| {
        pos.x <= SIDEBAR_W && rows(app).iter().chain(std::iter::once(&(trash_y(app), ROW_H, &app.trash_place))).any(|(y, rh, pl)| !pl.path.as_os_str().is_empty() && pl.path == p.path && pos.y >= *y && pos.y < *y + *rh)
    });
    let icon_c = if current { t.accent } else { t.muted };
    let name = label(p.name.as_str(), 14.0, t.ink).width(Length::Fill);
    let text: Element<'_, Message> = match under {
        Some(Under::Caption(c)) => column![name, label(c, 11.0, t.muted)].spacing(1).width(Length::Fill).into(),
        Some(Under::Meter(f, full)) => {
            let (fill, track) = (super::style::meter_fill(t, full), t.white(0.10));
            let bar = row![
                container(Space::new()).width(Length::FillPortion(((f * 1000.0) as u16).max(1))).height(3).style(move |_| container::Style { background: bg(fill), border: border::rounded(2), ..Default::default() }),
                container(Space::new()).width(Length::FillPortion((((1.0 - f) * 1000.0) as u16).max(1))).height(3).style(move |_| container::Style { background: bg(track), border: border::rounded(2), ..Default::default() }),
            ];
            column![name, bar].spacing(4).width(Length::Fill).into()
        }
        None => name.into(),
    };
    let locked = p.volume.as_ref().is_some_and(|v| v.state == crate::udisks::VolState::Locked);
    let content = row![glyph::icon(if locked { glyph::LOCK } else { place_glyph(p.icon) }, 18.0, 1.6, icon_c), text].spacing(10).align_y(Alignment::Center);
    let (plate, hover, accent) = (t.white(0.11), t.white(0.06), t.accent);
    let place = p.clone();
    let row = button(container(content).center_y(Length::Fill).padding([0, 10]))
        .width(Length::Fill)
        .height(h)
        .padding(0)
        .on_press(if p.needs_mount() { Message::OpenVolume(Box::new(p.clone())) } else { Message::Navigate(p.path.clone()) })
        .style(move |_: &Theme, st| button::Style {
            background: if target {
                bg(Color { a: 0.22, ..accent })
            } else if current {
                bg(plate)
            } else if matches!(st, button::Status::Hovered | button::Status::Pressed) {
                bg(hover)
            } else {
                None
            },
            text_color: Color::WHITE,
            border: Border { radius: 10.0.into(), width: if target { 1.0 } else { 0.0 }, color: accent },
            shadow: Shadow::default(),
            snap: true,
        });
    if chooser {
        // the chooser has no place menus
        return row.into();
    }
    crate::ui::right_click::right_click(row, move |at| Message::PlaceMenu(place.clone(), at)).into()
}

/// The chooser's Recent place, when the desktop keeps recent files (`crate::recent`).
static RECENT: std::sync::LazyLock<Option<Place>> = std::sync::LazyLock::new(|| {
    crate::recent::enabled().then(|| Place { name: tr("Recent").into(), path: crate::recent::dir(), icon: crate::places::PlaceIcon::Recent, space: None, volume: None })
});

/// The file chooser's sidebar (§6, 184 wide, rows 34): Recent, Home, Desktop, Documents, Downloads, Pictures,
/// Projects, then Devices (the mounted ones: a dialog does not unlock or mount disks); no Network, no Trash.
pub fn chooser_view(app: &App) -> Element<'_, Message> {
    const CHOOSER_ROW: f32 = 34.0;
    let t = &app.glass.tokens;
    let mut col = Column::new().spacing(GAP).width(Length::Fill);
    use crate::places::PlaceIcon;
    if let Some(recent) = RECENT.as_ref() {
        col = col.push(place_row(app, recent, CHOOSER_ROW, None));
    }
    for p in app.places.iter().filter(|p| !matches!(p.icon, PlaceIcon::Music | PlaceIcon::Videos)) {
        col = col.push(place_row(app, p, CHOOSER_ROW, None));
    }
    let devices: Vec<&Place> = app.devices.iter().filter(|p| !p.needs_mount() && !p.path.as_os_str().is_empty()).collect();
    if !devices.is_empty() {
        col = col.push(container(label(tr("Devices"), 12.0, t.muted).font(minice_glass::fonts::MEDIUM)).padding(Padding { top: 12.0, right: 10.0, bottom: 6.0, left: 10.0 }));
        for p in devices {
            col = col.push(place_row(app, p, CHOOSER_ROW, None));
        }
    }
    container(col).width(184).height(Length::Fill).clip(true).into()
}

pub fn view(app: &App) -> Element<'_, Message> {
    let t = &app.glass.tokens;
    let mut col = Column::new().spacing(GAP).width(Length::Fill);
    col = col.push(section(tr("Places"), true, t.muted));
    for p in &app.places {
        col = col.push(place_row(app, p, ROW_H, None));
    }
    if !app.devices.is_empty() {
        col = col.push(section(tr("Devices"), false, t.muted));
        for p in &app.devices {
            col = col.push(place_row(app, p, DEVICE_H, Some(under(p))));
        }
    }
    if !app.network.is_empty() {
        col = col.push(section(tr("Network"), false, t.muted));
        for p in &app.network {
            col = col.push(place_row(app, p, ROW_H, None));
        }
    }
    col = col.push(Space::new().height(Length::Fill));
    col = col.push(place_row(app, &app.trash_place, ROW_H, None));
    container(col).width(SIDEBAR_W).height(Length::Fill).padding(Padding { top: 0.0, right: 10.0, bottom: PAD_B, left: 10.0 }).clip(true).into()
}
