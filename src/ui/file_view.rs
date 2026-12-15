//! The file view: ONE widget that lays out and draws only the visible rows (list) or cells (grid), with its
//! own spring/momentum scrolling (minice-glass `scroll_physics`), hover and selection springs, rubber-band
//! selection, a crossfade between modes and the items' entrance on every folder change (handoff §4 "Motion").
//! A 100k-entry folder costs the same per frame as a 100-entry one.
//!
//! The widget never touches the filesystem. It reports intent (`ViewEvent`) and publishes its geometry
//! through a shared cell so the app can hit-test drops and place the rename field.
use crate::lang::{tr, trf, trn};
use minice_glass::i18n;
use crate::model::{Listing, SortKey, F_HIDDEN, F_LINK};
use crate::ui::tiles::{self, Special};
use iced::advanced::image::Renderer as _;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::text::{self, Renderer as _};
use iced::advanced::widget::{tree, Tree};
use iced::advanced::{Clipboard, Shell, Widget};
use iced::keyboard::Modifiers;
use iced::mouse::{self, Cursor, ScrollDelta};
use iced::{alignment, keyboard, touch, window, Border, Color, Element, Event, Font, Length, Pixels, Point, Radians, Rectangle, Size, Vector};
use minice_glass::color::alpha as with_alpha;
use minice_glass::fonts::{MEDIUM, SANS};
use minice_glass::scroll_physics::{Physics, LINE_PX};
use minice_glass::spring::Spring;
use minice_glass::text_fit::Fitter;
use minice_glass::{glyph, motion, titlebar, Tokens};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// List: sticky header, row pitch (38 + a 1 px rule), the small tile.
pub const HEADER_H: f32 = 36.0;
pub const ROW_H: f32 = 39.0;
const LIST_TILE: f32 = 24.0;
/// Grid: padding, gap, and the cell at tile size 64 (min 112 wide, 126 high: 10 + tile + 8 + two lines + 6).
pub const GRID_PAD: f32 = 14.0;
pub const GAP: f32 = 6.0;
pub const TILE: f32 = 64.0;
const LABEL_LINE: f32 = 17.5;
const TEXT_SIZE: f32 = 13.0;
const FADE: Duration = Duration::from_millis(180);
const THUMB_FADE: Duration = Duration::from_millis(220);
const ENTER: Duration = Duration::from_millis(360);
const ENTER_STEP: Duration = Duration::from_millis(22);
const ENTER_CAP: Duration = Duration::from_millis(330);
const DRAG_THRESHOLD: f32 = 5.0;

/// Grid cell size for a tile size: (min width, height).
pub fn cell_for(tile: f32) -> (f32, f32) {
    (tile + 48.0, tile + 62.0)
}

/// Tile size for the zoom slider (0..1): 48 to 96, 64 at the middle third.
pub fn tile_for_zoom(z: f32) -> f32 {
    let z = z.clamp(0.0, 1.0);
    if z <= 0.5 {
        48.0 + (TILE - 48.0) * z / 0.5
    } else {
        TILE + (96.0 - TILE) * (z - 0.5) / 0.5
    }
    .round()
}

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
    Grid,
    List,
}

/// The list's metrics: Files (header 36, rows 39 with the rule, tile 24, four columns) or the file chooser (§6: header
/// 34, rows 40, tile 26, Name 58 % / Size 16 % / Modified 26 %, both numbers right-aligned).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListMetrics {
    pub header: f32,
    pub row: f32,
    pub tile: f32,
    pub tile_r: f32,
    pub chooser: bool,
}

impl ListMetrics {
    pub const FILES: ListMetrics = ListMetrics { header: HEADER_H, row: ROW_H, tile: LIST_TILE, tile_r: 7.0, chooser: false };
    pub const CHOOSER: ListMetrics = ListMetrics { header: 34.0, row: 41.0, tile: 26.0, tile_r: 8.0, chooser: true };
}

/// What the file chooser adds to the view: items it cannot take (drawn at 36 %, inert), check boxes for picking
/// several, and the item counts shown for folders.
pub struct ChooserLook<'a> {
    pub disabled: &'a HashSet<u32>,
    pub checks: bool,
    pub counts: &'a HashMap<u32, u32>,
}

/// Where things are, published every frame for the app's hit tests (window coordinates).
#[derive(Clone, Copy, Debug)]
pub struct Geom {
    pub bounds: Rectangle,
    pub offset: f32,
    pub mode: Mode,
    pub cols: usize,
    pub cell_w: f32,
    pub cell_h: f32,
    pub tile: f32,
    pub count: usize,
    pub list: ListMetrics,
}

impl Default for Geom {
    fn default() -> Self {
        let (w, h) = cell_for(TILE);
        Geom { bounds: Rectangle::default(), offset: 0.0, mode: Mode::Grid, cols: 1, cell_w: w, cell_h: h, tile: TILE, count: 0, list: ListMetrics::FILES }
    }
}

/// The grid for a width: (columns, cell width).
pub fn grid_columns(width: f32, tile: f32) -> (usize, f32) {
    let (min_w, _) = cell_for(tile);
    let avail = (width - 2.0 * GRID_PAD).max(min_w);
    let cols = (((avail + GAP) / (min_w + GAP)).floor() as usize).max(1);
    (cols, (avail - GAP * (cols - 1) as f32) / cols as f32)
}

