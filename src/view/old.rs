//! The window: sidebar (full height, translucent), unified toolbar, the file view, the status line, and the
//! overlays (rename field, menus, jobs popover, conflict and delete dialogs, drag preview, toast).
use crate::app::{App, MenuAction, Message, RENAME_ID, SEARCH_ID};
use crate::model::SortKey;
use crate::ops::Choice;
use crate::sidebar::SideMode;
use crate::places::{human_size, Place, PlaceIcon};
use crate::ui::file_view::{self, Mode};
use crate::ui::{CONTENT_BG, CONTROL_H, HAIRLINE, SIDEBAR_GLASS, SIDEBAR_SOLID, SIDEBAR_W, STATUS_H, TOOLBAR_H, WINDOW_R};
use iced::widget::{button, checkbox, column, container, mouse_area, opaque, pin, progress_bar, row, stack, svg, text, text_input, Space};
use iced::{border, Alignment, Background, Border, Color, Element, Length, Padding, Shadow, Theme, Vector};
use minice_ui::theme::{rgba, with_alpha, ACCENT, FONT_MEDIUM, FONT_SEMIBOLD, TEXT, TEXT_SECONDARY};

pub const SECTION_H: f32 = 32.0;
pub const SECTION_GAP: f32 = 12.0;
pub const ROW_H: f32 = 28.0;
const MENU_BG: Color = rgba(42, 42, 48, 0.97);

fn bg(c: Color) -> Option<Background> {
    Some(Background::Color(c))
}

fn sym<'a>(h: &svg::Handle, size: f32, color: Color) -> Element<'a, Message> {
    svg(h.clone()).width(size).height(size).style(move |_: &Theme, _| svg::Style { color: Some(color) }).into()
}

/// A borderless toolbar button inside a capsule.
fn tool_button<'a>(content: Element<'a, Message>, msg: Option<Message>, w: f32) -> Element<'a, Message> {
    let b = button(container(content).center(Length::Fill)).width(w).height(CONTROL_H).padding(0).style(|_: &Theme, st| button::Style {
        background: match st {
            button::Status::Hovered => bg(rgba(255, 255, 255, 0.08)),
            button::Status::Pressed => bg(rgba(255, 255, 255, 0.14)),
            _ => None,
        },
        text_color: TEXT,
        border: border::rounded(CONTROL_H / 2.0),
        shadow: Shadow::default(),
        snap: true,
    });
    match msg {
        Some(m) => b.on_press(m).into(),
        None => b.into(),
    }
}

fn capsule<'a>(content: impl Into<Element<'a, Message>>) -> container::Container<'a, Message> {
    container(content).height(CONTROL_H).style(|_| container::Style { background: bg(rgba(255, 255, 255, 0.07)), border: Border { radius: (CONTROL_H / 2.0).into(), width: 0.5, color: rgba(255, 255, 255, 0.06) }, ..Default::default() })
}

fn menu_style(_: &Theme) -> container::Style {
    container::Style {
        background: bg(MENU_BG),
        text_color: Some(TEXT),
        border: Border { radius: 10.0.into(), width: 0.5, color: rgba(255, 255, 255, 0.16) },
        shadow: Shadow { color: rgba(0, 0, 0, 0.45), offset: Vector::new(0.0, 8.0), blur_radius: 24.0 },
        snap: true,
    }
}

fn menu_item<'a>(label: &'a str, msg: Message, enabled: bool) -> Element<'a, Message> {
    let b = button(text(label).size(13)).width(Length::Fill).padding([3, 10]).style(move |_: &Theme, st| button::Style {
        background: match st {
            // concentric: menu radius 10, padding 5 -> 5
            button::Status::Hovered | button::Status::Pressed if enabled => bg(ACCENT),
            _ => None,
        },
        text_color: if enabled { TEXT } else { with_alpha(TEXT, 0.35) },
        border: border::rounded(5),
        shadow: Shadow::default(),
        snap: true,
    });
    if enabled {
        b.on_press(msg).into()
    } else {
        b.into()
    }
}

