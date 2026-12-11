//! The file view: ONE widget that lays out and draws only the visible rows (list) or cells (icons), with its
//! own spring/momentum scrolling (minice-ui `scroll_physics`), hover and selection springs, rubber-band
//! selection and a crossfade between modes. A 100k-entry folder costs the same per frame as a 100-entry one.
//!
//! The widget never touches the filesystem. It reports intent (`ViewEvent`) and publishes its geometry
//! through a shared cell so the app can hit-test drops and place the rename field.
use crate::kind::Kind;
use crate::model::{Listing, SortKey, F_HIDDEN, F_LINK};
use crate::ui::icons::{Icons, Special};
use crate::ui::{HAIRLINE, ICON_BACKING, SEL_INACTIVE, ZEBRA};
use iced::advanced::image::Renderer as _;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::svg::Renderer as _;
use iced::advanced::text::{self, Renderer as _};
use iced::advanced::widget::{tree, Tree};
use iced::advanced::{Clipboard, Shell, Widget};
use iced::keyboard::Modifiers;
use iced::mouse::{self, Cursor, ScrollDelta};
use iced::{alignment, keyboard, touch, window, Border, Color, Element, Event, Font, Length, Pixels, Point, Radians, Rectangle, Size, Vector};
use minice_ui::scroll_physics::{Physics, LINE_PX};
use minice_ui::spring::Spring;
use minice_ui::squircle::{self, Radii};
use minice_ui::text_fit::Fitter;
use minice_ui::theme::{rgba, with_alpha, ACCENT, FONT, FONT_MEDIUM, TEXT, TEXT_SECONDARY};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const HEADER_H: f32 = 28.0;
pub const ROW_H: f32 = 24.0;
pub const ICON: f32 = 64.0;
pub const CELL_W: f32 = 108.0;
pub const CELL_H: f32 = 118.0;
pub const GRID_PAD: f32 = 14.0;
const LABEL_LINE: f32 = 16.0;
const TEXT_SIZE: f32 = 13.0;
const SMALL_ICON: f32 = 16.0;
const FADE: Duration = Duration::from_millis(180);
const THUMB_FADE: Duration = Duration::from_millis(220);
const DRAG_THRESHOLD: f32 = 5.0;

static TRACE_T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// `MINICE_SCROLL_TRACE=<file>`: append `t_ms offset` per drawn frame (same format as minice-ui's SmoothScroll,
/// judged by tools/perf.py and shell/tools/scroll-test).
fn scroll_trace(t_ms: f64, offset: f32) {
    use std::io::Write;
    static F: std::sync::OnceLock<Option<std::sync::Mutex<std::fs::File>>> = std::sync::OnceLock::new();
    let f = F.get_or_init(|| std::env::var_os("MINICE_SCROLL_TRACE").and_then(|p| std::fs::OpenOptions::new().create(true).append(true).open(p).ok()).map(std::sync::Mutex::new));
    if let Some(f) = f {
        if let Ok(mut f) = f.lock() {
            let _ = writeln!(f, "{t_ms:.3} {offset:.4}");
        }
    }
}

/// `MINICE_FILES_TRACE=1`: log the first frame after launch and each folder's first paint with items.
pub fn trace_start(t0: Instant) {
    let _ = TRACE_T0.set(t0);
}

/// Milliseconds since process start when tracing, else None.
pub fn trace_ms() -> Option<f64> {
    TRACE_T0.get().map(|t| t.elapsed().as_secs_f64() * 1000.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Icons,
    List,
}

/// Where things are, published every frame for the app's hit tests (window coordinates).
#[derive(Clone, Copy, Debug, Default)]
pub struct Geom {
    pub bounds: Rectangle,
    pub offset: f32,
    pub mode: Mode,
    pub cols: usize,
    pub cell_w: f32,
    pub count: usize,
    pub gen: u64,
}

impl Geom {
    fn top(&self) -> f32 {
        match self.mode {
            Mode::List => self.bounds.y + HEADER_H,
            Mode::Icons => self.bounds.y + GRID_PAD,
        }
    }
    /// Order position under a window point.
    pub fn hit(&self, p: Point) -> Option<usize> {
        if !self.bounds.contains(p) || p.y < self.top() {
            return None;
        }
        match self.mode {
            Mode::List => {
                let row = ((p.y - self.top() + self.offset) / ROW_H).floor();
                (row >= 0.0 && (row as usize) < self.count).then_some(row as usize)
            }
            Mode::Icons => {
                let x = p.x - self.bounds.x - GRID_PAD;
                if x < 0.0 || self.cols == 0 {
                    return None;
                }
                let col = (x / self.cell_w).floor() as usize;
                let row = ((p.y - self.top() + self.offset) / CELL_H).floor();
                if col >= self.cols || row < 0.0 {
                    return None;
                }
                let pos = row as usize * self.cols + col;
                let r = self.item_rect(pos);
                (pos < self.count && r.contains(p)).then_some(pos)
            }
        }
    }
    /// The hit area of an item (list: the row; icons: icon + label block).
    pub fn item_rect(&self, pos: usize) -> Rectangle {
        match self.mode {
            Mode::List => Rectangle { x: self.bounds.x + 8.0, y: self.top() + pos as f32 * ROW_H - self.offset, width: self.bounds.width - 16.0, height: ROW_H },
            Mode::Icons => {
                let cols = self.cols.max(1);
                let (row, col) = (pos / cols, pos % cols);
                let x = self.bounds.x + GRID_PAD + col as f32 * self.cell_w;
                let y = self.top() + row as f32 * CELL_H - self.offset;
                Rectangle { x: x + (self.cell_w - CELL_W) / 2.0 + 2.0, y: y + 2.0, width: CELL_W - 4.0, height: CELL_H - 8.0 }
            }
        }
    }
    /// Where the inline rename field goes.
    pub fn label_rect(&self, pos: usize) -> Rectangle {
        let r = self.item_rect(pos);
        match self.mode {
            Mode::List => Rectangle { x: r.x + 30.0, y: r.y + 1.0, width: (name_col_width(self.bounds.width) - 40.0).max(80.0), height: ROW_H - 2.0 },
            Mode::Icons => Rectangle { x: r.x - 6.0, y: r.y + 8.0 + ICON + 4.0, width: r.width + 12.0, height: 24.0 },
        }
    }
}

fn name_col_width(w: f32) -> f32 {
    (w - 16.0 - DATE_W - SIZE_W - KIND_W).max(160.0)
}
const DATE_W: f32 = 176.0;
const SIZE_W: f32 = 86.0;
const KIND_W: f32 = 150.0;

#[derive(Clone, Debug)]
pub enum ViewEvent {
    /// Click on an item (order position) or the background (None).
    Select { pos: Option<usize>, mods: Modifiers },
    Open(usize),
    Context { pos: Option<usize>, at: Point },
    /// Rubber band: the positions inside it (the app adds the selection from when the band began if additive).
    Band(Vec<usize>),
    DragStart { at: Point },
    Sort(SortKey),
    Visible { first: usize, last: usize },
}

pub struct Thumb {
    pub handle: iced::advanced::image::Handle,
    pub w: u32,
    pub h: u32,
    pub born: Instant,
}

pub struct FileView<'a, Message> {
    listing: &'a Listing,
    icons: &'a Icons,
    thumbs: &'a HashMap<u32, Thumb>,
    specials: &'a HashMap<u32, Special>,
    mode: Mode,
    focused: bool,
    reveal: (u64, Option<usize>),
    renaming: Option<u32>,
    drag_over: Option<Point>,
    dragging: bool,
    cut: Option<&'a HashSet<u32>>,
    geom: Rc<Cell<Geom>>,
    on_event: Box<dyn Fn(ViewEvent) -> Message + 'a>,
}

