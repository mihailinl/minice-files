//! UI pieces: metrics and colours, the icon set, the virtualized file view.
pub mod file_view;
pub mod icons;

use iced::Color;
use minice_ui::theme::{rgb, rgba};

pub const TOOLBAR_H: f32 = 52.0;
pub const SIDEBAR_W: f32 = 212.0;
pub const STATUS_H: f32 = 26.0;
/// Window corner radius for CSD minice apps (contract section 1); controls inside use the concentric rule.
pub const WINDOW_R: f32 = 16.0;
/// Toolbar controls are 30 px capsules.
pub const CONTROL_H: f32 = 30.0;

pub const CONTENT_BG: Color = rgb(0x1E, 0x1E, 0x22);
/// Sidebar over the compositor's blur (alpha-masked) and the solid fallback elsewhere.
pub const SIDEBAR_GLASS: Color = rgba(44, 44, 52, 0.70);
pub const SIDEBAR_SOLID: Color = rgb(0x2A, 0x2A, 0x31);
pub const HAIRLINE: Color = rgba(255, 255, 255, 0.08);
pub const ZEBRA: Color = rgba(255, 255, 255, 0.025);
pub const SEL_INACTIVE: Color = rgba(255, 255, 255, 0.16);
pub const ICON_BACKING: Color = rgba(255, 255, 255, 0.12);