impl Geom {
    fn top(&self) -> f32 {
        match self.mode {
            Mode::List => self.bounds.y + self.list.header,
            Mode::Grid => self.bounds.y + GRID_PAD,
        }
    }
    fn pitch(&self) -> f32 {
        match self.mode {
            Mode::List => self.list.row,
            Mode::Grid => self.cell_h + GAP,
        }
    }
    /// Order position under a window point.
    pub fn hit(&self, p: Point) -> Option<usize> {
        if !self.bounds.contains(p) || p.y < self.top() {
            return None;
        }
        match self.mode {
            Mode::List => {
                let row = ((p.y - self.top() + self.offset) / self.list.row).floor();
                (row >= 0.0 && (row as usize) < self.count).then_some(row as usize)
            }
            Mode::Grid => {
                let x = p.x - self.bounds.x - GRID_PAD;
                if x < 0.0 || self.cols == 0 {
                    return None;
                }
                let col = (x / (self.cell_w + GAP)).floor() as usize;
                let row = ((p.y - self.top() + self.offset) / self.pitch()).floor();
                if col >= self.cols || row < 0.0 {
                    return None;
                }
                let pos = row as usize * self.cols + col;
                (pos < self.count && self.item_rect(pos).contains(p)).then_some(pos)
            }
        }
    }
    /// The hit area of an item (list: the row; grid: the cell).
    pub fn item_rect(&self, pos: usize) -> Rectangle {
        match self.mode {
            Mode::List => Rectangle { x: self.bounds.x, y: self.top() + pos as f32 * self.list.row - self.offset, width: self.bounds.width, height: self.list.row - 1.0 },
            Mode::Grid => {
                let cols = self.cols.max(1);
                let (row, col) = (pos / cols, pos % cols);
                let x = self.bounds.x + GRID_PAD + col as f32 * (self.cell_w + GAP);
                let y = self.top() + row as f32 * self.pitch() - self.offset;
                Rectangle { x, y, width: self.cell_w, height: self.cell_h }
            }
        }
    }
    /// The tile of a grid cell.
    pub fn tile_rect(&self, pos: usize) -> Rectangle {
        let c = self.item_rect(pos);
        Rectangle { x: (c.x + (c.width - self.tile) / 2.0).round(), y: c.y + 10.0, width: self.tile, height: self.tile }
    }
    /// Where the inline rename field goes.
    pub fn label_rect(&self, pos: usize) -> Rectangle {
        let r = self.item_rect(pos);
        match self.mode {
            Mode::List => {
                let c = columns_for(self.bounds, self.list.chooser);
                let tile = self.list.tile;
                Rectangle { x: c.name + 8.0 + tile + 10.0 - 6.0, y: r.y + (self.list.row - 1.0 - 28.0) / 2.0, width: (c.size - c.name - tile - 24.0).max(80.0), height: 28.0 }
            }
            Mode::Grid => Rectangle { x: r.x - 6.0, y: r.y + 10.0 + self.tile + 6.0, width: r.width + 12.0, height: 26.0 },
        }
    }
}

/// List columns (window x of each column's left edge). The mockup asks for Name 50 %, Size 14 %, Modified 22 %,
/// Kind 14 %, but its browser table widens Kind to fit "Android package": these are the widths it ends up with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Columns {
    pub name: f32,
    pub size: f32,
    pub modified: f32,
    pub kind: f32,
    pub end: f32,
}

/// The chooser's columns: Name 58 %, Size 16 %, Modified 26 % (no Kind: `kind` is the right edge).
pub fn columns_for(b: Rectangle, chooser: bool) -> Columns {
    if !chooser {
        return columns(b);
    }
    let size = b.x + (b.width * 0.58).round();
    let modified = size + (b.width * 0.16).round();
    Columns { name: b.x, size, modified, kind: b.x + b.width, end: b.x + b.width }
}

pub fn columns(b: Rectangle) -> Columns {
    let w = b.width;
    let name = b.x;
    let size = name + (w * 0.46).round();
    let modified = size + (w * 0.15).round();
    let kind = modified + (w * 0.20).round();
    Columns { name, size, modified, kind, end: b.x + w }
}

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
    pub look: ThumbLook,
    pub born: Instant,
}

pub enum ThumbLook {
    /// A picture filling the tile (cropped square, the tile's radius).
    Fill(iced::advanced::image::Handle),
    /// An app icon in place of the tile: an app's icon has its own shape, so no glass tile behind it.
    /// an app's icon; `true`: a full-bleed square raster, rounded like the tiles
    Icon(minice_glass::titlebar::TileIcon, bool),
}

pub struct FileView<'a, Message> {
    listing: &'a Listing,
    tokens: &'a Tokens,
    thumbs: &'a HashMap<u32, Thumb>,
    specials: &'a HashMap<u32, Special>,
    mode: Mode,
    tile: f32,
    focused: bool,
    reveal: (u64, Option<usize>),
    renaming: Option<u32>,
    drag_over: Option<Point>,
    dragging: bool,
    cut: Option<&'a HashSet<u32>>,
    chooser: Option<ChooserLook<'a>>,
    geom: Rc<Cell<Geom>>,
    on_event: Box<dyn Fn(ViewEvent) -> Message + 'a>,
}