#[allow(clippy::too_many_arguments)]
pub fn file_view<'a, Message>(listing: &'a Listing, icons: &'a Icons, thumbs: &'a HashMap<u32, Thumb>, specials: &'a HashMap<u32, Special>, mode: Mode, geom: Rc<Cell<Geom>>, on_event: impl Fn(ViewEvent) -> Message + 'a) -> FileView<'a, Message> {
    FileView { listing, icons, thumbs, specials, mode, focused: true, reveal: (0, None), renaming: None, drag_over: None, dragging: false, cut: None, geom, on_event: Box::new(on_event) }
}

impl<'a, Message> FileView<'a, Message> {
    pub fn focused(mut self, f: bool) -> Self {
        self.focused = f;
        self
    }
    /// Scroll so that order position `pos` is visible whenever `stamp` changes.
    pub fn reveal(mut self, stamp: u64, pos: Option<usize>) -> Self {
        self.reveal = (stamp, pos);
        self
    }
    pub fn renaming(mut self, idx: Option<u32>) -> Self {
        self.renaming = idx;
        self
    }
    /// The app's internal drag: the pointer position (window coordinates), to highlight the folder under it.
    pub fn drag_over(mut self, p: Option<Point>, dragging: bool) -> Self {
        self.drag_over = p;
        self.dragging = dragging;
        self
    }
    pub fn cut(mut self, c: Option<&'a HashSet<u32>>) -> Self {
        self.cut = c;
        self
    }
}

struct Press {
    origin: Point,
    pos: Option<usize>,
    /// Pressed on an already selected item: single-select on release unless it turns into a drag.
    deferred: bool,
    band: bool,
    dragged: bool,
}

/// A finger on the view (touch screens: a tap opens, a drag scrolls, like a phone's file manager).
struct TouchPress {
    id: touch::Finger,
    origin: Point,
    last: Point,
    moved: bool,
}

struct State {
    phys: Physics,
    touch: Option<TouchPress>,
    epoch: Instant,
    gen: u64,
    mode: Mode,
    fade_from: Option<(Mode, Instant)>,
    cols: usize,
    cell_w: f32,
    content_h: f32,
    hover: Option<u32>,
    springs: Vec<(u32, Spring, Spring)>,
    last_tick: Option<Instant>,
    mods: Modifiers,
    press: Option<Press>,
    band: Option<(Point, Point)>,
    last_click: Option<(usize, Instant)>,
    revealed: u64,
    visible: (usize, usize, u64),
    fitter: RefCell<Fitter>,
    labels: RefCell<HashMap<(u32, u32), Vec<(String, f32)>>>,
    cursor: Option<Point>,
    last_sel: HashSet<u32>,
    traced: Cell<(bool, u64)>,
}

impl State {
    fn secs(&self, t: Instant) -> f64 {
        t.saturating_duration_since(self.epoch).as_secs_f64()
    }
    fn top(&self, b: Rectangle) -> f32 {
        match self.mode {
            Mode::List => b.y + HEADER_H,
            Mode::Icons => b.y + GRID_PAD,
        }
    }
    fn geom(&self, b: Rectangle, count: usize) -> Geom {
        Geom { bounds: b, offset: self.phys.offset(), mode: self.mode, cols: self.cols, cell_w: self.cell_w, count, gen: self.gen }
    }
    fn spring_mut(&mut self, idx: u32) -> &mut (u32, Spring, Spring) {
        if let Some(i) = self.springs.iter().position(|s| s.0 == idx) {
            return &mut self.springs[i];
        }
        self.springs.push((idx, Spring::new(0.0, 420.0), Spring::new(0.0, 520.0)));
        self.springs.last_mut().unwrap()
    }
    /// (hover alpha, selection alpha) of an entry.
    fn anim(&self, idx: u32, selected: bool) -> (f32, f32) {
        match self.springs.iter().find(|s| s.0 == idx) {
            Some((_, h, s)) => (h.value, s.value),
            None => (0.0, if selected { 1.0 } else { 0.0 }),
        }
    }
}

type R = iced::Renderer;
type P = <R as text::Renderer>::Paragraph;