fn menu_sep<'a>() -> Element<'a, Message> {
    container(Space::new()).width(Length::Fill).height(1).padding([0, 6]).style(|_| container::Style { background: bg(rgba(255, 255, 255, 0.10)), ..Default::default() }).into()
}

fn push_btn<'a>(label: &'a str, msg: Message, primary: bool) -> Element<'a, Message> {
    let b = button(text(label).size(13).font(FONT_MEDIUM).center()).padding([5, 16]).on_press(msg);
    if primary {
        b.style(minice_ui::widgets::primary_style).into()
    } else {
        b.style(minice_ui::widgets::secondary_style).into()
    }
}

impl App {
    pub fn view(&self) -> Element<'_, Message> {
        if self.listing.gen <= 1 && self.listing.entries.is_empty() {
            if let Some(ms) = crate::ui::file_view::trace_ms() {
                eprintln!("minice-files trace: view {ms:.1} ms after start");
            }
        }
        let r = if self.in_minice { 0.0 } else { WINDOW_R };
        let overlay = self.side_mode() == SideMode::Overlay;
        let dock = self.dock_w();
        // the content's left corners round off as the sidebar leaves (they are the window's corners then)
        let lr = if overlay { r } else { r * (1.0 - self.side_v()) };
        let main = column![self.toolbar(), self.content(), self.status()].width(Length::Fill);
        let main = container(main).width(Length::Fill).height(Length::Fill).style(move |_| container::Style {
            background: bg(CONTENT_BG),
            border: Border { radius: iced::border::Radius { top_left: lr, top_right: r, bottom_right: r, bottom_left: lr }, ..Default::default() },
            ..Default::default()
        });
        let base: Element<'_, Message> = if dock > 0.5 {
            // docked: the column grows and shrinks with the spring; the sidebar keeps its width and slides behind the edge
            let col = container(pin(self.sidebar(r, false)).x(dock - SIDEBAR_W).width(Length::Fill).height(Length::Fill)).width(dock).height(Length::Fill).clip(true);
            row![col, main].into()
        } else {
            main.into()
        };
        let mut layers: Vec<Element<'_, Message>> = vec![base];
        if overlay && self.side_v() > 0.002 {
            // iPad style: a scrim that closes it on click, and the sidebar sliding in over the content
            let v = self.side_v();
            layers.push(
                mouse_area(container(Space::new()).width(Length::Fill).height(Length::Fill).style(move |_| container::Style {
                    background: bg(rgba(0, 0, 0, 0.30 * v)),
                    border: Border { radius: r.into(), ..Default::default() },
                    ..Default::default()
                }))
                .on_press(Message::CloseSidebar)
                .into(),
            );
            layers.push(pin(opaque(self.sidebar(r, true))).x(self.side_w() - SIDEBAR_W).width(Length::Fill).height(Length::Fill).into());
        }
        if !self.in_minice {
            // CSD outside MiniceOS: our own 1 px window border (the compositor draws it in MiniceOS)
            layers.push(
                container(Space::new())
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(move |_| container::Style { border: Border { radius: r.into(), width: 1.0, color: rgba(255, 255, 255, 0.12) }, ..Default::default() })
                    .into(),
            );
        }
        let over = self.overlays();
        layers.extend(over);
        let all = stack(layers).width(Length::Fill).height(Length::Fill);
        minice_ui::csd::resize_frame(all, true, Message::Resize).into()
    }

    // ---- sidebar ----------------------------------------------------------------------------------------

    fn sidebar(&self, r: f32, overlay: bool) -> Element<'_, Message> {
        let lights = minice_ui::csd::traffic_lights(self.focused, Message::Light);
        let top = mouse_area(container(lights).height(TOOLBAR_H).width(Length::Fill).padding(Padding { left: 20.0, ..Padding::ZERO }).align_y(Alignment::Center)).on_press(Message::DragWindow).on_double_click(Message::ToggleMaximize);
        let mut col = column![top].width(Length::Fill);
        col = col.push(section("Favorites"));
        for p in &self.favorites {
            col = col.push(self.place_row(p));
        }
        col = col.push(Space::new().height(SECTION_GAP));
        col = col.push(section("Locations"));
        for p in &self.locations {
            col = col.push(self.place_row(p));
        }
        let glass = self.glass;
        container(col)
            .width(SIDEBAR_W)
            .height(Length::Fill)
            .clip(true)
            .style(move |_| container::Style {
                // over the content nothing blurs behind it, so glass would show the file icons through the labels
                background: bg(if glass && !overlay { SIDEBAR_GLASS } else { SIDEBAR_SOLID }),
                border: Border { radius: iced::border::Radius { top_left: r, top_right: 0.0, bottom_right: 0.0, bottom_left: r }, width: if overlay { 0.5 } else { 0.0 }, color: rgba(255, 255, 255, 0.10) },
                shadow: if overlay { Shadow { color: rgba(0, 0, 0, 0.45), offset: Vector::new(4.0, 0.0), blur_radius: 24.0 } } else { Shadow::default() },
                ..Default::default()
            })
            .into()
    }

    fn place_row<'a>(&'a self, p: &'a Place) -> Element<'a, Message> {
        let current = self.listing.dir == p.path;
        let target = self.drag.as_ref().map(|d| d.pos).or(self.drop_hover).and_then(|pos| {
            let rows = self.sidebar_rows();
            rows.iter().find(|(y, pl)| pl.path == p.path && pos.x <= self.side_w() && pos.y >= *y && pos.y < *y + ROW_H).map(|_| ())
        });
        let is_target = target.is_some() && (self.drag.is_some() || self.drop_hover.is_some());
        let icon = sym(self.icons.place(p.icon), 16.0, ACCENT);
        let mut r = row![icon, text(&p.name).size(13).font(if current { FONT_SEMIBOLD } else { minice_ui::theme::FONT })].spacing(8).height(Length::Fill).align_y(Alignment::Center);
        if let Some((free, _)) = p.space {
            r = r.push(Space::new().width(Length::Fill));
            r = r.push(text(human_size(free)).size(11).color(TEXT_SECONDARY));
        }
        let b = button(r.width(Length::Fill)).width(Length::Fill).height(ROW_H).padding([0, 10]).on_press(Message::Navigate(p.path.clone())).style(move |_: &Theme, st| button::Style {
            background: if current {
                bg(rgba(255, 255, 255, 0.11))
            } else if is_target {
                bg(with_alpha(ACCENT, 0.35))
            } else {
                match st {
                    button::Status::Hovered => bg(rgba(255, 255, 255, 0.05)),
                    button::Status::Pressed => bg(rgba(255, 255, 255, 0.09)),
                    _ => None,
                }
            },
            text_color: TEXT,
            // sidebar edge radius 16, inset 10 -> 6 (concentric); 7 reads better at 28 px
            border: Border { radius: 7.0.into(), width: if is_target { 1.5 } else { 0.0 }, color: ACCENT },
            shadow: Shadow::default(),
            snap: true,
        });
        container(b).padding([0, 10]).into()
    }

    // ---- toolbar ----------------------------------------------------------------------------------------

    fn toolbar(&self) -> Element<'_, Message> {
        let s = &self.icons.sym;
        let toggle = capsule(tool_button(sym(&s.sidebar, 16.0, if self.side_docked_shown() { ACCENT } else { TEXT }), Some(Message::ToggleSidebar), 38.0));
        // the window buttons live at the top of a docked sidebar; without one the toolbar carries them
        let lights = !self.side_docked_shown();
        let nav = capsule(row![
            tool_button(sym(&s.back, 14.0, if self.can_back() { TEXT } else { TEXT_SECONDARY }), self.can_back().then_some(Message::Back), 36.0),
            container(Space::new()).width(1).height(16).style(|_| container::Style { background: bg(HAIRLINE), ..Default::default() }),
            tool_button(sym(&s.forward, 14.0, if self.can_forward() { TEXT } else { TEXT_SECONDARY }), self.can_forward().then_some(Message::Forward), 36.0),
        ]
        .align_y(Alignment::Center));
        // narrow windows: the search capsule shrinks, then folds into a button; long titles are cut
        let g = self.geom.get();
        let ww = if g.bounds.width > 0.0 { g.bounds.x + g.bounds.width } else { 1120.0 };
        let search_w: f32 = if ww >= 940.0 { 190.0 } else if ww >= 780.0 { 140.0 } else { 0.0 };
        let show_search = search_w > 0.0 || !self.search.is_empty() || self.search_open;
        let title_room = ((ww - self.dock_w() - if lights { 64.0 } else { 0.0 } - 50.0 - 120.0 - 200.0 - if show_search { search_w.max(140.0) } else { 40.0 }) / 8.5).max(4.0) as usize;
        let mut t = self.title();
        if t.chars().count() > title_room {
            t = t.chars().take(title_room.saturating_sub(1)).collect::<String>() + "\u{2026}";
        }
        let title = text(t).size(15).font(FONT_SEMIBOLD).wrapping(iced::widget::text::Wrapping::None);
        let seg = |m: Mode, h: &svg::Handle| -> Element<'_, Message> {
            let sel = self.mode == m;
            button(container(sym(h, 15.0, if sel { TEXT } else { TEXT_SECONDARY })).center(Length::Fill))
                .width(36)
                .height(CONTROL_H - 6.0)
                .padding(0)
                .on_press(Message::SetMode(m))
                .style(move |_: &Theme, st| button::Style {
                    background: if sel {
                        bg(rgba(255, 255, 255, 0.16))
                    } else if matches!(st, button::Status::Hovered) {
                        bg(rgba(255, 255, 255, 0.06))
                    } else {
                        None
                    },
                    text_color: TEXT,
                    // concentric: capsule radius 15, padding 3 -> 12
                    border: border::rounded((CONTROL_H - 6.0) / 2.0),
                    shadow: if sel { Shadow { color: rgba(0, 0, 0, 0.25), offset: Vector::new(0.0, 1.0), blur_radius: 2.0 } } else { Shadow::default() },
                    snap: true,
                })
                .into()
        };
        let views = capsule(row![seg(Mode::Icons, &s.icons), seg(Mode::List, &s.list)].spacing(2).padding(3).align_y(Alignment::Center));
        let sort = capsule(tool_button(sym(&s.sort, 16.0, TEXT), Some(Message::ToggleSortMenu), 38.0));
        let search = capsule(
            row![
                sym(&s.search, 14.0, TEXT_SECONDARY),
                text_input("Search", &self.search).id(SEARCH_ID).on_input(Message::Search).size(13).padding(0).width(Length::Fill).style(|_: &Theme, _| text_input::Style {
                    background: Background::Color(Color::TRANSPARENT),
                    border: Border::default(),
                    icon: TEXT_SECONDARY,
                    placeholder: TEXT_SECONDARY,
                    value: TEXT,
                    selection: with_alpha(ACCENT, 0.5),
                }),
            ]
            .spacing(6)
            .padding([0, 12])
            .align_y(Alignment::Center),
        )
        .width(search_w.max(140.0))
        .align_y(Alignment::Center);
        let mut right = row![views, sort].spacing(10).align_y(Alignment::Center);
        if !self.jobs.is_empty() {
            right = right.push(capsule(tool_button(self.jobs_ring(), Some(Message::ToggleJobs), 38.0)));
        }
        if show_search {
            right = right.push(search);
        } else {
            right = right.push(capsule(tool_button(sym(&s.search, 15.0, TEXT), Some(Message::OpenSearch), 38.0)));
        }
        let mut bar = row![].align_y(Alignment::Center).padding(Padding { left: if lights { 20.0 } else { 14.0 }, right: 14.0, ..Padding::ZERO }).height(TOOLBAR_H);
        if lights {
            bar = bar.push(minice_ui::csd::traffic_lights(self.focused, Message::Light)).push(Space::new().width(16));
        }
        let bar = bar.push(toggle).push(Space::new().width(8)).push(nav).push(Space::new().width(12)).push(title).push(Space::new().width(Length::Fill)).push(right);
        mouse_area(bar).on_press(Message::DragWindow).on_double_click(Message::ToggleMaximize).into()
    }

    fn jobs_ring(&self) -> Element<'_, Message> {
        let f = self.jobs.iter().map(|j| j.progress.fraction()).sum::<f32>() / self.jobs.len().max(1) as f32;
        column![sym(&self.icons.sym.jobs, 14.0, ACCENT), progress_bar(0.0..=1.0, f).length(18).girth(3).style(|_: &Theme| progress_bar::Style { background: bg(rgba(255, 255, 255, 0.15)).unwrap(), bar: Background::Color(ACCENT), border: border::rounded(1.5) })].spacing(2).align_x(Alignment::Center).into()
    }

    // ---- content and status -----------------------------------------------------------------------------

    fn content(&self) -> Element<'_, Message> {
        let dragging = self.drag.as_ref().map(|d| !d.external).unwrap_or(false) || self.drop_hover.is_some();
        let over = self.drag.as_ref().filter(|d| !d.external).map(|d| d.pos).or(self.drop_hover);
        let fv = file_view::file_view(&self.listing, &self.icons, &self.thumbs, &self.specials, self.mode, self.geom.clone(), Message::View)
            .focused(self.focused)
            .reveal(self.reveal.0, self.reveal.1)
            .renaming(self.renaming.as_ref().map(|r| r.0))
            .drag_over(over, dragging)
            .cut(self.cut_idx.as_ref());
        let mut layers: Vec<Element<'_, Message>> = vec![fv.into()];
        let empty_msg = if let Some(e) = &self.listing.error {
            Some(format!("Can't open this folder: {e}"))
        } else if self.listing.complete && self.listing.order.is_empty() {
            Some(if self.search.is_empty() { "This folder is empty".to_string() } else { format!("No items match \u{201C}{}\u{201D}", self.search) })
        } else {
            None
        };
        if let Some(m) = empty_msg {
            layers.push(container(text(m).size(14).color(TEXT_SECONDARY)).center(Length::Fill).into());
        }
        stack(layers).width(Length::Fill).height(Length::Fill).into()
    }

    fn status(&self) -> Element<'_, Message> {
        let n = self.listing.order.len();
        let sel = self.listing.selected.len();
        let mut s = if sel > 0 { format!("{sel} of {n} selected") } else if n == 1 { "1 item".to_string() } else { format!("{n} items") };
        if !self.listing.complete {
            s.push_str(" \u{2026}");
        }
        if let Some(f) = self.free_space {
            s.push_str(&format!(", {} available", human_size(f)));
        }
        let line = container(text(s).size(11.5).color(TEXT_SECONDARY)).center_x(Length::Fill).center_y(STATUS_H).height(STATUS_H);
        column![container(Space::new()).width(Length::Fill).height(1).style(|_| container::Style { background: bg(HAIRLINE), ..Default::default() }), line].into()
    }

    // ---- overlays ---------------------------------------------------------------------------------------

    fn overlays(&self) -> Vec<Element<'_, Message>> {
        let mut v: Vec<Element<'_, Message>> = Vec::new();
        let win_w = self.geom.get().bounds.x + self.geom.get().bounds.width;
        // inline rename field over the label
        if let Some((idx, name)) = &self.renaming {
            if let Some(pos) = self.listing.position(*idx) {
                let mut r = self.geom.get().label_rect(pos);
                if self.mode == Mode::Icons {
                    // wider than the cell, centred on it, so a long name is readable while editing
                    let w = 230.0f32;
                    r.x = (r.x + r.width / 2.0 - w / 2.0).max(self.dock_w() + 4.0);
                    r.width = w;
                }
                let input = text_input("", name).id(RENAME_ID).on_input(Message::RenameInput).on_submit(Message::RenameCommit).size(13).padding([2, 4]).width(r.width).style(|_: &Theme, _| text_input::Style {
                    background: Background::Color(rgba(30, 30, 34, 1.0)),
                    border: Border { radius: 4.0.into(), width: 2.0, color: with_alpha(ACCENT, 0.8) },
                    icon: TEXT,
                    placeholder: TEXT_SECONDARY,
                    value: TEXT,
                    selection: with_alpha(ACCENT, 0.55),
                });
                v.push(pin(input).x(r.x).y(r.y).into());
            }
        }
        if self.context.is_some() || self.sort_menu || self.jobs_open {
            // a click anywhere else closes the menu (and does nothing else)
            v.push(opaque(mouse_area(Space::new().width(Length::Fill).height(Length::Fill)).on_press(Message::CloseMenus).on_right_press(Message::CloseMenus)));
        }
        if let Some(cm) = &self.context {
            let has_sel = !self.listing.selected.is_empty();
            let mut items: Vec<Element<'_, Message>> = Vec::new();
            if cm.on_item && has_sel {
                items.push(menu_item("Open", Message::Menu(MenuAction::Open), true));
                items.push(menu_sep());
                items.push(menu_item("Rename\u{2026}", Message::Menu(MenuAction::Rename), self.listing.selected.len() == 1));
                items.push(menu_item("Duplicate", Message::Menu(MenuAction::Duplicate), true));
                items.push(menu_item("Copy", Message::Menu(MenuAction::Copy), true));
                items.push(menu_item("Cut", Message::Menu(MenuAction::Cut), true));
                items.push(menu_item("Copy Path", Message::Menu(MenuAction::CopyPath), true));
                items.push(menu_sep());
                items.push(menu_item("Move to Trash", Message::Menu(MenuAction::Trash), true));
                items.push(menu_item("Delete Permanently\u{2026}", Message::Menu(MenuAction::DeletePermanently), true));
            } else {
                items.push(menu_item("New Folder", Message::Menu(MenuAction::NewFolder), true));
                items.push(menu_item("Paste", Message::Menu(MenuAction::Paste), true));
                items.push(menu_sep());
                items.push(menu_item(if self.mode == Mode::Icons { "View as List" } else { "View as Icons" }, Message::Menu(if self.mode == Mode::Icons { MenuAction::ViewList } else { MenuAction::ViewIcons }), true));
                items.push(menu_item(if self.show_hidden { "Hide Hidden Files" } else { "Show Hidden Files" }, Message::Menu(MenuAction::ToggleHidden), true));
            }
            let menu = container(column(items).spacing(1)).padding(5).width(220).style(menu_style);
            let x = cm.at.x.min(win_w - 230.0).max(4.0);
            v.push(pin(opaque(menu)).x(x).y(cm.at.y).into());
        }
        if self.sort_menu {
            let k = self.sort.key;
            let mark = |on: bool| if on { "\u{2713} " } else { "\u{2003} " };
            let item = |key: SortKey, name: &'static str| -> Element<'_, Message> {
                let b = button(text(format!("{}{}", mark(k == key), name)).size(13)).width(Length::Fill).padding([3, 10]).on_press(Message::SortBy(key)).style(|_: &Theme, st| button::Style {
                    background: if matches!(st, button::Status::Hovered | button::Status::Pressed) { bg(ACCENT) } else { None },
                    text_color: TEXT,
                    border: border::rounded(5),
                    shadow: Shadow::default(),
                    snap: true,
                });
                b.into()
            };
            let ff = checkbox(self.sort.folders_first).label("Folders on top").on_toggle(Message::FoldersFirst).size(14).text_size(13);
            let menu = container(column![
                text("Sort By").size(11).font(FONT_SEMIBOLD).color(TEXT_SECONDARY),
                item(SortKey::Name, "Name"),
                item(SortKey::Kind, "Kind"),
                item(SortKey::Modified, "Date Modified"),
                item(SortKey::Size, "Size"),
                menu_sep(),
                container(ff).padding([4, 10]),
                menu_sep(),
                item(k, if self.sort.ascending { "Reverse Order" } else { "Normal Order" }),
            ]
            .spacing(2))
            .padding(6)
            .width(210)
            .style(menu_style);
            v.push(pin(opaque(menu)).x((win_w - 330.0).max(self.dock_w())).y(TOOLBAR_H - 4.0).into());
        }
        if self.jobs_open && !self.jobs.is_empty() {
            let mut col = column![].spacing(10);
            for j in &self.jobs {
                let p = &j.progress;
                let (db, tb) = (p.done_bytes.load(std::sync::atomic::Ordering::Relaxed), p.total_bytes.load(std::sync::atomic::Ordering::Relaxed));
                let (di, ti) = (p.done_items.load(std::sync::atomic::Ordering::Relaxed), p.total_items.load(std::sync::atomic::Ordering::Relaxed));
                let detail = if p.preparing.load(std::sync::atomic::Ordering::Relaxed) {
                    "Preparing\u{2026}".to_string()
                } else if tb > 0 {
                    let secs = j.started.elapsed().as_secs_f64().max(0.1);
                    format!("{} of {} \u{2014} {}/s", human_size(db), human_size(tb), human_size((db as f64 / secs) as u64))
                } else {
                    format!("{di} of {ti} items")
                };
                col = col.push(
                    row![
                        column![
                            text(&j.title).size(13).font(FONT_MEDIUM).wrapping(iced::widget::text::Wrapping::None),
                            progress_bar(0.0..=1.0, p.fraction()).girth(5).style(|_: &Theme| progress_bar::Style { background: Background::Color(rgba(255, 255, 255, 0.12)), bar: Background::Color(ACCENT), border: border::rounded(2.5) }),
                            text(detail).size(11).color(TEXT_SECONDARY),
                        ]
                        .spacing(4)
                        .width(Length::Fill),
                        button(sym(&self.icons.sym.close, 12.0, TEXT_SECONDARY)).padding(5).on_press(Message::CancelJob(j.id)).style(|_: &Theme, st| button::Style {
                            background: bg(if matches!(st, button::Status::Hovered) { rgba(255, 255, 255, 0.16) } else { rgba(255, 255, 255, 0.08) }),
                            text_color: TEXT,
                            border: border::rounded(11),
                            shadow: Shadow::default(),
                            snap: true,
                        }),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                );
            }
            let pop = container(col).padding(14).width(320).style(menu_style);
            v.push(pin(opaque(pop)).x((win_w - 600.0).max(self.dock_w())).y(TOOLBAR_H - 4.0).into());
        }
        // drag preview (in-app drag)
        if let Some(d) = self.drag.as_ref().filter(|d| !d.external) {
            let icon = match d.lead {
                Some((true, _)) => self.icons.folder.clone(),
                Some((false, k)) => self.icons.kind(k).clone(),
                None => self.icons.kinds[12].clone(),
            };
            let mut prev = stack![svg(icon).width(52).height(52).opacity(0.85)];
            if d.paths.len() > 1 {
                prev = prev.push(pin(container(text(d.paths.len().to_string()).size(11).font(FONT_SEMIBOLD).color(Color::WHITE)).padding([1, 6]).style(|_| container::Style { background: bg(rgba(255, 59, 48, 1.0)), border: border::rounded(9), ..Default::default() })).x(36).y(0));
            }
            if d.copy {
                prev = prev.push(pin(container(text("+").size(12).font(FONT_SEMIBOLD).color(Color::WHITE)).padding([0, 5]).style(|_| container::Style { background: bg(minice_ui::theme::GREEN), border: border::rounded(9), ..Default::default() })).x(0).y(36));
            }
            v.push(pin(prev.width(60).height(60)).x(d.pos.x - 26.0).y(d.pos.y - 30.0).into());
        }
        if let Some((t, _)) = &self.toast {
            let pill = container(text(t).size(12.5).color(TEXT)).padding([7, 14]).style(|_| container::Style {
                background: bg(rgba(48, 48, 54, 0.97)),
                border: Border { radius: 15.0.into(), width: 0.5, color: rgba(255, 255, 255, 0.15) },
                shadow: Shadow { color: rgba(0, 0, 0, 0.4), offset: Vector::new(0.0, 4.0), blur_radius: 14.0 },
                ..Default::default()
            });
            v.push(container(pill).width(Length::Fill).height(Length::Fill).align_x(Alignment::Center).align_y(Alignment::End).padding(Padding { bottom: STATUS_H + 14.0, left: self.dock_w(), ..Padding::ZERO }).into());
        }
        if let Some(c) = self.conflicts.front() {
            v.push(self.conflict_dialog(&c.conflict));
        } else if let Some(p) = &self.confirm_delete {
            v.push(self.delete_dialog(p.len(), p.first().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
        }
        v
    }

    fn sheet<'a>(&'a self, icon: svg::Handle, title: String, body: String, extra: Option<Element<'a, Message>>, buttons: Vec<Element<'a, Message>>) -> Element<'a, Message> {
        let mut col = column![
            row![svg(icon).width(56).height(56), column![text(title).size(14).font(FONT_SEMIBOLD), text(body).size(12.5).color(TEXT_SECONDARY)].spacing(6).width(Length::Fill)].spacing(16).align_y(Alignment::Center),
        ]
        .spacing(16);
        if let Some(e) = extra {
            col = col.push(e);
        }
        col = col.push(row(std::iter::once(Space::new().width(Length::Fill).into()).chain(buttons)).spacing(8));
        let card = container(col).padding(20).width(460).style(|_| container::Style {
            background: bg(rgba(44, 44, 50, 0.99)),
            text_color: Some(TEXT),
            border: Border { radius: 14.0.into(), width: 0.5, color: rgba(255, 255, 255, 0.16) },
            shadow: Shadow { color: rgba(0, 0, 0, 0.55), offset: Vector::new(0.0, 16.0), blur_radius: 44.0 },
            snap: true,
        });
        opaque(container(card).center(Length::Fill).style(|_| container::Style { background: bg(rgba(0, 0, 0, 0.28)), ..Default::default() }))
    }

    fn conflict_dialog<'a>(&'a self, c: &'a crate::ops::Conflict) -> Element<'a, Message> {
        let name = c.dst.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let place = c.dst.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into());
        let what = if c.dst_is_dir { "folder" } else { "item" };
        let title = format!("An {what} named \u{201C}{name}\u{201D} already exists in \u{201C}{place}\u{201D}.");
        let body = if c.dst_is_dir && c.src_is_dir {
            "Replacing it moves the existing folder and everything in it to the Trash.".to_string()
        } else {
            "Replacing it moves the existing item to the Trash.".to_string()
        };
        let icon = if c.dst_is_dir { self.icons.folder.clone() } else { self.icons.kind(crate::kind::from_name(&name).unwrap_or(crate::kind::Kind::Generic)).clone() };
        let extra: Option<Element<'_, Message>> = (c.remaining > 0).then(|| checkbox(self.apply_all).label(format!("Apply to all ({} more)", c.remaining)).on_toggle(Message::ApplyAll).size(15).text_size(13).into());
        self.sheet(
            icon,
            title,
            body,
            extra,
            vec![push_btn("Stop", Message::Answer(Choice::Cancel), false), push_btn("Skip", Message::Answer(Choice::Skip), false), push_btn("Keep Both", Message::Answer(Choice::KeepBoth), false), push_btn("Replace", Message::Answer(Choice::Replace), true)],
        )
    }

    fn delete_dialog(&self, n: usize, first: String) -> Element<'_, Message> {
        let title = if n == 1 { format!("Delete \u{201C}{first}\u{201D} permanently?") } else { format!("Delete {n} items permanently?") };
        self.sheet(self.icons.sym.places[9].clone(), title, "This can't be undone.".into(), None, vec![push_btn("Cancel", Message::ConfirmDelete(false), false), push_btn("Delete", Message::ConfirmDelete(true), true)])
    }
}

fn section<'a>(title: &'a str) -> Element<'a, Message> {
    container(text(title).size(11).font(FONT_SEMIBOLD).color(TEXT_SECONDARY)).height(SECTION_H).padding(Padding { left: 20.0, top: 9.0, ..Padding::ZERO }).into()
}

#[allow(dead_code)]
fn place_icon(p: PlaceIcon) -> PlaceIcon {
    p
}