#[allow(clippy::too_many_arguments)]
pub fn file_view<'a, Message>(listing: &'a Listing, tokens: &'a Tokens, thumbs: &'a HashMap<u32, Thumb>, specials: &'a HashMap<u32, Special>, mode: Mode, tile: f32, geom: Rc<Cell<Geom>>, on_event: impl Fn(ViewEvent) -> Message + 'a) -> FileView<'a, Message> {
    FileView { listing, tokens, thumbs, specials, mode, tile, focused: true, reveal: (0, None), renaming: None, drag_over: None, dragging: false, cut: None, chooser: None, geom, on_event: Box::new(on_event) }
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
    /// The file chooser's list and its inert items / check boxes (§6).
    pub fn chooser(mut self, look: ChooserLook<'a>) -> Self {
        self.chooser = Some(look);
        self
    }
    fn list_metrics(&self) -> ListMetrics {
        if self.chooser.is_some() {
            ListMetrics::CHOOSER
        } else {
            ListMetrics::FILES
        }
    }
    fn disabled(&self, idx: u32) -> bool {
        self.chooser.as_ref().is_some_and(|c| c.disabled.contains(&idx))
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

/// Fitted two-line labels by (entry, width): the lines and their widths.
type LabelCache = HashMap<(u32, u32), Vec<(String, f32)>>;

struct State {
    phys: Physics,
    touch: Option<TouchPress>,
    epoch: Instant,
    gen: u64,
    mode: Mode,
    fade_from: Option<(Mode, Instant)>,
    cols: usize,
    cell_w: f32,
    cell_h: f32,
    tile: f32,
    list: ListMetrics,
    content_h: f32,
    /// the items' entrance: when this folder was first drawn, and the first position shown then
    born: Option<Instant>,
    born_first: usize,
    hover: Option<u32>,
    springs: Vec<(u32, Spring, Spring)>,
    last_tick: Option<Instant>,
    mods: Modifiers,
    press: Option<Press>,
    /// when the current press began (tiles press to 97 %)
    pressed_t: Option<Instant>,
    band: Option<(Point, Point)>,
    last_click: Option<(usize, Instant)>,
    revealed: u64,
    visible: (usize, usize, u64),
    fitter: RefCell<Fitter>,
    labels: RefCell<LabelCache>,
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
            Mode::List => b.y + self.list.header,
            Mode::Grid => b.y + GRID_PAD,
        }
    }
    /// The scroll offset as drawn: whole pixels, so text and thumbnails stay crisp while scrolling and the renderer's
    /// caches (tile shadows by sub-pixel phase) keep hitting from frame to frame.
    fn offset(&self) -> f32 {
        drawn_offset(&self.phys)
    }
    fn geom(&self, b: Rectangle, count: usize) -> Geom {
        Geom { bounds: b, offset: self.offset(), mode: self.mode, cols: self.cols, cell_w: self.cell_w, cell_h: self.cell_h, tile: self.tile, count, list: self.list }
    }
    /// Entrance progress of the item at `pos` (0 hidden .. 1 in place).
    fn enter(&self, pos: usize, now: Instant) -> f32 {
        let Some(born) = self.born else { return 0.0 };
        let delay = motion::stagger(pos.saturating_sub(self.born_first), ENTER_STEP, ENTER_CAP);
        motion::progress(born + delay, ENTER, now)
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
        st.tile = self.tile;
        st.list = self.list_metrics();
        match st.mode {
            Mode::List => {
                st.cols = 1;
                st.cell_w = size.width;
                st.cell_h = st.list.row;
                st.content_h = st.list.header + count as f32 * st.list.row + 8.0;
            }
            Mode::Grid => {
                let (cols, cw) = grid_columns(size.width, self.tile);
                st.cols = cols;
                st.cell_w = cw;
                st.cell_h = cell_for(self.tile).1;
                let rows = count.div_ceil(st.cols);
                st.content_h = GRID_PAD + rows as f32 * (st.cell_h + GAP) - if rows > 0 { GAP } else { 0.0 } + GRID_PAD;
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
            Mode::List => (((r.y - g.top()) / g.list.row).floor().max(0.0) as usize, ((r.y + r.height - g.top()) / g.list.row).ceil().max(0.0) as usize),
            Mode::Grid => {
                let r0 = ((r.y - g.top()) / g.pitch()).floor().max(0.0) as usize;
                let r1 = ((r.y + r.height - g.top()) / g.pitch()).ceil().max(0.0) as usize;
                (r0 * st.cols, (r1 + 1) * st.cols)
            }
        };
        (first..last.min(n)).filter(|&p| intersects(g.item_rect(p), r)).collect()
    }
}

/// An app icon over the whole tile square (icon themes leave their own margin inside the square). A full-bleed
/// square picture (`square`) gets the tile's corners, `radius`; icons with their own shape are drawn as they are.
fn draw_app_icon(r: &mut R, icon: &minice_glass::titlebar::TileIcon, square: bool, rect: Rectangle, radius: f32, opacity: f32, clip: Rectangle) {
    use iced::advanced::image::Renderer as _;
    use iced::advanced::svg::Renderer as _;
    let at = Rectangle { x: rect.x.round(), y: rect.y.round(), width: rect.width.round(), height: rect.height.round() };
    match icon {
        minice_glass::titlebar::TileIcon::Svg(h) => r.draw_svg(iced::advanced::svg::Svg::new(h.clone()).opacity(opacity), at, clip),
        minice_glass::titlebar::TileIcon::Image(h) => {
            let mut img = iced::advanced::image::Image::new(h.clone()).opacity(opacity);
            if square {
                img.border_radius = radius.into();
            }
            r.draw_image(img, at, clip)
        }
    }
}

