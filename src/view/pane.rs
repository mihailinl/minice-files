//! The content pane: radius 16 on `view` with a 1 px white 5 % ring, the file view, and the 34 px status bar
//! ("N folders, M files · X selected", free space, the tile size slider).
use super::style::{bg, label};
use crate::app::{App, Message};
use crate::lang::{tr, trf, trn};
use crate::places::human_size_round;
use crate::ui::file_view::{self, tile_for_zoom, Mode};
use crate::ui::{PANE_R, STATUS_H};
use iced::widget::{column, container, row, slider, stack, Space};
use iced::{border, Alignment, Border, Element, Length};
use minice_glass::glyph;

/// "12 folders, 5 files · Cargo.toml selected" (or "3 selected").
pub fn status_text(folders: usize, files: usize, selected: usize, first_selected: Option<&str>, streaming: bool) -> String {
    let mut parts = Vec::new();
    if folders > 0 {
        parts.push(trn("{n} folder|{n} folders", folders as u64));
    }
    if files > 0 || folders == 0 {
        parts.push(trn("{n} file|{n} files", files as u64));
    }
    let mut s = parts.join(", ");
    if streaming {
        s.push_str(" \u{2026}");
    }
    match (selected, first_selected) {
        (0, _) => {}
        (1, Some(name)) => s.push_str(&format!(" \u{b7} {}", trf("{name} selected", &[("name", name)]))),
        (n, _) => s.push_str(&format!(" \u{b7} {}", trf("{n} selected", &[("n", &n.to_string())]))),
    }
    s
}

pub fn view(app: &App) -> Element<'_, Message> {
    let t = &app.glass.tokens;
    let dragging = app.drag.as_ref().map(|d| !d.external).unwrap_or(false) || app.drop_hover.is_some();
    let over = app.drag.as_ref().filter(|d| !d.external).map(|d| d.pos).or(app.drop_hover);
    let fv = file_view::file_view(&app.listing, t, &app.thumbs, &app.specials, app.mode, tile_for_zoom(app.zoom), app.geom.clone(), Message::View)
        .focused(app.glass.active)
        .reveal(app.reveal.0, app.reveal.1)
        .renaming(app.renaming.as_ref().map(|r| r.0))
        .drag_over(over, dragging)
        .cut(app.cut_idx.as_ref());
    let mut layers: Vec<Element<'_, Message>> = vec![fv.into()];
    let empty = if let Some(e) = &app.listing.error {
        Some((glyph::INFO, trf("Can't open this folder: {error}", &[("error", &e.to_string())])))
    } else if app.listing.complete && app.listing.order.is_empty() {
        Some(if app.search.is_empty() { (app.dir_glyph(&app.listing.dir), if app.in_trash() { tr("Trash is empty").to_string() } else { tr("This folder is empty").to_string() }) } else { (glyph::SEARCH, tr("Nothing matches").to_string()) })
    } else {
        None
    };
    if let Some((g, m)) = empty {
        let top = if app.mode == Mode::List { file_view::HEADER_H } else { 0.0 };
        layers.push(container(column![glyph::icon(g, 32.0, 1.5, t.muted), label(m, 13.0, t.muted)].spacing(10).align_x(Alignment::Center)).padding(iced::Padding { top, ..Default::default() }).center(Length::Fill).into());
    }

    // status bar
    let (mut folders, mut files) = (0, 0);
    for &i in &app.listing.order {
        if app.listing.entry(i).is_dir() {
            folders += 1;
        } else {
            files += 1;
        }
    }
    let first = app.listing.selected.iter().next().map(|&i| app.listing.entry(i).shown_name());
    let s = status_text(folders, files, app.listing.selected.len(), first, !app.listing.complete);
    // The tile size slider stays in the list view too (the mockup has it there, and the bar does not jump when the
    // view changes), but there it only shows the grid's size: faded, and dragging it changes nothing.
    let grid = app.mode == Mode::Grid;
    let fade = |c: iced::Color| if grid { c } else { iced::Color { a: c.a * 0.4, ..c } };
    let (accent, track, knob) = (fade(t.accent), fade(t.white(0.14)), fade(t.ink));
    let now = app.zoom;
    let zoom = slider(0.0..=1.0, app.zoom, move |z| Message::Zoom(if grid { z } else { now })).step(0.01f32).width(84).style(move |_, _| slider::Style {
        rail: slider::Rail { backgrounds: (accent.into(), track.into()), width: 4.0, border: border::rounded(2) },
        handle: slider::Handle { shape: slider::HandleShape::Circle { radius: 6.0 }, background: knob.into(), border_width: 0.0, border_color: knob },
    });
    let mut bar = row![label(s, 12.0, t.muted).width(Length::Fill)].spacing(12).align_y(Alignment::Center);
    if let Some(f) = app.free_space {
        bar = bar.push(label(trf("{size} free", &[("size", &human_size_round(f))]), 12.0, t.muted));
    }
    bar = bar.push(glyph::icon(glyph::ZOOM_SMALL, 14.0, 1.6, fade(t.muted))).push(zoom);
    let rule = t.white(0.05);
    let status = container(bar).height(STATUS_H).padding([0, 16]).center_y(STATUS_H).width(Length::Fill).style(move |_| container::Style {
        border: Border { width: 0.0, ..Default::default() },
        ..Default::default()
    });
    let status = column![container(Space::new()).width(Length::Fill).height(1).style(move |_| container::Style { background: bg(rule), ..Default::default() }), status];
    let (view_c, ring) = (t.view, t.white(0.05));
    container(column![stack(layers).width(Length::Fill).height(Length::Fill), status])
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .style(move |_| container::Style { background: bg(view_c), border: Border { radius: PANE_R.into(), width: 1.0, color: ring }, ..Default::default() })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_line_in_russian() {
        minice_glass::i18n::scoped(minice_glass::i18n::Lang::Ru, || {
            assert_eq!(status_text(2, 21, 0, None, false), "2 папки, 21 файл");
            assert_eq!(status_text(5, 1, 3, None, false), "5 папок, 1 файл \u{b7} Выбрано: 3");
            assert_eq!(status_text(11, 0, 1, Some("astra"), false), "11 папок \u{b7} Выбрано: astra");
            assert_eq!(status_text(0, 0, 0, None, false), "0 файлов");
        });
    }

    #[test]
    fn status_line_reads_like_the_mockup() {
        assert_eq!(status_text(12, 5, 1, Some("Cargo.toml"), false), "12 folders, 5 files \u{b7} Cargo.toml selected");
        assert_eq!(status_text(9, 0, 1, Some("astra"), false), "9 folders \u{b7} astra selected");
        assert_eq!(status_text(0, 9, 0, None, false), "9 files");
        assert_eq!(status_text(1, 1, 2, Some("a"), false), "1 folder, 1 file \u{b7} 2 selected");
        assert_eq!(status_text(0, 0, 0, None, true), "0 files \u{2026}");
    }
}
