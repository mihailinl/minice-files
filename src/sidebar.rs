//! Sidebar visibility and the first window size: the pure rules (the app owns the spring and the state).
use iced::Size;

/// Below this window width (logical px) the sidebar is not docked: it is hidden and the toggle slides it in over the content.
pub const NARROW_W: f32 = 760.0;
/// The first-open window is this share of the monitor, clamped to [`MIN_SIZE`]..=[`MAX_FIRST`].
pub const MONITOR_SHARE: (f32, f32) = (0.62, 0.66);
pub const MIN_SIZE: Size = Size::new(560.0, 360.0);
pub const MAX_FIRST: Size = Size::new(1280.0, 820.0);
pub const DEFAULT_SIZE: Size = Size::new(960.0, 620.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideMode {
    /// Takes its own column; the user's choice (`pref`) decides whether it is shown.
    Docked,
    /// Over the content; shown only while opened.
    Overlay,
}

pub fn side_mode(width: f32) -> SideMode {
    if width > 0.0 && width < NARROW_W {
        SideMode::Overlay
    } else {
        SideMode::Docked
    }
}

/// Whether the sidebar should be on screen: the wide-mode choice when docked, the open flag as an overlay.
pub fn side_shown(mode: SideMode, pref: bool, open: bool) -> bool {
    match mode {
        SideMode::Docked => pref,
        SideMode::Overlay => open,
    }
}

/// Window size for the first open: a share of the monitor, clamped; the default when the monitor is unknown.
pub fn first_size(monitor: Option<Size>) -> Size {
    match monitor {
        Some(m) if m.width > 0.0 && m.height > 0.0 => Size::new((m.width * MONITOR_SHARE.0).round().clamp(MIN_SIZE.width, MAX_FIRST.width), (m.height * MONITOR_SHARE.1).round().clamp(MIN_SIZE.height, MAX_FIRST.height)),
        _ => DEFAULT_SIZE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_follows_width_and_choice() {
        assert_eq!(side_mode(960.0), SideMode::Docked);
        assert_eq!(side_mode(NARROW_W), SideMode::Docked);
        assert_eq!(side_mode(NARROW_W - 1.0), SideMode::Overlay);
        assert_eq!(side_mode(0.0), SideMode::Docked, "unknown size before the first resize");
        assert!(side_shown(SideMode::Docked, true, false));
        assert!(!side_shown(SideMode::Docked, false, true), "the overlay flag does not show a docked sidebar");
        assert!(!side_shown(SideMode::Overlay, true, false), "narrow: hidden whatever the wide choice");
        assert!(side_shown(SideMode::Overlay, false, true));
    }

    #[test]
    fn first_size_scales_and_clamps() {
        assert_eq!(first_size(None), DEFAULT_SIZE);
        assert_eq!(first_size(Some(Size::new(1920.0, 1080.0))), Size::new(1190.0, 713.0));
        assert_eq!(first_size(Some(Size::new(3840.0, 2160.0))), MAX_FIRST);
        assert_eq!(first_size(Some(Size::new(700.0, 500.0))), MIN_SIZE);
        assert_eq!(first_size(Some(Size::ZERO)), DEFAULT_SIZE);
    }
}