/// A video's mark on its picture: a dark round plate with a play triangle in the lower right corner.
fn play_badge(r: &mut R, tile: Rectangle, alpha: f32) {
    let d = (tile.width * 0.34).round().clamp(16.0, 30.0);
    let inset = (tile.width * 0.07).round().max(4.0);
    let plate = Rectangle { x: tile.x + tile.width - d - inset, y: tile.y + tile.height - d - inset, width: d, height: d };
    r.fill_quad(
        Quad { bounds: plate, border: Border { radius: (d / 2.0).into(), width: 1.0, color: Color { a: 0.28 * alpha, ..Color::WHITE } }, ..Default::default() },
        Color { r: 0.03, g: 0.035, b: 0.05, a: 0.55 * alpha },
    );
    let g = Rectangle { x: plate.x + d * 0.06, ..plate };
    glyph::draw(r, glyph::PLAY, 2.4, g, (d * 0.62).round(), Color { a: 0.95 * alpha, ..Color::WHITE });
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
            cell_w: cell_for(TILE).0,
            cell_h: cell_for(TILE).1,
            tile: self.tile,
            list: self.list_metrics(),
            content_h: 0.0,
            born: None,
            born_first: 0,
            hover: None,
            springs: Vec::new(),
            last_tick: None,
            mods: Modifiers::default(),
            press: None,
            pressed_t: None,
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
            st.born = None;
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
                        let off = drawn_offset(&st.phys);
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
                if p.y < b.y + st.list.header && st.mode == Mode::List {
                    // column header: sort
                    let c = columns_for(b, st.list.chooser);
                    let key = if p.x < c.size {
                        SortKey::Name
                    } else if p.x < c.modified {
                        SortKey::Size
                    } else if p.x < c.kind {
                        SortKey::Modified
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
                st.pressed_t = Some(now);
                st.band = None;
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if st.pressed_t.take().is_some() {
                    shell.request_redraw();
                }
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
                // the items' entrance: starts with the first frame that has items
                if st.born.is_none() && count > 0 {
                    st.born = Some(now);
                    st.born_first = visible_range(st, b, count).0;
                }
                if let Some(born) = st.born {
                    if !motion::reduced() && now.saturating_duration_since(born) < ENTER + ENTER_CAP {
                        animating = true;
                    }
                }
                if st.press.as_ref().is_some_and(|p| p.pos.is_some() && !p.dragged) {
                    animating |= st.pressed_t.map(|t| now.saturating_duration_since(t) < motion::HOVER).unwrap_or(false);
                }
                if st.content_h > b.height {
                    scroll_trace(now.duration_since(st.epoch).as_secs_f64() * 1000.0, st.offset());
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
        let t = self.tokens;
        renderer.with_layer(b, |r| {
            if let Some((m, a)) = prev {
                self.draw_mode(r, st, b, m, a, now);
            }
            self.draw_mode(r, st, b, st.mode, cur, now);
            if let Some((a, c)) = st.band {
                let off = st.offset();
                let rect = Rectangle { x: a.x.min(c.x), y: a.y.min(c.y) - off, width: (a.x - c.x).abs(), height: (a.y - c.y).abs() };
                if let Some(rect) = rect.intersection(&b) {
                    r.fill_quad(Quad { bounds: rect, border: Border { color: with_alpha(t.accent, 0.7), width: 1.0, radius: 4.0.into() }, ..Default::default() }, with_alpha(t.accent, 0.14));
                }
            }
        });
    }

    fn mouse_interaction(&self, _t: &Tree, _l: Layout<'_>, _c: Cursor, _v: &Rectangle, _r: &R) -> mouse::Interaction {
        mouse::Interaction::None
    }
}

/// See `State::offset`.
fn drawn_offset(phys: &Physics) -> f32 {
    phys.offset().round()
}

fn visible_range(st: &State, b: Rectangle, count: usize) -> (usize, usize) {
    let off = st.offset().max(0.0);
    let h = b.height;
    match st.mode {
        Mode::List => {
            let first = (off / st.list.row).floor() as usize;
            let last = (((off + h) / st.list.row).ceil() as usize + 1).min(count);
            (first.min(count), last)
        }
        Mode::Grid => {
            let pitch = st.cell_h + GAP;
            let r0 = ((off - GRID_PAD) / pitch).floor().max(0.0) as usize;
            let r1 = ((off + h) / pitch).ceil() as usize + 1;
            ((r0 * st.cols).min(count), (r1 * st.cols).min(count))
        }
    }
}

fn visible_positions(st: &State, b: Rectangle, count: usize) -> Vec<usize> {
    let (a, z) = visible_range(st, b, count);
    (a..z).collect()
}

/// Scale a rectangle around its centre.
fn scaled(r: Rectangle, k: f32) -> Rectangle {
    if (k - 1.0).abs() < 1e-4 {
        return r;
    }
    let (w, h) = (r.width * k, r.height * k);
    Rectangle { x: r.x + (r.width - w) / 2.0, y: r.y + (r.height - h) / 2.0, width: w, height: h }
}

impl<'a, Message> FileView<'a, Message> {
    fn special(&self, idx: u32) -> Special {
        self.specials.get(&idx).copied().unwrap_or(Special::None)
    }

    /// (tile colour, glyph, glyph colour) of an entry.
    fn look(&self, idx: u32) -> (Color, &'static str, Color) {
        let e = self.listing.entry(idx);
        let (hue, glyph) = tiles::tile(e.kind, &e.name, e.is_dir(), self.special(idx));
        let (main, ink) = minice_glass::tokens::hue(hue);
        (titlebar::tile_base(self.tokens, main), glyph, ink)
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
        if self.disabled(idx) {
            a *= 0.36;
        }
        a
    }

    /// A tile: the glass tile with its glyph, or the thumbnail filling it, or an app's icon instead of the tile (the
    /// tile fades out as the icon fades in). Edges are collected for one batch.
    #[allow(clippy::too_many_arguments)]
    fn draw_tile(&self, r: &mut R, idx: u32, rect: Rectangle, radius: f32, glyph_size: f32, alpha: f32, shadow: bool, now: Instant, clip: Rectangle, edges: &mut Vec<(Rectangle, f32, f32)>, glyphs: &mut Vec<(&'static str, Rectangle, f32, Color)>) {
        let thumb = self.thumbs.get(&idx);
        let fade = thumb.map(|t| (now.saturating_duration_since(t.born).as_secs_f32() / THUMB_FADE.as_secs_f32()).clamp(0.0, 1.0)).unwrap_or(0.0);
        let icon = matches!(thumb.map(|t| &t.look), Some(ThumbLook::Icon(..)));
        let (base, g, ink) = self.look(idx);
        // the tile under an app icon goes away with the fade; under a picture it stays (the picture covers it)
        let tile_a = if icon { alpha * (1.0 - fade) } else { alpha };
        if tile_a > 0.002 {
            titlebar::tile_quads(r, rect, radius, base, shadow, tile_a);
            edges.push((rect, radius, tile_a));
        }
        if fade < 1.0 {
            glyphs.push((g, rect, glyph_size, with_alpha(ink, ink.a * alpha * (1.0 - fade))));
        }
        match thumb.map(|t| &t.look) {
            Some(ThumbLook::Fill(handle)) => {
                r.draw_image(
                    iced::advanced::image::Image { handle: handle.clone(), filter_method: iced::advanced::image::FilterMethod::Linear, rotation: Radians(0.0), border_radius: radius.into(), opacity: alpha * fade, snap: true },
                    rect,
                    clip,
                );
                if self.listing.entry(idx).kind == crate::kind::Kind::Video && rect.width >= 40.0 {
                    // its own layer: a quad in this layer would be drawn under the images
                    r.with_layer(clip, |r| play_badge(r, rect, alpha * fade));
                }
            }
            Some(ThumbLook::Icon(icon, square)) => draw_app_icon(r, icon, *square, rect, radius, alpha * fade, clip),
            None => {}
        }
    }

    fn label_lines(&self, st: &State, idx: u32, width: f32) -> Vec<(String, f32)> {
        let key = (idx, width as u32);
        if let Some(l) = st.labels.borrow().get(&key) {
            return l.clone();
        }
        let name = self.listing.entry(idx).shown_name();
        let lines = st.fitter.borrow_mut().two_lines::<P>(name, width, TEXT_SIZE, SANS);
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
            Mode::Grid => self.draw_grid(r, st, b, alpha, now),
        }
    }

    fn draw_grid(&self, r: &mut R, st: &State, b: Rectangle, alpha: f32, now: Instant) {
        let t = self.tokens;
        let count = self.listing.order.len();
        let (cols, cell_w) = grid_columns(b.width, self.tile);
        let g = Geom { cols, cell_w, cell_h: cell_for(self.tile).1, tile: self.tile, mode: Mode::Grid, ..st.geom(b, count) };
        let off = st.offset();
        let pitch = g.pitch();
        let r0 = ((off - GRID_PAD) / pitch).floor().max(0.0) as usize;
        let r1 = ((off + b.height) / pitch).ceil() as usize + 1;
        let (first, last) = ((r0 * cols).min(count), (r1 * cols).min(count));
        let target = self.drop_target(st, b);
        let k = self.tile / TILE;
        let radius = (18.0 * k).round();
        let pressed = st.press.as_ref().filter(|p| !p.dragged && !p.band).and_then(|p| p.pos);
        let press_k = st.pressed_t.map(|t0| 1.0 - 0.03 * motion::progress(t0, motion::HOVER, now)).unwrap_or(1.0);
        let mut edges = Vec::new();
        let mut glyphs = Vec::new();
        let mut labels: Vec<(String, Point, Color, f32)> = Vec::new();
        for pos in first..last {
            let idx = self.listing.order[pos];
            let enter = st.enter(pos, now);
            if enter <= 0.001 {
                continue;
            }
            let a = alpha * enter;
            let lift = Vector::new(0.0, 8.0 * (1.0 - enter));
            let grow = 0.97 + 0.03 * enter;
            let cell = scaled(g.item_rect(pos), grow) + lift;
            let ia = self.item_alpha(idx) * a;
            let sel = self.selected(idx);
            let (ha, sa) = st.anim(idx, sel);
            let is_target = target == Some(idx);
            // the cell: white 5 % on hover, 10 % selected; the drop target in the accent
            let back = if is_target { t.accent_at(0.22) } else { t.white((0.05 * ha).max(0.10 * sa)) };
            if back.a > 0.002 {
                r.fill_quad(Quad { bounds: cell, border: Border { radius: 14.0.into(), ..Default::default() }, ..Default::default() }, with_alpha(back, back.a * a));
            }
            let press = if pressed == Some(pos) { press_k } else { 1.0 };
            let tile = scaled(scaled(g.tile_rect(pos), grow) + lift, press);
            if sa > 0.01 {
                let ring = Rectangle { x: tile.x - 2.0, y: tile.y - 2.0, width: tile.width + 4.0, height: tile.height + 4.0 };
                r.fill_quad(Quad { bounds: ring, border: Border { radius: (radius + 2.0).into(), width: 2.0, color: with_alpha(t.accent, sa * a) }, ..Default::default() }, Color::TRANSPARENT);
            }
            self.draw_tile(r, idx, tile, radius * press, (30.0 * k).round(), ia, true, now, b, &mut edges, &mut glyphs);
            if self.listing.entry(idx).flags & F_LINK != 0 {
                link_badge(r, t, Point::new(tile.x - 3.0, tile.y + tile.height - 13.0), ia);
            }
            if self.renaming == Some(idx) {
                continue;
            }
            let lw = cell.width - 12.0;
            let lines = self.label_lines(st, idx, lw - 12.0);
            let y0 = tile.y + tile.height + 8.0 * grow;
            let cx = cell.x + cell.width / 2.0;
            if sa > 0.01 {
                let w = lines.iter().map(|(_, w)| *w).fold(0.0f32, f32::max);
                let plate = Rectangle { x: (cx - w / 2.0 - 6.0).round(), y: y0, width: (w + 12.0).round(), height: lines.len() as f32 * LABEL_LINE + 2.0 };
                r.fill_quad(Quad { bounds: plate, border: Border { radius: 6.0.into(), ..Default::default() }, ..Default::default() }, with_alpha(t.accent_soft, t.accent_soft.a * sa * a));
            }
            let mut y = y0 + 1.0;
            for (line, _) in lines.iter() {
                labels.push((line.clone(), Point::new(cx, y + LABEL_LINE / 2.0), with_alpha(t.ink, t.ink.a * ia), lw));
                y += LABEL_LINE;
            }
        }
        minice_glass::shape::draw_glass_edges(r, &edges, t.white(0.3), t.white(0.14));
        for (d, rect, size, c) in glyphs {
            glyph::draw(r, d, 1.5, rect, size, c);
        }
        for (s, p, c, w) in labels {
            r.fill_text(text_spec(s, w, alignment::Horizontal::Center, TEXT_SIZE, SANS), p, c, b);
        }
    }

    fn draw_list(&self, r: &mut R, st: &State, b: Rectangle, alpha: f32, now: Instant) {
        let t = self.tokens;
        let count = self.listing.order.len();
        let off = st.offset();
        let lm = st.list;
        let (row_h, header_h) = (lm.row, lm.header);
        let top = b.y + header_h;
        let rows = Rectangle { x: b.x, y: top, width: b.width, height: (b.height - header_h).max(0.0) };
        let first = (off / row_h).floor().max(0.0) as usize;
        let last = (((off + rows.height) / row_h).ceil() as usize + 1).min(count);
        let c = columns_for(b, lm.chooser);
        let checks = self.chooser.as_ref().is_some_and(|c| c.checks);
        let target = self.drop_target(st, b);
        let muted = with_alpha(t.muted, t.muted.a * alpha);
        // the Recent place: rows show where each file lives, and the date is when it was used
        let recent = crate::recent::is_dir(&self.listing.dir);
        let home = recent.then(crate::ops::trash::home_dir);
        r.with_layer(rows, |r| {
            let mut edges = Vec::new();
            let mut glyphs = Vec::new();
            let mut texts: Vec<(text::Text<String, Font>, Point, Color)> = Vec::new();
            for pos in first..last {
                let idx = self.listing.order[pos];
                let enter = st.enter(pos, now);
                if enter <= 0.001 {
                    continue;
                }
                let a = alpha * enter;
                let e = self.listing.entry(idx);
                let sel = self.selected(idx);
                let (ha, sa) = st.anim(idx, sel);
                let y = top + pos as f32 * row_h - off + 8.0 * (1.0 - enter);
                let row = Rectangle { x: b.x, y, width: b.width, height: row_h - 1.0 };
                let ha = if self.disabled(idx) { 0.0 } else { ha };
                let back = if target == Some(idx) { t.accent_at(0.22) } else { t.white((0.04 * ha).max(0.10 * sa)) };
                if back.a > 0.002 {
                    r.fill_quad(Quad { bounds: row, ..Default::default() }, with_alpha(back, back.a * a));
                }
                r.fill_quad(Quad { bounds: Rectangle { x: b.x, y: y + row_h - 1.0, width: b.width, height: 1.0 }, ..Default::default() }, t.white(0.05 * a));
                let ia = self.item_alpha(idx) * a;
                let cy = y + (row_h - 1.0) / 2.0;
                let mut tx0 = c.name + if lm.chooser { 14.0 } else { 18.0 };
                if checks && !e.is_dir() {
                    check_box(r, t, Rectangle { x: tx0, y: (cy - 9.0).round(), width: 18.0, height: 18.0 }, sa, ia);
                }
                if checks {
                    tx0 += 28.0;
                }
                let tile = Rectangle { x: tx0, y: (cy - lm.tile / 2.0).round(), width: lm.tile, height: lm.tile };
                self.draw_tile(r, idx, tile, lm.tile_r, 14.0, ia, false, now, rows, &mut edges, &mut glyphs);
                if self.renaming != Some(idx) {
                    let tx = tile.x + lm.tile + 10.0;
                    let avail = c.size - 12.0 - tx;
                    // the chooser's mockup cuts names at the end, Files' in the middle
                    let name = if lm.chooser { st.fitter.borrow_mut().end::<P>(e.shown_name(), avail, 14.0, SANS) } else { st.fitter.borrow_mut().middle::<P>(e.shown_name(), avail, 14.0, SANS) };
                    // an entry from elsewhere (Recent) says where it lives, under its name (§6)
                    let (name_y, place) = match (e.dir(), home.as_deref()) {
                        (Some(d), Some(home)) => (cy - 8.0, Some(st.fitter.borrow_mut().middle::<P>(&crate::info::tilde(d, home), avail, 12.0, SANS))),
                        _ => (cy, None),
                    };
                    texts.push((text_spec(name, avail + 8.0, alignment::Horizontal::Left, 14.0, SANS), Point::new(tx, name_y), with_alpha(t.ink, t.ink.a * ia)));
                    if let Some(place) = place {
                        texts.push((text_spec(place, avail + 8.0, alignment::Horizontal::Left, 12.0, SANS), Point::new(tx, cy + 9.0), with_alpha(t.muted, t.muted.a * ia)));
                    }
                }
                let sc = with_alpha(t.muted, t.muted.a * ia);
                let size = match (e.is_dir(), self.chooser.as_ref()) {
                    (true, Some(ch)) => ch.counts.get(&idx).map(|n| trn("{n} item|{n} items", *n as u64)).unwrap_or_default(),
                    (true, None) => "\u{2014}".to_string(),
                    (false, _) => crate::places::human_size(e.size),
                };
                // right-aligned: a count wider than a narrow column ("214 items") grows to the left
                let size_w = c.modified - c.size - 24.0 + if lm.chooser { 40.0 } else { 0.0 };
                texts.push((text_spec(size, size_w, alignment::Horizontal::Right, 13.0, SANS), Point::new(c.modified - 12.0, cy), sc));
                let date = date_text(e.mtime);
                if lm.chooser {
                    // Modified right-aligned, no Kind
                    texts.push((text_spec(date, c.end - c.modified - 26.0, alignment::Horizontal::Right, 13.0, SANS), Point::new(c.end - 14.0, cy), sc));
                    continue;
                }
                texts.push((text_spec(date, c.kind - c.modified - 24.0, alignment::Horizontal::Left, 13.0, SANS), Point::new(c.modified + 12.0, cy), sc));
                let kind = e.kind.label_for(&e.name, e.is_dir());
                let kw = c.end - c.kind - 30.0;
                let kind = st.fitter.borrow_mut().end::<P>(&kind, kw, 13.0, SANS);
                texts.push((text_spec(kind, kw + 4.0, alignment::Horizontal::Left, 13.0, SANS), Point::new(c.kind + 12.0, cy), sc));
            }
            minice_glass::shape::draw_glass_edges(r, &edges, t.white(0.3), t.white(0.14));
            for (d, rect, size, col) in glyphs {
                glyph::draw(r, d, 1.6, rect, size, col);
            }
            for (tx, p, col) in texts {
                r.fill_text(tx, p, col, rows);
            }
        });
        // the sticky header (drawn last: rows scroll under it), with the pane's rounded top corners
        let hb = Rectangle { x: b.x, y: b.y, width: b.width, height: header_h };
        r.with_layer(hb, |r| {
            let shade = if t.dark { Color { a: 0.28 * alpha, ..Color::BLACK } } else { t.white(0.05 * alpha) };
            let radius = iced::border::Radius { top_left: 16.0, top_right: 16.0, bottom_right: 0.0, bottom_left: 0.0 };
            r.fill_quad(Quad { bounds: hb, border: Border { radius, ..Default::default() }, ..Default::default() }, with_alpha(t.bg, 0.55 * alpha));
            r.fill_quad(Quad { bounds: hb, border: Border { radius, ..Default::default() }, ..Default::default() }, shade);
            r.fill_quad(Quad { bounds: Rectangle { x: b.x, y: b.y + header_h - 1.0, width: b.width, height: 1.0 }, ..Default::default() }, t.white(if lm.chooser { 0.07 } else { 0.08 } * alpha));
            let s = self.listing.sort;
            let cy = b.y + header_h / 2.0;
            let heads: &[(SortKey, &str, f32, f32, bool)] = if lm.chooser {
                &[
                    (SortKey::Name, tr("Name"), c.name + 14.0, c.size - c.name - 26.0, false),
                    (SortKey::Size, tr("Size"), c.size + 12.0, c.modified - c.size - 24.0, true),
                    (SortKey::Modified, if recent { tr("Used") } else { tr("Modified") }, c.modified + 12.0, c.end - c.modified - 26.0, true),
                ]
            } else {
                &[
                    (SortKey::Name, tr("Name"), c.name + 18.0, c.size - c.name - 30.0, false),
                    (SortKey::Size, tr("Size"), c.size + 12.0, c.modified - c.size - 24.0, true),
                    (SortKey::Modified, tr("Modified"), c.modified + 12.0, c.kind - c.modified - 24.0, false),
                    (SortKey::Kind, tr("Kind"), c.kind + 12.0, c.end - c.kind - 30.0, false),
                ]
            };
            for &(key, title, x, w, right) in heads {
                let active = s.key == key;
                let col = if active { with_alpha(t.ink, t.ink.a * alpha) } else { muted };
                let tx = if right { x + w } else { x };
                let mut spec = text_spec(title.to_string(), w, if right { alignment::Horizontal::Right } else { alignment::Horizontal::Left }, 12.0, MEDIUM);
                spec.font = MEDIUM;
                r.fill_text(spec, Point::new(tx, cy), col, hb);
                if active {
                    let tw = st.fitter.borrow_mut().width::<P>(title, 12.0, MEDIUM);
                    let ax = if right { x + w - tw - 18.0 } else { x + tw + 6.0 };
                    // the chooser's mockup points up for ascending (Files' points down)
                    let d = if s.ascending != lm.chooser { glyph::SORT_DOWN } else { glyph::SORT_UP };
                    glyph::draw(r, d, 1.8, Rectangle { x: ax, y: cy - 6.0, width: 12.0, height: 12.0 }, 12.0, col);
                }
            }
        });
    }
}

/// The chooser's check box (18, radius 6): a 1.5 px ring, or the accent with a tick as it fills (`on` 0..1).
fn check_box(r: &mut R, t: &Tokens, b: Rectangle, on: f32, a: f32) {
    r.fill_quad(Quad { bounds: b, border: Border { radius: 6.0.into(), width: 1.5 * (1.0 - on), color: t.white(0.32 * a) }, ..Default::default() }, with_alpha(t.accent, on * a));
    if on > 0.01 {
        glyph::draw(r, glyph::CHECK, 2.4, b, 12.0, with_alpha(t.on_accent, on * a));
    }
}

fn link_badge(r: &mut R, t: &Tokens, at: Point, a: f32) {
    let b = Rectangle { x: at.x, y: at.y, width: 16.0, height: 16.0 };
    r.fill_quad(Quad { bounds: b, border: Border { radius: 8.0.into(), width: 1.0, color: t.white(0.2 * a) }, ..Default::default() }, with_alpha(t.menu, a));
    glyph::draw(r, glyph::LINK, 2.0, b, 11.0, with_alpha(t.ink, t.ink.a * a));
}

fn text_spec(content: String, width: f32, align: alignment::Horizontal, size: f32, font: Font) -> text::Text<String, Font> {
    text::Text {
        content,
        bounds: Size::new(width.max(1.0), ROW_H),
        size: Pixels(size),
        line_height: text::LineHeight::Absolute(Pixels(LABEL_LINE)),
        font,
        align_x: align.into(),
        align_y: alignment::Vertical::Center,
        shaping: text::Shaping::Advanced,
        wrapping: text::Wrapping::None,
    }
}

fn local_tm(secs: i64) -> libc::tm {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let t = secs as libc::time_t;
    // SAFETY: localtime_r writes into tm.
    unsafe { libc::localtime_r(&t, &mut tm) };
    tm
}

/// The mockup's dates: "Today, 12:40", "Yesterday, 09:12", "Dec 3" this year, "Mar 12, 2024" before.
pub fn date_text(secs: i64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    date_text_at(secs, now)
}

pub fn date_text_at(secs: i64, now: i64) -> String {
    let (tm, tn) = (local_tm(secs), local_tm(now));
    let days = |tm: &libc::tm| tm.tm_year as i64 * 400 + tm.tm_yday as i64;
    let dd = days(&tn) - days(&tm);
    let hm = format!("{:02}:{:02}", tm.tm_hour, tm.tm_min);
    let (lang, mon, day) = (crate::lang::lang(), tm.tm_mon.rem_euclid(12) as usize, tm.tm_mday as u32);
    match dd {
        0 => trf("Today, {time}", &[("time", &hm)]),
        1 => trf("Yesterday, {time}", &[("time", &hm)]),
        _ if tm.tm_year == tn.tm_year => i18n::day_month(lang, day, mon),
        _ => i18n::date(lang, day, mon, tm.tm_year + 1900),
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
    fn dates_in_russian() {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        minice_glass::i18n::scoped(minice_glass::i18n::Lang::Ru, || {
            assert!(date_text_at(now, now).starts_with("Сегодня, "));
            assert!(date_text_at(now - 86_400, now).starts_with("Вчера, "));
            let old = date_text_at(now - 400 * 86_400, now);
            assert!(old.chars().any(|c| ('а'..='я').contains(&c)) && !old.contains(','), "{old}");
        });
    }

    #[test]
    fn a_moving_scroll_is_drawn_at_whole_pixels() {
        let mut phys = Physics::new();
        phys.set_bounds(10_000.0, 800.0);
        phys.wheel(3.0 * LINE_PX);
        let fractional = (1..40).map(|i| {
            phys.tick(i as f64 / 240.0);
            (phys.offset(), drawn_offset(&phys))
        });
        let seen: Vec<_> = fractional.filter(|(raw, _)| raw.fract() != 0.0).collect();
        assert!(!seen.is_empty(), "the spring never stood between pixels");
        assert!(seen.iter().all(|(raw, drawn)| drawn.fract() == 0.0 && (raw - drawn).abs() <= 0.5));
    }

    #[test]
    fn geom_hit_and_rects_roundtrip() {
        let g = Geom { bounds: Rectangle { x: 200.0, y: 52.0, width: 700.0, height: 500.0 }, offset: 30.0, mode: Mode::List, cols: 1, cell_w: 700.0, cell_h: ROW_H, tile: TILE, count: 100, list: ListMetrics::FILES };
        for pos in [0usize, 1, 5, 17] {
            let r = g.item_rect(pos);
            let c = Point::new(r.x + r.width / 2.0, r.y + r.height / 2.0);
            if g.bounds.contains(c) && c.y >= g.top() {
                assert_eq!(g.hit(c), Some(pos));
            }
        }
        let (cols, cw) = grid_columns(700.0, TILE);
        let gi = Geom { mode: Mode::Grid, cols, cell_w: cw, cell_h: cell_for(TILE).1, offset: 0.0, ..g };
        for pos in [0usize, 4, 5, 13] {
            let r = gi.item_rect(pos);
            assert_eq!(gi.hit(Point::new(r.x + r.width / 2.0, r.y + r.height / 2.0)), Some(pos));
        }
        assert_eq!(gi.hit(Point::new(205.0, 60.0)), None, "the grid padding is background");
        // the gap between two cells is background too
        let r0 = gi.item_rect(0);
        assert_eq!(gi.hit(Point::new(r0.x + r0.width + GAP / 2.0, r0.y + 20.0)), None);
    }

    #[test]
    fn grid_follows_the_mockup() {
        // the mockup's pane: 1180 - 218 - 8 - 270 = 684 wide -> five 112+ columns, cells 126 high
        let (cols, cw) = grid_columns(684.0, TILE);
        assert_eq!(cols, 5);
        assert!(cw >= 112.0 && (cw * 5.0 + GAP * 4.0 + 2.0 * GRID_PAD - 684.0).abs() < 0.01);
        assert_eq!(cell_for(TILE), (112.0, 126.0));
        assert_eq!(tile_for_zoom(0.5), TILE);
        assert_eq!((tile_for_zoom(0.0), tile_for_zoom(1.0)), (48.0, 96.0));
        let c = columns(Rectangle { x: 0.0, y: 0.0, width: 1000.0, height: 10.0 });
        assert_eq!((c.size, c.modified, c.kind), (460.0, 610.0, 810.0));
    }

    #[test]
    fn dates() {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        assert!(date_text_at(now, now).starts_with("Today, "));
        assert!(date_text_at(now - 86_400, now).starts_with("Yesterday, "));
        let old = date_text_at(0, now);
        assert!(old.contains("1970") || old.contains("1969"), "{old}");
        // a date earlier this year has no year (pick one 40 days back unless that crosses New Year)
        let d = date_text_at(now - 40 * 86_400, now);
        let same_year = local_tm(now - 40 * 86_400).tm_year == local_tm(now).tm_year;
        assert_eq!(d.contains(','), !same_year, "{d}");
    }
}
