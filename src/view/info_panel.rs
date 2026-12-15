//! The information panel (270 wide, slides in from the right): a 168 px preview (the big tile, the picture, or the
//! first lines of a text file fading out), the name and kind, the facts, and Open plus a second action.
use crate::lang::{tr, trf, trn};
use super::style::{bg, label, pill, semibold};
use crate::app::{App, MenuAction, Message};
use crate::info::{tilde, Preview};
use crate::places::human_size;
use crate::ui::file_view::date_text;
use crate::ui::tiles;
use crate::ui::INFO_W;
use iced::widget::{column, container, image, row, text, Column, Space};
use iced::{Alignment, Border, Color, Element, Length, Padding};
use minice_glass::fonts::MONO;
use minice_glass::{titlebar, Tokens};

const PREVIEW_H: f32 = 168.0;

fn fact<'a>(k: &'a str, v: String, mono: bool, color: Color, t: &Tokens) -> Element<'a, Message> {
    let value = text(v).size(if mono { 12 } else { 13 }).color(color).align_x(iced::alignment::Horizontal::Right).width(Length::Fill);
    let value = if mono { value.font(MONO) } else { value };
    row![label(k, 13.0, t.muted), value].spacing(12).align_y(Alignment::Center).into()
}

/// The preview box: the picture, the first lines of a text file fading out, or the big tile (`tile` = size, radius,
/// glyph size). Files' panel and the file chooser's preview (§6) both show it. `v` fades it.
#[allow(clippy::too_many_arguments)]
pub fn preview_box<'a>(app: &'a App, path: &std::path::Path, kind: crate::kind::Kind, name: &str, is_dir: bool, info: Option<&'a std::sync::Arc<crate::info::Info>>, height: f32, tile: (f32, f32, f32), v: f32) -> Element<'a, Message> {
    let t = &app.glass.tokens.faded(v);
    let special = app.places.iter().find(|p| p.path == path).and_then(|p| tiles::special_of(p.icon)).unwrap_or(tiles::Special::None);
    let (hue, g) = if crate::recent::is_dir(path) { ("honey", minice_glass::glyph::CLOCK) } else { tiles::tile(kind, name, is_dir, special) };
    let big: Element<'_, Message> = titlebar::tile(t, hue, g, tile.0, tile.1, tile.2, true).into();
    let inner: Element<'_, Message> = match info.map(|i| &i.preview) {
        Some(Preview::Image(h)) => image(h.clone()).width(Length::Fill).height(Length::Fill).content_fit(iced::ContentFit::Cover).border_radius(16.0).opacity(v).into(),
        Some(Preview::Text(lines)) => {
            let mut col = Column::new();
            let fade_from = height * 0.70;
            for (i, l) in lines.iter().enumerate() {
                // a CSS mask from 70 % of the height down: each line fades by where it sits
                let y = 14.0 + i as f32 * 17.6 + 8.8;
                let a = if y < fade_from { 1.0 } else { (1.0 - (y - fade_from) / (height - fade_from)).clamp(0.0, 1.0) };
                if a <= 0.0 {
                    break;
                }
                let c = Color { a: t.ink.a * 0.8 * a, ..t.ink };
                col = col.push(text(l.clone()).size(11).font(MONO).color(c).line_height(iced::Pixels(17.6)).wrapping(text::Wrapping::None));
            }
            container(col).padding([14, 16]).width(Length::Fill).height(Length::Fill).clip(true).into()
        }
        _ => container(big).center(Length::Fill).into(),
    };
    let (shade, ring) = (Color { a: 0.28 * v, ..Color::BLACK }, t.white(0.06));
    container(inner).height(height).width(Length::Fill).clip(true).style(move |_| container::Style { background: bg(shade), border: Border { radius: 16.0.into(), width: 1.0, color: ring }, ..Default::default() }).into()
}

/// `v` is the slide-in progress (0..1): the panel fades in from 14 px to the right.
pub fn view(app: &App, v: f32) -> Element<'_, Message> {
    let t = &app.glass.tokens.faded(v);
    let (path, kind) = app.info_target();
    let info = app.info.as_ref().filter(|i| i.path == path);
    let home = crate::ops::trash::home_dir();
    let name = if path == app.listing.dir { app.title() } else { path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() };
    let is_dir = info.map(|i| i.is_dir).unwrap_or(kind == crate::kind::Kind::Folder);
    let kind_label = kind.label_for(&name, is_dir);
    // a launcher is titled by its own name, its file name goes under it (rename and Properties use the file name)
    let shown = (path.parent() == Some(app.listing.dir.as_path()))
        .then(|| app.listing.index_of_name(&name))
        .flatten()
        .and_then(|i| app.listing.entry(i).label().map(str::to_owned));
    let (title_text, kind_label) = match shown {
        Some(l) => (l, format!("{kind_label} \u{00B7} {name}")),
        None => (name.clone(), kind_label),
    };

    let preview = preview_box(app, &path, kind, &name, is_dir, info, PREVIEW_H, (92.0, 26.0, 40.0), v);

    let title = column![semibold(title_text, 16.0, t.ink).wrapping(text::Wrapping::WordOrGlyph), label(kind_label, 12.0, t.muted)].spacing(2);

    let mut facts = Column::new().spacing(8);
    if let Some(i) = info {
        if i.is_dir {
            if let Some(n) = i.items {
                facts = facts.push(fact(tr("Contents"), trn("{n} item|{n} items", n as u64), false, t.ink, t));
            }
        } else if let Some(s) = i.size {
            facts = facts.push(fact(tr("Size"), human_size(s), false, t.ink, t));
        }
        if let Some((w, h)) = i.dims {
            facts = facts.push(fact(tr("Dimensions"), format!("{w} \u{d7} {h}"), false, t.ink, t));
        }
        facts = facts.push(fact(tr("Modified"), date_text(i.mtime), false, t.ink, t));
        if let Some((branch, changed)) = &i.git {
            let v = if *changed > 0 { format!("{branch} \u{b7} {}", trf("{n} changed", &[("n", &changed.to_string())])) } else { branch.clone() };
            facts = facts.push(fact(tr("Git"), v, false, t.accent, t));
        }
    }
    let loc = path.parent().map(|p| tilde(p, &home)).unwrap_or_else(|| "/".into());
    facts = facts.push(fact(tr("Location"), loc, true, t.ink, t));

    let second: Element<'_, Message> = if is_dir {
        pill(tr("Terminal").into(), Message::Menu(MenuAction::Terminal), t.field, t.ink, false, false, t)
    } else {
        pill(tr("Open with").into(), Message::Menu(MenuAction::OpenWith), t.field, t.ink, false, false, t)
    };
    let open: Element<'_, Message> = if path == app.listing.dir {
        // the shown folder is open already: the panel's main action is the terminal
        Space::new().width(Length::Fill).into()
    } else {
        pill(tr("Open").into(), Message::Menu(MenuAction::Open), t.accent, t.on_accent, true, true, t)
    };
    let buttons = row![open, second].spacing(6);

    let body = column![preview, title, facts, Space::new().height(Length::Fill), buttons].spacing(14);
    container(body).width(INFO_W).height(Length::Fill).padding(Padding { top: 0.0, right: 6.0, bottom: 6.0, left: 14.0 }).into()
}