impl<'a, Message> FileView<'a, Message> {
    fn metrics(&self, st: &mut State, size: Size) {
        let count = self.listing.order.len();
        match st.mode {
            Mode::List => {
                st.cols = 1;
                st.cell_w = size.width;
                st.content_h = HEADER_H + count as f32 * ROW_H + 8.0;
            }
            Mode::Icons => {
                let avail = (size.width - 2.0 * GRID_PAD).max(CELL_W);
                st.cols = ((avail / CELL_W).floor() as usize).max(1);
                st.cell_w = avail / st.cols as f32;
                let rows = count.div_ceil(st.cols);
                st.content_h = GRID_PAD + rows as f32 * CELL_H + GRID_PAD;
            }
        }
        st.phys.set_bounds(st.content_h, size.height);
    }

    fn selected(&self, idx: u32) -> bool {
        self.listing.selected.contains(&idx)
    }

    fn band_positions(&self, st: &State, b: Rectangle, a: Point, c: Point) -> Vec<usize> {
        // a, c in content coordinates (offset already added)
        let g = Geom { offset: 0.0, ..st.geom(b, self.listing.order.len()) };
        let r = Rectangle { x: a.x.min(c.x), y: a.y.min(c.y), width: (a.x - c.x).abs(), height: (a.y - c.y).abs() };
        let n = self.listing.order.len();
        let (first, last) = match st.mode {
            Mode::List => (((r.y - g.top()) / ROW_H).floor().max(0.0) as usize, ((r.y + r.height - g.top()) / ROW_H).ceil().max(0.0) as usize),
            Mode::Icons => {
                let r0 = ((r.y - g.top()) / CELL_H).floor().max(0.0) as usize;
                let r1 = ((r.y + r.height - g.top()) / CELL_H).ceil().max(0.0) as usize;
                (r0 * st.cols, (r1 + 1) * st.cols)
            }
        };
        (first..last.min(n)).filter(|&p| intersects(g.item_rect(p), r)).collect()
    }
}

fn intersects(a: Rectangle, b: Rectangle) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

