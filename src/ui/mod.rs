//! UI pieces: the window's metrics (handoff §4, logical px at 100 %), the tiles, the virtualised file view.
pub mod file_view;
pub mod progress;
pub mod right_click;
pub mod tiles;

/// The header row (back/forward, location, search, view, info, window buttons).
pub const HEADER_H: f32 = 54.0;
/// The tabs row under it, starting where the content pane starts.
pub const TABS_H: f32 = 34.0;
pub const SIDEBAR_W: f32 = 218.0;
pub const INFO_W: f32 = 270.0;
/// Content pane: radius, status bar height, the window body's padding right and bottom.
pub const PANE_R: f32 = 16.0;
pub const STATUS_H: f32 = 34.0;
pub const BODY_PAD: f32 = 8.0;
/// Default window size (the mockup's).
pub const DEFAULT_W: f32 = 1180.0;
pub const DEFAULT_H: f32 = 740.0;
pub const MIN_W: f32 = 720.0;
pub const MIN_H: f32 = 420.0;
/// Below this width the information panel stays closed (the small-window look is not designed yet).
pub const INFO_MIN_WINDOW_W: f32 = 940.0;

/// The first window size: the mockup's 1180 x 740, or 90 % of a smaller screen.
pub fn first_size(screen: Option<iced::Size>) -> iced::Size {
    let (mut w, mut h) = (DEFAULT_W, DEFAULT_H);
    if let Some(s) = screen.filter(|s| s.width > 0.0 && s.height > 0.0) {
        w = w.min((s.width * 0.9).round()).max(MIN_W);
        h = h.min((s.height * 0.9).round()).max(MIN_H);
    }
    iced::Size::new(w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_size_is_the_mockups_unless_the_screen_is_small() {
        assert_eq!(first_size(None), iced::Size::new(1180.0, 740.0));
        assert_eq!(first_size(Some(iced::Size::new(2048.0, 1152.0))), iced::Size::new(1180.0, 740.0));
        assert_eq!(first_size(Some(iced::Size::new(1024.0, 600.0))), iced::Size::new(922.0, 540.0));
        assert_eq!(first_size(Some(iced::Size::new(600.0, 400.0))), iced::Size::new(MIN_W, MIN_H));
    }
}
