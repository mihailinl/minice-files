//! The Properties window (not designed in the handoff; drawn in its language): a floating card over the dimmed
//! window with the item's tile, name and kind, a disk's usage bar, the facts as label / value rows (paths and ids in
//! JetBrains Mono), and Close. Esc or a click outside closes it.
use crate::lang::tr;
use super::style::{bg, floating, label, pill, semibold};
use crate::app::{App, Message};
use crate::kind::Kind;
use crate::properties::{usage_line, Props, Target};
use crate::ui::tiles;
use iced::widget::{column, container, mouse_area, opaque, row, text, Column, Space};
use iced::{border, Alignment, Color, Element, Length};
use minice_glass::{fonts, glyph, titlebar};

pub const CARD_W: f32 = 440.0;
const LABEL_W: f32 = 112.0;

pub fn view<'a>(app: &'a App, p: &'a Props) -> Element<'a, Message> {
    let t = &app.glass.tokens;
    let (hue, g) = match &p.target {
        Target::Disk { volume: Some(v), .. } if v.state == crate::udisks::VolState::Locked => ("silver", glyph::LOCK),
        Target::Disk { mount, volume, .. } => ("silver", if mount.starts_with("/run/media") || mount.starts_with("/media") || volume.as_ref().is_some_and(|v| v.removable) { glyph::USB } else { glyph::DRIVE }),
        Target::Paths(paths) if paths.len() > 1 => ("silver", glyph::COPY),
        Target::Paths(_) if p.kind == Kind::Folder || p.is_dir => tiles::tile(Kind::Folder, &p.title, true, tiles::Special::None),
        Target::Paths(_) => tiles::tile(p.kind, &p.title, false, tiles::Special::None),
    };
    let tile = titlebar::tile(t, hue, g, 52.0, 15.0, 24.0, true);
    let head = row![tile, column![semibold(p.title.as_str(), 16.0, t.ink).wrapping(text::Wrapping::WordOrGlyph), label(p.subtitle.as_str(), 12.0, t.muted)].spacing(3)].spacing(14).align_y(Alignment::Center);
    let mut col = Column::new().spacing(16).push(head);
    if let Some((used, total)) = p.usage {
        col = col.push(usage_bar(used, total, super::style::meter_fill(t, crate::places::nearly_full(used, total)), t.white(0.10)));
        col = col.push(label(usage_line(used, total), 12.0, t.muted));
    }
    let rule = t.white(0.08);
    col = col.push(container(Space::new()).width(Length::Fill).height(1).style(move |_| container::Style { background: bg(rule), ..Default::default() }));
    let mut facts = Column::new().spacing(9);
    for f in &p.facts {
        let value = text(f.value.as_str()).size(if f.mono { 12.0 } else { 13.0 }).font(if f.mono { fonts::MONO } else { fonts::SANS }).color(t.ink).wrapping(text::Wrapping::WordOrGlyph).width(Length::Fill);
        facts = facts.push(row![label(f.label, 13.0, t.muted).width(LABEL_W), value].spacing(12).align_y(Alignment::Start));
    }
    col = col.push(facts);
    col = col.push(row![Space::new().width(Length::Fill), container(pill(tr("Close").into(), Message::CloseProps, t.field, t.ink, false, true, t)).width(110)]);
    let style = floating(t, 22.0);
    let card = opaque(container(col).padding(22).width(CARD_W).style(move |_| style));
    let dim = Color { a: 0.35, ..Color::BLACK };
    let r = app.glass.radius();
    // the card is opaque, so only a click beside it reaches the area and closes
    let area = container(card).center(Length::Fill).style(move |_| container::Style { background: bg(dim), border: border::rounded(r), ..Default::default() });
    opaque(mouse_area(area).on_press(Message::CloseProps).on_right_press(Message::CloseProps))
}

/// The disk's usage: 8 high, the used part in `fill` (the accent, red when nearly full) on the track.
fn usage_bar<'a>(used: u64, total: u64, fill: Color, track: Color) -> Element<'a, Message> {
    let f = if total > 0 { (used as f64 / total as f64).clamp(0.0, 1.0) } else { 0.0 };
    let part = |w: u16, c: Color| container(Space::new()).width(Length::FillPortion(w.max(1))).height(8).style(move |_| container::Style { background: bg(c), border: border::rounded(4), ..Default::default() });
    row![part((f * 1000.0) as u16, fill), part(((1.0 - f) * 1000.0) as u16, track)].spacing(3).into()
}
