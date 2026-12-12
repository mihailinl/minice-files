//! The small building blocks every part of the window uses, in the handoff's numbers: round buttons with a 160 ms
//! hover, capsules on `field`, text in Geist.
use crate::app::Message;
use iced::widget::{button, container, text};
use iced::{border, Background, Border, Color, Element, Length, Shadow, Theme};
use minice_glass::fonts::{MEDIUM, SANS, SEMIBOLD};
use minice_glass::{glyph, Tokens};

pub fn bg(c: Color) -> Option<Background> {
    (c.a > 0.0).then_some(Background::Color(c))
}

/// A round (or pill) button: transparent, white 8 % on hover, white 12 % pressed; `lit` keeps a plate.
pub fn round<'a>(content: impl Into<Element<'a, Message>>, msg: Option<Message>, w: impl Into<Length>, h: f32, lit: Option<Color>, t: &Tokens) -> Element<'a, Message> {
    let (hover, press) = (t.white(0.08), t.white(0.12));
    let b = button(container(content).center_y(Length::Fill).center_x(Length::Shrink)).width(w).height(h).padding(0).style(move |_: &Theme, st| button::Style {
        background: match (st, lit) {
            (button::Status::Pressed, _) => bg(press),
            (button::Status::Hovered, Some(l)) => bg(l),
            (button::Status::Hovered, None) => bg(hover),
            (_, Some(l)) => bg(l),
            _ => None,
        },
        text_color: Color::WHITE,
        border: border::rounded(h / 2.0),
        shadow: Shadow::default(),
        snap: true,
    });
    match msg {
        Some(m) => b.on_press(m).into(),
        None => b.into(),
    }
}

/// A glyph button (back, forward, info toggle, toast controls).
#[allow(clippy::too_many_arguments)] // the handoff's numbers per button; a builder would only rename them
pub fn icon_button<'a>(d: &'static str, size: f32, stroke: f32, color: Color, msg: Option<Message>, w: f32, lit: Option<Color>, t: &Tokens) -> Element<'a, Message> {
    round(container(glyph::icon(d, size, stroke, color)).center(Length::Fill), msg, w, w, lit, t)
}

pub fn capsule<'a>(content: impl Into<Element<'a, Message>>, h: f32, fill: Color) -> container::Container<'a, Message> {
    container(content).height(h).style(move |_| container::Style { background: bg(fill), border: border::rounded(h / 2.0), ..Default::default() })
}

pub fn label<'a>(s: impl text::IntoFragment<'a>, size: f32, color: Color) -> iced::widget::Text<'a> {
    text(s).size(size).font(SANS).color(color).wrapping(text::Wrapping::None)
}

pub fn medium<'a>(s: impl text::IntoFragment<'a>, size: f32, color: Color) -> iced::widget::Text<'a> {
    label(s, size, color).font(MEDIUM)
}

pub fn semibold<'a>(s: impl text::IntoFragment<'a>, size: f32, color: Color) -> iced::widget::Text<'a> {
    label(s, size, color).font(SEMIBOLD)
}

/// A filled pill button (Open, dialog buttons): `fill` and `ink`; hover lightens it.
pub fn pill<'a>(caption: String, msg: Message, fill: Color, ink: Color, weight_semibold: bool, fill_width: bool, t: &Tokens) -> Element<'a, Message> {
    let hover = minice_glass::color::over(t.white(0.08), fill);
    let txt = if weight_semibold { semibold(caption, 14.0, ink) } else { medium(caption, 14.0, ink) };
    let b = button(container(txt).center_y(Length::Fill).center_x(if fill_width { Length::Fill } else { Length::Shrink }))
        .height(34)
        .padding([0, 14])
        .on_press(msg)
        .style(move |_: &Theme, st| button::Style {
            background: bg(if matches!(st, button::Status::Hovered | button::Status::Pressed) { hover } else { fill }),
            text_color: ink,
            border: border::rounded(17),
            shadow: Shadow::default(),
            snap: true,
        });
    if fill_width {
        b.width(Length::Fill).into()
    } else {
        b.into()
    }
}

/// Panels and menus: `menu` colour, the glass edge as a 1 px ring tinted like the top highlight, and the
/// `0 18px 48px -12px rgba(4,5,8,.7)` shadow (iced has no negative spread: a little lighter instead).
pub fn floating(t: &Tokens, radius: f32) -> container::Style {
    container::Style {
        background: bg(t.menu),
        text_color: Some(t.ink),
        border: Border { radius: radius.into(), width: 1.0, color: t.white(0.10) },
        shadow: Shadow { color: Color { a: 0.55 * t.menu.a, ..minice_glass::tokens::fixed::SHADOW }, offset: iced::Vector::new(0.0, 18.0), blur_radius: 40.0 },
        snap: true,
    }
}

/// A disk's usage meter: the accent, or the danger red once it is nearly full (`places::nearly_full`; on a KDE colour
/// scheme the scheme's own negative colour).
pub fn meter_fill(t: &Tokens, nearly_full: bool) -> Color {
    if !nearly_full {
        t.accent
    } else if t.source == minice_glass::tokens::Source::Kde {
        t.danger_text
    } else {
        t.danger
    }
}
