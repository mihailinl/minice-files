//! The copy toast's progress bar: 6 high, radius 3, `track` behind an accent fill with a sheen moving across it
//! (1.6 s, ease-in-out; still with reduced motion and while the job is paused). The sheen moves at the display's own
//! rate: each frame asks for the next one from its `RedrawRequested` (a redraw without a rebuild of the view), and its
//! position comes from the time, so it crosses in 1.6 s on any screen. A timer here (it was 30 frames a second) is not
//! in step with the screen's refreshes: on a 260 Hz screen its frames landed 8 or 9 refreshes apart, which judders.
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::Tree;
use iced::advanced::{Clipboard, Shell, Widget};
use iced::gradient::Linear;
use iced::mouse::Cursor;
use iced::{Border, Color, Element, Event, Length, Rectangle, Size};
use std::time::Instant;

pub struct Bar {
    fraction: f32,
    fill: Color,
    track: Color,
    epoch: Instant,
    /// the job runs (a paused one has a still bar)
    moving: bool,
}

pub fn bar(fraction: f32, fill: Color, track: Color, epoch: Instant, moving: bool) -> Bar {
    Bar { fraction: fraction.clamp(0.0, 1.0), fill, track, epoch, moving }
}

impl Bar {
    /// Whether the sheen asks for the next display frame: never for a paused job or with reduced motion.
    pub fn wants_frames(&self) -> bool {
        self.moving && !minice_glass::motion::reduced()
    }
}

/// Where the sheen's centre is, as a share of the fill's width (-0.5 .. 1.5 over a 1.6 s cycle).
pub fn sheen_at(t: f32) -> f32 {
    let p = (t / 1.6).fract();
    let e = if p < 0.5 { 2.0 * p * p } else { 1.0 - (-2.0 * p + 2.0).powi(2) / 2.0 };
    -0.5 + 2.0 * e
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Bar {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fixed(6.0))
    }
    fn layout(&mut self, _t: &mut Tree, _r: &iced::Renderer, l: &layout::Limits) -> layout::Node {
        layout::Node::new(Size::new(l.max().width, 6.0))
    }
    fn update(&mut self, _t: &mut Tree, e: &Event, _l: Layout<'_>, _c: Cursor, _r: &iced::Renderer, _cl: &mut dyn Clipboard, shell: &mut Shell<'_, M>, _v: &Rectangle) {
        if let Event::Window(iced::window::Event::RedrawRequested(_)) = e {
            if self.wants_frames() {
                shell.request_redraw();
            }
        }
    }
    fn draw(&self, _t: &Tree, r: &mut iced::Renderer, _th: &iced::Theme, _s: &renderer::Style, l: Layout<'_>, _c: Cursor, _v: &Rectangle) {
        let b = l.bounds();
        let round = Border { radius: 3.0.into(), ..Default::default() };
        r.fill_quad(Quad { bounds: b, border: round, ..Default::default() }, self.track);
        let w = (b.width * self.fraction).round();
        if w < 1.0 {
            return;
        }
        let fill = Rectangle { width: w, ..b };
        r.fill_quad(Quad { bounds: fill, border: round, ..Default::default() }, self.fill);
        if minice_glass::motion::reduced() || !self.moving {
            return;
        }
        let c = sheen_at(self.epoch.elapsed().as_secs_f32());
        let sw = w;
        let x = fill.x + c * w - sw / 2.0;
        let band = Rectangle { x, y: b.y, width: sw, height: b.height };
        if let Some(clip) = band.intersection(&fill) {
            let white = |a: f32| Color { a, ..Color::WHITE };
            let g = Linear::new(iced::Degrees(90.0)).add_stop(0.0, white(0.0)).add_stop(0.5, white(0.4)).add_stop(1.0, white(0.0));
            r.with_layer(clip, |r| r.fill_quad(Quad { bounds: band, border: round, ..Default::default() }, iced::Background::Gradient(g.into())));
        }
    }
}

impl<'a, M: 'a> From<Bar> for Element<'a, M> {
    fn from(b: Bar) -> Self {
        Element::new(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheen_crosses_the_bar_and_repeats() {
        assert!((sheen_at(0.0) + 0.5).abs() < 1e-5);
        assert!((sheen_at(0.8) - 0.5).abs() < 1e-5);
        assert!(sheen_at(1.59) > 1.4);
        assert!((sheen_at(1.6) - sheen_at(0.0)).abs() < 1e-4);
    }

    #[test]
    fn the_sheen_follows_the_display_and_stops_when_paused() {
        let now = Instant::now();
        let c = Color::WHITE;
        assert!(bar(0.5, c, c, now, true).wants_frames(), "a running copy's sheen asks for every display frame");
        assert!(!bar(0.5, c, c, now, false).wants_frames(), "a paused copy asks for no frames");
    }
}