impl<'a, Message> Widget<Message, iced::Theme, R> for FileView<'a, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(State {
            phys: Physics::new(),
            epoch: Instant::now(),
            gen: self.listing.gen,
            mode: self.mode,
            fade_from: None,
            cols: 1,
            cell_w: CELL_W,
            content_h: 0.0,
            hover: None,
            springs: Vec::new(),
            last_tick: None,
            mods: Modifiers::default(),
            press: None,
            touch: None,
            band: None,
            last_click: None,
            revealed: 0,
            visible: (usize::MAX, 0, 0),
            fitter: RefCell::new(Fitter::new()),
            labels: RefCell::new(HashMap::new()),
            cursor: None,
            last_sel: HashSet::new(),
            traced: Cell::new((false, 0)),
        })
    }
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, tree: &mut Tree, _r: &R, limits: &layout::Limits) -> layout::Node {
        let size = limits.max();
        let st = tree.state.downcast_mut::<State>();
        if st.gen != self.listing.gen {
            // another folder: start at the top, forget per-item animation and label caches
            st.gen = self.listing.gen;
            st.phys = Physics::new();
            st.springs.clear();
            st.labels.borrow_mut().clear();
            st.press = None;
            st.band = None;
            st.visible = (usize::MAX, 0, 0);
        }
        if st.mode != self.mode {
            st.fade_from = Some((st.mode, Instant::now()));
            st.mode = self.mode;
            st.visible = (usize::MAX, 0, 0);
        }
        self.metrics(st, size);
        layout::Node::new(size)
    }

    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: Cursor, _r: &R, _c: &mut dyn Clipboard, shell: &mut Shell<'_, Message>, _v: &Rectangle) {
        let b = layout.bounds();
        let st = tree.state.downcast_mut::<State>();
        self.metrics(st, b.size());
        let count = self.listing.order.len();
        let g = st.geom(b, count);
        self.geom.set(g);
        let over = cursor.position_over(b);

        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => st.mods = *m,
            Event::Mouse(mouse::Event::CursorLeft) => {
                if let Some(old) = st.hover.take() {
                    st.spring_mut(old).1.set_target(0.0);
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if over.is_some() && !self.dragging => {
                let now = st.secs(Instant::now());
                match *delta {
                    ScrollDelta::Lines { y, .. } => st.phys.wheel(-y * LINE_PX),
                    ScrollDelta::Pixels { y, .. } => st.phys.finger(-y, now),
                }
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                st.cursor = Some(*position);
                let target = if self.dragging { self.drag_over } else { over };
                let hov = target.and_then(|p| g.hit(p)).map(|pos| self.listing.order[pos]);
                if hov != st.hover {
                    if let Some(old) = st.hover {
                        st.spring_mut(old).1.set_target(0.0);
                    }
                    if let Some(new) = hov {
                        st.spring_mut(new).1.set_target(1.0);
                    }
                    st.hover = hov;
                    shell.request_redraw();
                }
                if let Some(p) = &mut st.press {
                    let moved = position.distance(p.origin) > DRAG_THRESHOLD;
                    if p.band {
                        let off = st.phys.offset();
                        let a = p.origin + Vector::new(0.0, 0.0);
                        let a_content = Point::new(a.x, a.y);
                        let _ = a_content;
                        let start = st.band.map(|(s, _)| s).unwrap_or(Point::new(p.origin.x, p.origin.y + off));
                        let now = Point::new(position.x, position.y + off);
                        st.band = Some((start, now));
                        let positions = self.band_positions(st, b, start, now);
                        shell.publish((self.on_event)(ViewEvent::Band(positions)));
                        shell.request_redraw();
                    } else if moved && !p.dragged && p.pos.is_some() {
                        p.dragged = true;
                        p.deferred = false;
                        shell.publish((self.on_event)(ViewEvent::DragStart { at: *position }));
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if TRACE_T0.get().is_some() {
                    eprintln!("minice-files trace: view press at {:?} over={:?}", cursor.position(), over);
                }
                let Some(p) = over else { return };
                if p.y < b.y + HEADER_H && st.mode == Mode::List {
                    // column header: sort
                    let x = p.x - b.x;
                    let nw = name_col_width(b.width) + 8.0;
                    let key = if x < nw {
                        SortKey::Name
                    } else if x < nw + DATE_W {
                        SortKey::Modified
                    } else if x < nw + DATE_W + SIZE_W {
                        SortKey::Size
                    } else {
                        SortKey::Kind
                    };
                    shell.publish((self.on_event)(ViewEvent::Sort(key)));
                    shell.capture_event();
                    return;
                }
                let hit = g.hit(p);
                let now = Instant::now();
                if let (Some(pos), Some((lp, lt))) = (hit, st.last_click) {
                    if lp == pos && now.duration_since(lt) < Duration::from_millis(420) && st.mods.is_empty() {
                        st.last_click = None;
                        st.press = None;
                        shell.publish((self.on_event)(ViewEvent::Open(pos)));
                        shell.capture_event();
                        return;
                    }
                }
                st.last_click = hit.map(|pos| (pos, now));
                let selected = hit.map(|pos| self.selected(self.listing.order[pos])).unwrap_or(false);
                let plain = !(st.mods.control() || st.mods.shift());
                let deferred = selected && plain;
                if !deferred {
                    shell.publish((self.on_event)(ViewEvent::Select { pos: hit, mods: st.mods }));
                }
                st.press = Some(Press { origin: p, pos: hit, deferred, band: hit.is_none(), dragged: false });
                st.band = None;
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(p) = st.press.take() {
                    if p.deferred && !p.dragged {
                        shell.publish((self.on_event)(ViewEvent::Select { pos: p.pos, mods: Modifiers::default() }));
                    }
                    if st.band.take().is_some() {
                        shell.request_redraw();
                    }
                }
            }
            Event::Touch(touch::Event::FingerPressed { id, position }) if st.touch.is_none() && b.contains(*position) => {
                st.touch = Some(TouchPress { id: *id, origin: *position, last: *position, moved: false });
                shell.capture_event();
            }
            Event::Touch(touch::Event::FingerMoved { id, position }) if st.touch.as_ref().is_some_and(|t| t.id == *id) => {
                let now = st.secs(Instant::now());
                let t = st.touch.as_mut().expect("checked");
                t.moved |= position.distance(t.origin) > DRAG_THRESHOLD;
                if t.moved {
                    let dy = position.y - t.last.y;
                    t.last = *position;
                    st.phys.finger(-dy, now);
                    shell.request_redraw();
                }
                shell.capture_event();
            }
            Event::Touch(touch::Event::FingerLifted { id, position } | touch::Event::FingerLost { id, position }) if st.touch.as_ref().is_some_and(|t| t.id == *id) => {
                let t = st.touch.take().expect("checked");
                if t.moved {
                    st.phys.release();
                    shell.request_redraw();
                } else if matches!(event, Event::Touch(touch::Event::FingerLifted { .. })) {
                    if let Some(pos) = g.hit(*position) {
                        shell.publish((self.on_event)(ViewEvent::Open(pos)));
                    }
                }
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                let Some(p) = over else { return };
                let hit = g.hit(p);
                if let Some(pos) = hit {
                    if !self.selected(self.listing.order[pos]) {
                        shell.publish((self.on_event)(ViewEvent::Select { pos: Some(pos), mods: Modifiers::default() }));
                    }
                }
                shell.publish((self.on_event)(ViewEvent::Context { pos: hit, at: p }));
                shell.capture_event();
            }
            Event::Window(window::Event::RedrawRequested(now)) => {
                let now = *now;
                let dt = st.last_tick.map(|t| now.saturating_duration_since(t)).unwrap_or(Duration::from_millis(16)).min(Duration::from_millis(64));
                st.last_tick = Some(now);
                let t = st.secs(now);
                let mut animating = st.phys.tick(t);
                if st.content_h > b.height {
                    scroll_trace(now.duration_since(st.epoch).as_secs_f64() * 1000.0, st.phys.offset());
                }
                // reveal (keyboard navigation): spring the minimal distance
                if self.reveal.0 != st.revealed {
                    st.revealed = self.reveal.0;
                    if let Some(pos) = self.reveal.1 {
                        let r = st.geom(b, count).item_rect(pos);
                        let (top, bottom) = (st.top(b) + 2.0, b.y + b.height - 6.0);
                        let d = if r.y < top { r.y - top } else if r.y + r.height > bottom { r.y + r.height - bottom } else { 0.0 };
                        if d != 0.0 {
                            st.phys.wheel(d);
                            animating = true;
                        }
                    }
                }
                // hover/selection springs
                let listing = self.listing;
                for s in st.springs.iter_mut() {
                    let sel = listing.selected.contains(&s.0);
                    s.2.set_target(if sel { 1.0 } else { 0.0 });
                    s.1.step(dt);
                    s.2.step(dt);
                }
                // selection changes of visible items animate from what was shown last frame
                let mut shown = HashSet::new();
                for pos in visible_positions(st, b, count) {
                    let idx = listing.order[pos];
                    let sel = listing.selected.contains(&idx);
                    if sel {
                        shown.insert(idx);
                    }
                    let was = st.last_sel.contains(&idx);
                    if was != sel && !st.springs.iter().any(|s| s.0 == idx) {
                        let s = st.spring_mut(idx);
                        s.2 = Spring::new(if was { 1.0 } else { 0.0 }, 520.0);
                        s.2.set_target(if sel { 1.0 } else { 0.0 });
                    }
                }
                st.last_sel = shown;
                let hover = st.hover;
                st.springs.retain(|s| {
                    let sel = listing.selected.contains(&s.0);
                    let rest = s.1.settled() && s.1.value == 0.0 && s.2.settled() && s.2.value == if sel { 1.0 } else { 0.0 };
                    !rest || Some(s.0) == hover
                });
                if st.springs.iter().any(|s| !s.1.settled() || !s.2.settled()) {
                    animating = true;
                }
                if let Some((_, t0)) = st.fade_from {
                    if now.saturating_duration_since(t0) >= FADE {
                        st.fade_from = None;
                    } else {
                        animating = true;
                    }
                }
                if self.thumbs.values().any(|t| now.saturating_duration_since(t.born) < THUMB_FADE) {
                    animating = true;
                }
                // tell the app what is visible (thumbnails)
                let (first, last) = visible_range(st, b, count);
                if (first, last, st.gen) != st.visible && !st.phys.moving() || (st.visible.0 == usize::MAX && count > 0) {
                    st.visible = (first, last, st.gen);
                    shell.publish((self.on_event)(ViewEvent::Visible { first, last }));
                }
                if animating {
                    shell.request_redraw();
                }
                self.geom.set(st.geom(b, count));
            }
            _ => {}
        }
    }

    fn draw(&self, tree: &Tree, renderer: &mut R, _theme: &iced::Theme, _style: &renderer::Style, layout: Layout<'_>, _cursor: Cursor, _viewport: &Rectangle) {
        let st = tree.state.downcast_ref::<State>();
        let b = layout.bounds();
        let now = Instant::now();
        if let Some(t0) = TRACE_T0.get() {
            let (first, gen) = st.traced.get();
            if !first {
                eprintln!("minice-files trace: first frame {:.1} ms after start", now.duration_since(*t0).as_secs_f64() * 1000.0);
            }
            let n = self.listing.order.len();
            if gen != self.listing.gen && n > 0 {
                eprintln!(
                    "minice-files trace: folder gen {} first paint {:.1} ms after navigation ({} shown, listing {})",
                    self.listing.gen,
                    now.duration_since(self.listing.started).as_secs_f64() * 1000.0,
                    n,
                    if self.listing.complete { "complete" } else { "streaming" }
                );
                st.traced.set((true, self.listing.gen));
            } else {
                st.traced.set((true, gen));
            }
        }
        let (cur, prev) = match st.fade_from {
            Some((m, t0)) => {
                let t = (now.saturating_duration_since(t0).as_secs_f32() / FADE.as_secs_f32()).clamp(0.0, 1.0);
                let e = t * t * (3.0 - 2.0 * t);
                (e, Some((m, 1.0 - e)))
            }
            None => (1.0, None),
        };
        renderer.with_layer(b, |r| {
            if let Some((m, a)) = prev {
                self.draw_mode(r, st, b, m, a, now);
            }
            self.draw_mode(r, st, b, st.mode, cur, now);
            // macOS: a hairline under the toolbar appears once the icons scroll under it
            let under = (st.phys.offset() / 8.0).clamp(0.0, 1.0) * if st.mode == Mode::Icons { cur } else { 0.0 };
            if under > 0.0 {
                r.fill_quad(Quad { bounds: Rectangle { x: b.x, y: b.y, width: b.width, height: 1.0 }, ..Default::default() }, with_alpha(HAIRLINE, HAIRLINE.a * 1.6 * under));
            }
            if let Some((a, c)) = st.band {
                let off = st.phys.offset();
                let rect = Rectangle { x: a.x.min(c.x), y: a.y.min(c.y) - off, width: (a.x - c.x).abs(), height: (a.y - c.y).abs() };
                if let Some(rect) = rect.intersection(&b) {
                    r.fill_quad(Quad { bounds: rect, border: Border { color: rgba(255, 255, 255, 0.45), width: 1.0, radius: 2.0.into() }, ..Default::default() }, rgba(255, 255, 255, 0.10));
                }
            }
        });
    }

    fn mouse_interaction(&self, _t: &Tree, _l: Layout<'_>, _c: Cursor, _v: &Rectangle, _r: &R) -> mouse::Interaction {
        mouse::Interaction::None
    }
}

fn visible_range(st: &State, b: Rectangle, count: usize) -> (usize, usize) {
    let off = st.phys.offset().max(0.0);
    let h = b.height;
    match st.mode {
        Mode::List => {
            let first = (off / ROW_H).floor() as usize;
            let last = (((off + h) / ROW_H).ceil() as usize + 1).min(count);
            (first.min(count), last)
        }
        Mode::Icons => {
            let r0 = ((off - GRID_PAD) / CELL_H).floor().max(0.0) as usize;
            let r1 = ((off + h) / CELL_H).ceil() as usize + 1;
            ((r0 * st.cols).min(count), (r1 * st.cols).min(count))
        }
    }
}

fn visible_positions(st: &State, b: Rectangle, count: usize) -> Vec<usize> {
    let (a, z) = visible_range(st, b, count);
    (a..z).collect()
}

impl<'a, Message> FileView<'a, Message> {
    fn special(&self, idx: u32) -> Special {
        self.specials.get(&idx).copied().unwrap_or(Special::None)
    }

    fn icon_for(&self, idx: u32, open: bool) -> &iced::widget::svg::Handle {
        let e = self.listing.entry(idx);
        if e.is_dir() {
            if open {
                return &self.icons.folder_open;
            }
            return self.icons.folder_for(self.special(idx));
        }
        self.icons.kind(e.kind)
    }

    fn drop_target(&self, st: &State, b: Rectangle) -> Option<u32> {
        let p = self.drag_over?;
        let pos = st.geom(b, self.listing.order.len()).hit(p)?;
        let idx = self.listing.order[pos];
        (self.listing.entry(idx).is_dir() && !self.listing.selected.contains(&idx)).then_some(idx)
    }

    fn item_alpha(&self, idx: u32) -> f32 {
        let e = self.listing.entry(idx);
        let mut a: f32 = 1.0;
        if e.flags & F_HIDDEN != 0 {
            a *= 0.55;
        }
        if self.cut.map(|c| c.contains(&idx)).unwrap_or(false) {
            a *= 0.45;
        }
        a
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_icon_or_thumb(&self, r: &mut R, idx: u32, rect: Rectangle, size: f32, alpha: f32, now: Instant, open: bool, clip: Rectangle) {
        if let Some(t) = self.thumbs.get(&idx) {
            let fade = (now.saturating_duration_since(t.born).as_secs_f32() / THUMB_FADE.as_secs_f32()).clamp(0.0, 1.0);
            let s = (size / t.w.max(t.h) as f32).min(if size > 32.0 { 1.0 } else { 4.0 });
            let (w, h) = ((t.w as f32 * s).round().max(1.0), (t.h as f32 * s).round().max(1.0));
            let ib = Rectangle { x: (rect.x + (size - w) / 2.0).round(), y: (rect.y + size - h - if size > 32.0 { 2.0 } else { 0.0 } - (size - h) / 2.0 * if size > 32.0 { 0.0 } else { 1.0 }).round(), width: w, height: h };
            if fade < 1.0 {
                r.draw_svg(iced::advanced::svg::Svg { handle: self.icon_for(idx, open).clone(), color: None, rotation: Radians(0.0), opacity: alpha * (1.0 - fade) }, rect, clip);
            }
            if size > 32.0 {
                // a thin frame and a soft shadow make photos sit on the background
                r.fill_quad(Quad { bounds: Rectangle { x: ib.x - 1.0, y: ib.y - 1.0, width: ib.width + 2.0, height: ib.height + 2.0 }, border: Border { color: rgba(255, 255, 255, 0.22 * fade * alpha), width: 1.0, radius: 4.0.into() }, shadow: iced::Shadow { color: rgba(0, 0, 0, 0.35 * fade * alpha), offset: Vector::new(0.0, 1.5), blur_radius: 4.0 }, ..Default::default() }, rgba(0, 0, 0, 0.0));
            }
            r.draw_image(
                iced::advanced::image::Image { handle: t.handle.clone(), filter_method: iced::advanced::image::FilterMethod::Linear, rotation: Radians(0.0), border_radius: 3.0.into(), opacity: alpha * fade, snap: true },
                ib,
                clip,
            );
            return;
        }
        r.draw_svg(iced::advanced::svg::Svg { handle: self.icon_for(idx, open).clone(), color: None, rotation: Radians(0.0), opacity: alpha }, rect, clip);
    }

    fn label_lines(&self, st: &State, idx: u32, width: f32) -> Vec<(String, f32)> {
        let key = (idx, width as u32);
        if let Some(l) = st.labels.borrow().get(&key) {
            return l.clone();
        }
        let name = &self.listing.entry(idx).name;
        let lines = st.fitter.borrow_mut().two_lines::<P>(name, width, TEXT_SIZE, FONT);
        let mut labels = st.labels.borrow_mut();
        if labels.len() > 4000 {
            labels.clear();
        }
        labels.insert(key, lines.clone());
        lines
    }

    fn draw_mode(&self, r: &mut R, st: &State, b: Rectangle, mode: Mode, alpha: f32, now: Instant) {
        if alpha <= 0.001 {
            return;
        }
        match mode {
            Mode::List => self.draw_list(r, st, b, alpha, now),
            Mode::Icons => self.draw_icons(r, st, b, alpha, now),
        }
    }

    fn draw_icons(&self, r: &mut R, st: &State, b: Rectangle, alpha: f32, now: Instant) {
        let count = self.listing.order.len();
        let avail = (b.width - 2.0 * GRID_PAD).max(CELL_W);
        let cols = ((avail / CELL_W).floor() as usize).max(1);
        let g = Geom { cols, cell_w: avail / cols as f32, mode: Mode::Icons, ..st.geom(b, count) };
        let off = st.phys.offset();
        let r0 = ((off - GRID_PAD) / CELL_H).floor().max(0.0) as usize;
        let r1 = ((off + b.height) / CELL_H).ceil() as usize + 1;
        let (first, last) = ((r0 * cols).min(count), (r1 * cols).min(count));
        let target = self.drop_target(st, b);
        let sel_color = if self.focused { ACCENT } else { SEL_INACTIVE };
        let mut backings = Vec::new();
        let mut capsules = Vec::new();
        let mut labels: Vec<(String, Point, Color, f32)> = Vec::new();
        for pos in first..last {
            let idx = self.listing.order[pos];
            let cell = g.item_rect(pos);
            let ia = self.item_alpha(idx) * alpha;
            let sel = self.selected(idx);
            let (ha, sa) = st.anim(idx, sel);
            let is_target = target == Some(idx);
            let icon_rect = Rectangle { x: (cell.x + (cell.width - ICON) / 2.0).round(), y: cell.y + 6.0, width: ICON, height: ICON };
            let back = Rectangle { x: icon_rect.x - 6.0, y: icon_rect.y - 5.0, width: ICON + 12.0, height: ICON + 10.0 };
            // backing: selection (and a faint hover / drop-target backing)
            let back_a = (sa * 1.0).max(ha * 0.45).max(if is_target { 1.0 } else { 0.0 });
            if back_a > 0.01 {
                backings.push((back, Radii::from(8.0), with_alpha(ICON_BACKING, ICON_BACKING.a * back_a * alpha)));
            }
            self.draw_icon_or_thumb(r, idx, icon_rect, ICON, ia, now, is_target, b);
            if self.renaming == Some(idx) {
                continue;
            }
            let lw = cell.width + 4.0;
            let lines = self.label_lines(st, idx, lw - 12.0);
            let mut y = icon_rect.y + ICON + 6.0;
            for (line, w) in lines.iter() {
                let cx = cell.x + cell.width / 2.0;
                if sa > 0.01 {
                    let cap = Rectangle { x: (cx - w / 2.0 - 5.0).round(), y, width: (w + 10.0).round(), height: LABEL_LINE + 1.0 };
                    capsules.push((cap, Radii::from((LABEL_LINE + 1.0) / 2.0), with_alpha(sel_color, sel_color.a * sa * alpha)));
                }
                let tc = if sa > 0.5 && self.focused { Color::WHITE } else { TEXT };
                labels.push((line.clone(), Point::new(cx, y + (LABEL_LINE + 1.0) / 2.0), with_alpha(tc, tc.a * ia), lw));
                y += LABEL_LINE + 1.0;
            }
            if self.listing.entry(idx).flags & F_LINK != 0 {
                link_badge(r, Point::new(icon_rect.x + 4.0, icon_rect.y + ICON - 18.0), ia);
            }
        }
        // squircles go into their own layer below the icons of this layer? geometry draws above quads and
        // below images and text of the same layer, which is exactly backing < icon < label.
        squircle::fill_many(r, &backings);
        squircle::fill_many(r, &capsules);
        for (s, p, c, w) in labels {
            r.fill_text(text_spec(s, w, alignment::Horizontal::Center), p, c, b);
        }
    }

    fn draw_list(&self, r: &mut R, st: &State, b: Rectangle, alpha: f32, now: Instant) {
        let count = self.listing.order.len();
        let off = st.phys.offset();
        let top = b.y + HEADER_H;
        let rows = Rectangle { x: b.x, y: top, width: b.width, height: (b.height - HEADER_H).max(0.0) };
        let first = (off / ROW_H).floor().max(0.0) as usize;
        let last = (((off + rows.height) / ROW_H).ceil() as usize + 1).min(count);
        let nw = name_col_width(b.width);
        let x_name = b.x + 8.0;
        let x_date = x_name + nw;
        let x_size = x_date + DATE_W;
        let x_kind = x_size + SIZE_W;
        let target = self.drop_target(st, b);
        let sel_color = if self.focused { ACCENT } else { SEL_INACTIVE };
        r.with_layer(rows, |r| {
            // zebra stripes fill the whole view, also below the last row
            let total_rows = ((off + rows.height) / ROW_H).ceil() as usize + 1;
            for i in first..total_rows {
                if i % 2 == 1 {
                    let y = top + i as f32 * ROW_H - off;
                    r.fill_quad(Quad { bounds: Rectangle { x: b.x + 8.0, y, width: b.width - 16.0, height: ROW_H }, border: Border { radius: 6.0.into(), ..Default::default() }, ..Default::default() }, with_alpha(ZEBRA, ZEBRA.a * alpha));
                }
            }
            let mut pills = Vec::new();
            for pos in first..last {
                let idx = self.listing.order[pos];
                let sel = self.selected(idx);
                let (ha, sa) = st.anim(idx, sel);
                let y = top + pos as f32 * ROW_H - off;
                let row = Rectangle { x: b.x + 8.0, y, width: b.width - 16.0, height: ROW_H };
                if sa > 0.01 {
                    // runs of selected rows join: only the run's ends are rounded
                    let prev_sel = pos > 0 && self.selected(self.listing.order[pos - 1]);
                    let next_sel = pos + 1 < count && self.selected(self.listing.order[pos + 1]);
                    let (rt, rb) = (if prev_sel && sel { 0.0 } else { 6.0 }, if next_sel && sel { 0.0 } else { 6.0 });
                    pills.push((row, Radii([rt, rt, rb, rb]), with_alpha(sel_color, sel_color.a * sa * alpha)));
                } else if ha > 0.01 || target == Some(idx) {
                    let a = if target == Some(idx) { 0.16 } else { 0.06 * ha };
                    r.fill_quad(Quad { bounds: row, border: Border { radius: 6.0.into(), ..Default::default() }, ..Default::default() }, rgba(255, 255, 255, a * alpha));
                }
                if target == Some(idx) {
                    r.fill_quad(Quad { bounds: row, border: Border { radius: 6.0.into(), width: 2.0, color: with_alpha(ACCENT, alpha) }, ..Default::default() }, Color::TRANSPARENT);
                }
            }
            squircle::fill_many(r, &pills);
            for pos in first..last {
                let idx = self.listing.order[pos];
                let e = self.listing.entry(idx);
                let sel = self.selected(idx);
                let (_, sa) = st.anim(idx, sel);
                let ia = self.item_alpha(idx) * alpha;
                let y = top + pos as f32 * ROW_H - off;
                let cy = y + ROW_H / 2.0;
                let on_accent = sa > 0.5 && self.focused;
                let tc = with_alpha(if on_accent { Color::WHITE } else { TEXT }, ia * 0.95);
                let sc = with_alpha(if on_accent { rgba(255, 255, 255, 0.85) } else { TEXT_SECONDARY }, ia);
                let ir = Rectangle { x: x_name + 8.0, y: cy - SMALL_ICON / 2.0, width: SMALL_ICON, height: SMALL_ICON };
                self.draw_icon_or_thumb(r, idx, ir, SMALL_ICON, ia, now, target == Some(idx), rows);
                if self.renaming != Some(idx) {
                    let tx = ir.x + SMALL_ICON + 8.0;
                    let avail = x_date - tx - 12.0;
                    let name = st.fitter.borrow_mut().middle::<P>(&e.name, avail, TEXT_SIZE, FONT);
                    r.fill_text(text_spec(name, avail + 8.0, alignment::Horizontal::Left), Point::new(tx, cy), tc, rows);
                }
                r.fill_text(text_spec(date_text(e.mtime), DATE_W - 12.0, alignment::Horizontal::Left), Point::new(x_date, cy), sc, rows);
                let size = if e.is_dir() { "--".to_string() } else { crate::places::human_size(e.size) };
                r.fill_text(text_spec(size, SIZE_W - 14.0, alignment::Horizontal::Right), Point::new(x_size + SIZE_W - 18.0, cy), sc, rows);
                let kind = e.kind.label_for(&e.name, e.is_dir());
                let kind = st.fitter.borrow_mut().end::<P>(&kind, KIND_W - 14.0, TEXT_SIZE, FONT);
                r.fill_text(text_spec(kind, KIND_W - 10.0, alignment::Horizontal::Left), Point::new(x_kind, cy), sc, rows);
            }
        });
        // header (drawn last: rows scroll under it)
        let hb = Rectangle { x: b.x, y: b.y, width: b.width, height: HEADER_H };
        r.with_layer(hb, |r| {
            r.fill_quad(Quad { bounds: hb, ..Default::default() }, with_alpha(crate::ui::CONTENT_BG, alpha));
            r.fill_quad(Quad { bounds: Rectangle { x: b.x + 8.0, y: b.y + HEADER_H - 1.0, width: b.width - 16.0, height: 1.0 }, ..Default::default() }, with_alpha(HAIRLINE, HAIRLINE.a * alpha));
            let s = self.listing.sort;
            let cy = b.y + HEADER_H / 2.0;
            for (key, title, x, w, right) in [
                (SortKey::Name, "Name", x_name + 8.0, nw, false),
                (SortKey::Modified, "Date Modified", x_date, DATE_W, false),
                (SortKey::Size, "Size", x_size, SIZE_W - 18.0, true),
                (SortKey::Kind, "Kind", x_kind, KIND_W, false),
            ] {
                let active = s.key == key;
                let c = if active { TEXT } else { TEXT_SECONDARY };
                let font = if active { minice_ui::theme::FONT_SEMIBOLD } else { FONT_MEDIUM };
                let mut t = text_spec(title.to_string(), w, if right { alignment::Horizontal::Right } else { alignment::Horizontal::Left });
                t.font = font;
                t.size = Pixels(12.0);
                let tx = if right { x + w } else { x };
                r.fill_text(t, Point::new(tx, cy), with_alpha(c, c.a * alpha), hb);
                if active {
                    let tw = st.fitter.borrow_mut().width::<P>(title, 12.0, font);
                    let ax = if right { x + w - tw - 14.0 } else { x + tw + 5.0 };
                    let h = if s.ascending { &self.icons.sym.chevron_up } else { &self.icons.sym.chevron_down };
                    r.draw_svg(iced::advanced::svg::Svg { handle: h.clone(), color: Some(with_alpha(TEXT_SECONDARY, alpha)), rotation: Radians(0.0), opacity: 1.0 }, Rectangle { x: ax, y: cy - 5.0, width: 10.0, height: 10.0 }, hb);
                }
                if key != SortKey::Name {
                    r.fill_quad(Quad { bounds: Rectangle { x: x - 8.0, y: b.y + 7.0, width: 1.0, height: HEADER_H - 14.0 }, ..Default::default() }, with_alpha(HAIRLINE, HAIRLINE.a * alpha));
                }
            }
        });
        let _ = Kind::Folder;
    }
}

fn link_badge(r: &mut R, at: Point, a: f32) {
    let b = Rectangle { x: at.x, y: at.y, width: 14.0, height: 14.0 };
    r.fill_quad(Quad { bounds: b, border: Border { radius: 4.0.into(), width: 0.5, color: rgba(0, 0, 0, 0.3 * a) }, ..Default::default() }, rgba(255, 255, 255, 0.92 * a));
    let mut t = text_spec("\u{2197}".to_string(), 14.0, alignment::Horizontal::Center);
    t.size = Pixels(11.0);
    t.font = minice_ui::theme::FONT_SEMIBOLD;
    r.fill_text(t, Point::new(b.x + 7.0, b.y + 7.0), rgba(20, 20, 24, a), b);
}

fn text_spec(content: String, width: f32, align: alignment::Horizontal) -> text::Text<String, Font> {
    text::Text {
        content,
        bounds: Size::new(width.max(1.0), ROW_H),
        size: Pixels(TEXT_SIZE),
        line_height: text::LineHeight::Absolute(Pixels(LABEL_LINE)),
        font: FONT,
        align_x: align.into(),
        align_y: alignment::Vertical::Center,
        shaping: text::Shaping::Advanced,
        wrapping: text::Wrapping::None,
    }
}

/// "Today at 14:05", "Yesterday at 09:12", "12 Mar 2024 at 18:40".
pub fn date_text(secs: i64) -> String {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let t = secs as libc::time_t;
    // SAFETY: localtime_r writes into tm.
    unsafe { libc::localtime_r(&t, &mut tm) };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let mut tn: libc::tm = unsafe { std::mem::zeroed() };
    let n = now as libc::time_t;
    // SAFETY: as above.
    unsafe { libc::localtime_r(&n, &mut tn) };
    let days = |tm: &libc::tm| tm.tm_year as i64 * 400 + tm.tm_yday as i64;
    let dd = days(&tn) - days(&tm);
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let hm = format!("{:02}:{:02}", tm.tm_hour, tm.tm_min);
    match dd {
        0 => format!("Today at {hm}"),
        1 => format!("Yesterday at {hm}"),
        _ => format!("{} {} {} at {hm}", tm.tm_mday, M[tm.tm_mon.rem_euclid(12) as usize], tm.tm_year + 1900),
    }
}

impl<'a, Message: 'a> From<FileView<'a, Message>> for Element<'a, Message> {
    fn from(v: FileView<'a, Message>) -> Self {
        Element::new(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geom_hit_and_rects_roundtrip() {
        let g = Geom { bounds: Rectangle { x: 200.0, y: 52.0, width: 700.0, height: 500.0 }, offset: 30.0, mode: Mode::List, cols: 1, cell_w: 700.0, count: 100, gen: 1 };
        for pos in [0usize, 1, 5, 17] {
            let r = g.item_rect(pos);
            let c = Point::new(r.x + r.width / 2.0, r.y + r.height / 2.0);
            if g.bounds.contains(c) && c.y >= g.top() {
                assert_eq!(g.hit(c), Some(pos));
            }
        }
        let gi = Geom { mode: Mode::Icons, cols: 6, cell_w: (700.0 - 2.0 * GRID_PAD) / 6.0, offset: 0.0, ..g };
        for pos in [0usize, 5, 6, 13] {
            let r = gi.item_rect(pos);
            assert_eq!(gi.hit(Point::new(r.x + r.width / 2.0, r.y + r.height / 2.0)), Some(pos));
        }
        assert_eq!(gi.hit(Point::new(205.0, 60.0)), None, "the grid margin is background");
    }

    #[test]
    fn dates() {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        assert!(date_text(now).starts_with("Today at "));
        assert!(date_text(0).contains("1970") || date_text(0).contains("1969"));
    }
}
