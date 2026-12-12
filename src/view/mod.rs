//! The window (handoff §4): header, tabs row, sidebar, content pane, information panel, and the overlays (menu,
//! toasts, dialogs, rename field, drag preview), all on the glass frame of minice-glass.
pub mod header;
pub mod info_panel;
pub mod overlays;
pub mod pane;
pub mod properties;
pub mod sidebar;
pub mod style;

use crate::app::{App, Message};
use crate::ui::{BODY_PAD, INFO_W};
use iced::widget::{column, container, row, stack};
use iced::{Element, Length, Padding};
use minice_glass::frame;

impl App {
    pub fn view(&self) -> Element<'_, Message> {
        if self.chooser.is_some() {
            return self.chooser_view();
        }
        if self.listing.gen <= 1 && self.listing.entries.is_empty() {
            if let Some(ms) = crate::ui::file_view::trace_ms() {
                eprintln!("minice-files trace: view {ms:.1} ms after start");
            }
        }
        let now = std::time::Instant::now();
        let info_v = if self.info_shown() || self.motion.info.running(now) { self.motion.info.value(now) } else { 0.0 };
        let mut body = row![sidebar::view(self), pane::view(self)].height(Length::Fill);
        if info_v > 0.001 && (self.info_shown() || self.motion.info.target() == 0.0) {
            // it slides by its width: the content pane widens and narrows with it, both ways
            body = body.push(minice_glass::reveal::reveal(info_panel::view(self, info_v), INFO_W, INFO_W * info_v));
        }
        let body = container(body).padding(Padding { top: 0.0, right: BODY_PAD, bottom: BODY_PAD, left: 0.0 });
        let main = column![
            frame::drag_region(header::view(self), Message::DragWindow, Message::ToggleMaximize, Some(Message::WindowMenu)),
            frame::drag_region(header::tabs(self), Message::DragWindow, Message::ToggleMaximize, Some(Message::WindowMenu)),
            body,
        ];
        let mut layers: Vec<Element<'_, Message>> = vec![main.into()];
        layers.extend(overlays::view(self, now));
        let all = stack(layers).width(Length::Fill).height(Length::Fill);
        frame::glass_frame(all, self.glass.frame_look(), Message::Resize).into()
    }

    /// The right edge of the content pane (window x): where the toast and menus keep clear of the panel.
    pub fn pane_right(&self) -> f32 {
        if self.info_shown() {
            self.win_size.width - BODY_PAD - INFO_W
        } else {
            self.win_size.width - BODY_PAD
        }
    }
}
