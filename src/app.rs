//! Application state and update. Every filesystem call goes to a worker (lister, watcher, job threads,
//! thumbnail pool, small one-shot threads); results come back as messages through one channel.
use crate::lister::{self, Current, ListEvent};
use crate::model::{Listing, Sort, SortKey};
use crate::ops::jobs::{self, Job, JobEvent, JobKind};
use crate::ops::{self, trash::Trash, Answer, Choice, Conflict, Undo};
use crate::places::{self, Place};
use crate::sidebar::{self, SideMode};
use crate::thumbs;
use crate::ui::file_view::{Geom, Mode, Thumb, ViewEvent};
use crate::ui::icons::{Icons, Special};
use iced::futures::channel::mpsc;
use iced::keyboard::{key::Named, Key, Modifiers};
use iced::widget::operation;
use minice_ui::spring::Spring;
use iced::{event, keyboard, mouse, window, Event, Point, Size, Subscription, Task};
use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const SEARCH_ID: &str = "search";
pub const RENAME_ID: &str = "rename";

#[derive(Debug, Clone)]
pub enum Message {
    WindowId(Option<window::Id>),
    List(Arc<ListEvent>),
    Sorted { gen: u64, sort: Sort, base: Arc<Vec<u32>> },
    Job(Arc<JobEvent>),
    Thumb(Arc<thumbs::Done>),
    Places(Arc<(Vec<Place>, Vec<Place>)>),
    View(ViewEvent),
    Navigate(PathBuf),
    Back,
    Forward,
    SetMode(Mode),
    SortBy(SortKey),
    FoldersFirst(bool),
    ToggleSortMenu,
    Search(String),
    OpenSearch,
    Key(Key, Modifiers, Option<String>),
    Focus(bool),
    Light(minice_ui::csd::Light),
    DragWindow,
    ToggleMaximize,
    Resize(window::Direction),
    Answer(Choice),
    ApplyAll(bool),
    ConfirmDelete(bool),
    CancelJob(u64),
    ToggleJobs,
    RenameInput(String),
    RenameCommit,
    Renamed(Result<(PathBuf, PathBuf), String>),
    Created(Result<PathBuf, String>),
    Menu(MenuAction),
    CloseMenus,
    Tick,
    DragMove(Point),
    DragEnd,
    DragMods(Modifiers),
    Pasted(Option<String>),
    PastedUris(Option<(Vec<String>, bool)>),
    DropDecided(Vec<PathBuf>, PathBuf, minice_ui::dnd::DropAction),
    Toast(String),
    Script,
    Shot(String, window::Screenshot),
    Dnd(Arc<minice_ui::dnd::DndEvent>),
    StartJob(Arc<JobKind>),
    WindowRaw(Option<minice_ui::dnd::Dnd>, Option<Arc<minice_ui::window_fx::WindowFx>>),
    WindowSized(Size),
    ToggleSidebar,
    CloseSidebar,
    SideTick(Instant),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    Open,
    Rename,
    Duplicate,
    Copy,
    Cut,
    Paste,
    Trash,
    DeletePermanently,
    NewFolder,
    ToggleHidden,
    CopyPath,
    ViewIcons,
    ViewList,
}

#[derive(Debug, Clone, Copy)]
pub struct ContextMenu {
    pub at: Point,
    pub on_item: bool,
}

pub struct PendingConflict {
    pub job: u64,
    pub conflict: Conflict,
    pub reply: std::sync::mpsc::Sender<Answer>,
}

pub struct Drag {
    pub paths: Vec<PathBuf>,
    pub idxs: HashSet<u32>,
    pub pos: Point,
    pub copy: bool,
    /// The first item's icon for the preview: (is_dir, kind).
    pub lead: Option<(bool, crate::kind::Kind)>,
    /// Turned into a system (Wayland) drag after leaving the window.
    pub external: bool,
}

pub struct App {
    pub window: Option<window::Id>,
    pub icons: Icons,
    pub listing: Listing,
    current: Current,
    next_gen: u64,
    history: Vec<PathBuf>,
    hist_pos: usize,
    pub mode: Mode,
    pub sort: Sort,
    pub show_hidden: bool,
    pub search: String,
    pub search_open: bool,
    pub favorites: Vec<Place>,
    pub locations: Vec<Place>,
    pub trash: Trash,
    pub specials: HashMap<u32, Special>,
    pub thumbs: HashMap<u32, Thumb>,
    thumb_none: HashSet<u32>,
    pool: thumbs::Pool,
    pub geom: Rc<Cell<Geom>>,
    pub reveal: (u64, Option<usize>),
    pub jobs: Vec<Job>,
    next_job: u64,
    pub jobs_open: bool,
    pub conflicts: VecDeque<PendingConflict>,
    pub apply_all: bool,
    pub confirm_delete: Option<Vec<PathBuf>>,
    pub undo: Option<Undo>,
    clipboard: Option<(Vec<PathBuf>, bool)>,
    pub cut_idx: Option<HashSet<u32>>,
    pub renaming: Option<(u32, String)>,
    pub context: Option<ContextMenu>,
    pub sort_menu: bool,
    pub drag: Option<Drag>,
    typeahead: (String, Instant),
    pub toast: Option<(String, Instant)>,
    tx: mpsc::UnboundedSender<Message>,
    pub focused: bool,
    band_base: HashSet<u32>,
    pending_select: Vec<(String, bool)>,
    pub free_space: Option<u64>,
    pub glass: bool,
    pub in_minice: bool,
    script: VecDeque<String>,
    shots_dir: PathBuf,
    mods: Modifiers,
    dnd: Option<minice_ui::dnd::Dnd>,
    /// blur behind the sidebar and the window shadow outside MiniceOS
    fx: Option<Arc<minice_ui::window_fx::WindowFx>>,
    win_size: Size,
    /// the user's sidebar choice while the window is wide (docked)
    side_pref: bool,
    /// the overlay is opened (narrow window)
    side_open: bool,
    /// 0 = hidden .. 1 = fully shown; springs toward the shown state
    side: Spring,
    side_tick: Option<Instant>,
    pub drop_hover: Option<Point>,
    favorites_by_path: HashMap<PathBuf, Special>,
}

pub struct Args {
    pub dir: PathBuf,
    pub script: Option<PathBuf>,
    pub shots: PathBuf,
    pub glass: bool,
    pub in_minice: bool,
}

fn sink<T: Send + 'static>(tx: &mpsc::UnboundedSender<Message>, f: fn(T) -> Message) -> impl Fn(T) + Send + Sync + 'static {
    let tx = tx.clone();
    move |e| {
        let _ = tx.unbounded_send(f(e));
    }
}

/// Run a blocking closure on a short-lived thread and turn its result into a message.
/// The system clipboard as a paste sees it (a trait so tests can watch it).
trait SystemClipboard {
    fn clear(&self);
}

impl SystemClipboard for minice_ui::dnd::Dnd {
    fn clear(&self) {
        self.clear_selection();
    }
}

/// A paste of files: a copy, or for a cut a move that also empties our clipboard and the system one (KIO does the
/// same), so a second paste can't try to move items that are gone or new ones with the same names.
fn paste_job(srcs: Vec<PathBuf>, cut: bool, dst: PathBuf, clipboard: &mut Option<(Vec<PathBuf>, bool)>, cut_idx: &mut Option<HashSet<u32>>, sys: Option<&dyn SystemClipboard>) -> JobKind {
    if !cut {
        return JobKind::Copy { srcs, dst };
    }
    *clipboard = None;
    *cut_idx = None;
    if let Some(c) = sys {
        c.clear();
    }
    JobKind::Move { srcs, dst }
}

/// The sidebar as rectangles for a blur region: full rows in the middle, rows inset by the rounded window corner
/// (radius `r`) at the top and bottom, so no blurred square shows outside the corner.
fn sidebar_blur_rects(h: f32, w: f32, r: f32) -> Vec<(i32, i32, i32, i32)> {
    let (h, w, ri) = (h.round() as i32, w.round() as i32, r.round() as i32);
    if h <= 2 * ri {
        return vec![(0, 0, w, h.max(0))];
    }
    let inset = |row: i32| {
        let dy = r - (row as f32 + 0.5);
        (r - (r * r - dy * dy).max(0.0).sqrt()).floor() as i32
    };
    let mut v = Vec::with_capacity(2 * ri as usize + 1);
    for y in 0..ri {
        let x = inset(y);
        v.push((x, y, w - x, 1));
        v.push((x, h - 1 - y, w - x, 1));
    }
    v.push((0, ri, w, h - 2 * ri));
    v
}

fn spawn_io<T: Send + 'static>(tx: &mpsc::UnboundedSender<Message>, f: impl FnOnce() -> T + Send + 'static, to: impl FnOnce(T) -> Message + Send + 'static) {
    let tx = tx.clone();
    let _ = std::thread::Builder::new().name("io".into()).spawn(move || {
        let _ = tx.unbounded_send(to(f()));
    });
}

impl App {
    pub fn boot(args: Args) -> (Self, Task<Message>) {
        let (tx, rx) = mpsc::unbounded::<Message>();
        let pool = thumbs::Pool::new(thumbs::Cache::from_env(), 2, sink(&tx, |d| Message::Thumb(Arc::new(d))));
        let script = args.script.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).map(|s| s.lines().map(str::to_string).filter(|l| !l.trim().is_empty() && !l.starts_with('#')).collect()).unwrap_or_default();
        let mut app = App {
            window: None,
            icons: Icons::load(),
            listing: Listing::new(args.dir.clone(), 0, Sort::default(), false),
            current: Current::default(),
            next_gen: 0,
            history: Vec::new(),
            hist_pos: 0,
            mode: Mode::Icons,
            sort: Sort::default(),
            show_hidden: false,
            search: String::new(),
            search_open: false,
            favorites: Vec::new(),
            locations: Vec::new(),
            trash: Trash::from_env(),
            specials: HashMap::new(),
            thumbs: HashMap::new(),
            thumb_none: HashSet::new(),
            pool,
            geom: Rc::new(Cell::new(Geom::default())),
            reveal: (0, None),
            jobs: Vec::new(),
            next_job: 0,
            jobs_open: false,
            conflicts: VecDeque::new(),
            apply_all: false,
            confirm_delete: None,
            undo: None,
            clipboard: None,
            cut_idx: None,
            renaming: None,
            context: None,
            sort_menu: false,
            drag: None,
            typeahead: (String::new(), Instant::now()),
            toast: None,
            tx: tx.clone(),
            focused: true,
            band_base: HashSet::new(),
            pending_select: Vec::new(),
            free_space: None,
            glass: args.glass,
            in_minice: args.in_minice,
            script,
            shots_dir: args.shots,
            mods: Modifiers::default(),
            dnd: None,
            fx: None,
            win_size: Size::ZERO,
            side_pref: true,
            side_open: false,
            side: Spring::new(1.0, 380.0),
            side_tick: None,
            drop_hover: None,
            favorites_by_path: HashMap::new(),
        };
        app.spawn_places();
        app.open_dir(args.dir, true);
        if let Some(ms) = crate::ui::file_view::trace_ms() {
            eprintln!("minice-files trace: boot done {ms:.1} ms after start");
        }
        let mut tasks = vec![Task::run(rx, |m| m), window::oldest().map(Message::WindowId)];
        if !app.script.is_empty() {
            tasks.push(delay(900, Message::Script));
        }
        (app, Task::batch(tasks))
    }

    fn spawn_places(&self) {
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new().name("places".into()).spawn(move || {
            let home = ops::trash::home_dir();
            let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
            loop {
                let favs = places::favorites(&home, &config);
                let locs = places::locations();
                if tx.unbounded_send(Message::Places(Arc::new((favs, locs)))).is_err() {
                    return;
                }
                // mountinfo signals mount changes with POLLPRI
                let Ok(f) = std::fs::File::open("/proc/self/mountinfo") else { return };
                use std::os::fd::AsRawFd;
                let mut pfd = libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLPRI | libc::POLLERR, revents: 0 };
                // SAFETY: one valid pollfd; a 60 s timeout refreshes free space now and then
                unsafe { libc::poll(&mut pfd, 1, 60_000) };
            }
        });
    }

    // ---- navigation -----------------------------------------------------------------------------------

    fn open_dir(&mut self, path: PathBuf, record: bool) {
        self.next_gen += 1;
        let gen = self.next_gen;
        self.current.0.store(gen, std::sync::atomic::Ordering::Relaxed);
        let came_from = self.listing.dir.clone();
        self.listing = Listing::new(path.clone(), gen, self.sort, self.show_hidden);
        if !self.search.is_empty() {
            self.search.clear();
        }
        self.search_open = false;
        self.thumbs.clear();
        self.thumb_none.clear();
        self.specials.clear();
        self.renaming = None;
        self.context = None;
        self.cut_idx = None;
        self.free_space = None;
        self.pending_select.clear();
        if came_from.parent() == Some(path.as_path()) {
            if let Some(n) = came_from.file_name() {
                self.pending_select.push((n.to_string_lossy().into_owned(), false));
            }
        }
        if record {
            self.history.truncate(self.hist_pos + if self.history.is_empty() { 0 } else { 1 });
            self.history.push(path.clone());
            self.hist_pos = self.history.len() - 1;
        }
        self.pool.set_wanted(Vec::new());
        lister::spawn_list(path.clone(), gen, self.current.clone(), sink(&self.tx, |e| Message::List(Arc::new(e))));
        lister::spawn_watch(path, gen, self.current.clone(), sink(&self.tx, |e| Message::List(Arc::new(e))));
    }

    fn reload(&mut self) {
        let sel: Vec<String> = self.listing.selected.iter().map(|&i| self.listing.entry(i).name.to_string()).collect();
        let dir = self.listing.dir.clone();
        self.open_dir(dir, false);
        self.pending_select = sel.into_iter().map(|n| (n, false)).collect();
    }

    pub fn can_back(&self) -> bool {
        self.hist_pos > 0
    }
    pub fn can_forward(&self) -> bool {
        self.hist_pos + 1 < self.history.len()
    }

    pub fn title(&self) -> String {
        let d = &self.listing.dir;
        if d == &ops::trash::home_dir() {
            return "Home".into();
        }
        if d == &self.trash.home.join("files") {
            return "Trash".into();
        }
        d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "System".into())
    }

    // ---- selection ------------------------------------------------------------------------------------

    fn select_only(&mut self, idx: u32) {
        self.listing.selected.clear();
        self.listing.selected.insert(idx);
        self.listing.cursor = Some(idx);
        self.listing.anchor = Some(idx);
    }

    fn reveal_idx(&mut self, idx: u32) {
        self.reveal = (self.reveal.0 + 1, self.listing.position(idx));
    }

    fn try_pending_select(&mut self) -> Task<Message> {
        if self.pending_select.is_empty() {
            return Task::none();
        }
        let mut found = Vec::new();
        let mut rename = None;
        self.pending_select.retain(|(name, r)| match self.listing.index_of_name(name) {
            Some(i) => {
                found.push(i);
                if *r {
                    rename = Some(i);
                }
                false
            }
            None => true,
        });
        if found.is_empty() {
            return Task::none();
        }
        self.listing.selected = found.iter().copied().collect();
        self.listing.cursor = found.first().copied();
        self.listing.anchor = found.first().copied();
        if let Some(&i) = found.first() {
            self.reveal_idx(i);
        }
        match rename {
            Some(i) => self.start_rename(i),
            None => Task::none(),
        }
    }

    fn start_rename(&mut self, idx: u32) -> Task<Message> {
        let name = self.listing.entry(idx).name.to_string();
        let is_dir = self.listing.entry(idx).is_dir();
        let stem = ops::naming::split_ext(&name, is_dir).0.chars().count();
        self.renaming = Some((idx, name));
        self.reveal_idx(idx);
        Task::batch([operation::focus(RENAME_ID), operation::select_range(RENAME_ID, 0, stem)])
    }

    fn selected_or_cursor(&self) -> Vec<PathBuf> {
        self.listing.selected_paths()
    }

    // ---- jobs -----------------------------------------------------------------------------------------

    /// Blur behind the sidebar (its rounded outer corners stepped per row), on every size change.
    fn update_blur(&self) {
        if let Some(f) = &self.fx {
            if self.glass && self.win_size.height > 0.0 {
                // follows the sidebar's visible width: nothing when hidden, the sliding edge while it animates
                let w = self.side_w();
                if w < 1.0 {
                    f.set_blur(&[]);
                } else {
                    f.set_blur(&sidebar_blur_rects(self.win_size.height, w, crate::ui::WINDOW_R));
                }
            }
        }
    }

    // ---- sidebar visibility -----------------------------------------------------------------------------

    pub fn side_mode(&self) -> SideMode {
        sidebar::side_mode(self.win_size.width)
    }

    /// How shown the sidebar is, 0..=1.
    pub fn side_v(&self) -> f32 {
        self.side.value.clamp(0.0, 1.0)
    }

    /// Visible width of the sidebar right now (its slide included).
    pub fn side_w(&self) -> f32 {
        crate::ui::SIDEBAR_W * self.side_v()
    }

    /// Width of the column the sidebar takes from the content: its visible width when docked, nothing as an overlay.
    pub fn dock_w(&self) -> f32 {
        if self.side_mode() == SideMode::Docked {
            self.side_w()
        } else {
            0.0
        }
    }

    /// Whether the sidebar is, or is sliding to be, a docked column (the toolbar then leaves the window buttons to it).
    pub fn side_docked_shown(&self) -> bool {
        let m = self.side_mode();
        m == SideMode::Docked && sidebar::side_shown(m, self.side_pref, self.side_open)
    }

    /// Point the spring at the shown state; `snap` jumps there (mode switches while resizing).
    fn retarget_side(&mut self, snap: bool) {
        let t = if sidebar::side_shown(self.side_mode(), self.side_pref, self.side_open) { 1.0 } else { 0.0 };
        if snap {
            self.side.snap(t);
        } else {
            self.side.set_target(t);
        }
        self.update_blur();
    }

    fn close_overlay_sidebar(&mut self) {
        if self.side_open {
            self.side_open = false;
            self.retarget_side(false);
        }
    }

    fn start_job(&mut self, kind: JobKind) {
        self.next_job += 1;
        let job = jobs::spawn(self.next_job, kind, self.trash.clone(), sink(&self.tx, |e| Message::Job(Arc::new(e))));
        self.jobs.push(job);
    }

    fn open_idx(&mut self, idx: u32) {
        let e = self.listing.entry(idx);
        let p = self.listing.path_of(idx);
        if e.is_dir() {
            self.open_dir(p, true);
        } else {
            let opener = crate::opener::opener_for(&p, crate::opener::find_on_path);
            if let Some(t) = crate::opener::busy_text(&opener, &p) {
                self.toast(t);
            }
            spawn_io(&self.tx, move || crate::opener::open(&opener, &p), Message::Toast);
        }
    }

    fn toast(&mut self, s: impl Into<String>) {
        let s = s.into();
        self.toast = if s.is_empty() { None } else { Some((s, Instant::now())) };
    }

    fn request_thumbs(&mut self, first: usize, last: usize) {
        let n = self.listing.order.len();
        let span = last.saturating_sub(first).max(1);
        let hi = (last + span).min(n);
        let lo = first.saturating_sub(span / 2);
        let mut reqs = Vec::new();
        let gen = self.listing.gen;
        for pos in (first..last.min(n)).chain(last.min(n)..hi).chain(lo..first.min(n)) {
            let idx = self.listing.order[pos];
            if self.thumbs.contains_key(&idx) || self.thumb_none.contains(&idx) {
                continue;
            }
            let e = self.listing.entry(idx);
            use crate::kind::Kind;
            let generate = e.kind == Kind::Image && matches!(crate::kind::ext_of(&e.name).map(|x| x.to_ascii_lowercase()).as_deref(), Some("png" | "jpg" | "jpeg" | "gif" | "webp"));
            if !(generate || matches!(e.kind, Kind::Image | Kind::Video | Kind::Pdf | Kind::Document)) {
                continue;
            }
            reqs.push(thumbs::Req { gen, key: idx, path: self.listing.path_of(idx), mtime: e.mtime, size: e.size, generate });
        }
        self.pool.set_wanted(reqs);
        // keep memory bounded: drop thumbnails far from the view
        if self.thumbs.len() > 600 {
            let keep: HashSet<u32> = (lo..hi).map(|p| self.listing.order[p]).collect();
            self.thumbs.retain(|k, _| keep.contains(k));
        }
    }

    fn resort(&mut self) {
        self.listing.sort = self.sort;
        self.listing.show_hidden = self.show_hidden;
        if self.listing.entries.len() < 20_000 {
            self.listing.refilter();
        } else {
            // big folders sort on a worker; the old order stays on screen until then
            let entries = self.listing.entries.clone();
            let (gen, sort, hidden) = (self.listing.gen, self.sort, self.show_hidden);
            spawn_io(&self.tx, move || crate::model::sorted_order(&entries, sort, hidden, ""), move |base| Message::Sorted { gen, sort, base: Arc::new(base) });
        }
    }

    fn sidebar_items(&self) -> Vec<&Place> {
        self.favorites.iter().chain(self.locations.iter()).collect()
    }

    /// Sidebar rows (window y of each row's top) for hit tests; mirrors `view::sidebar`.
    pub fn sidebar_rows(&self) -> Vec<(f32, &Place)> {
        let mut y = crate::ui::TOOLBAR_H + crate::view::SECTION_H;
        let mut out = Vec::new();
        for p in &self.favorites {
            out.push((y, p));
            y += crate::view::ROW_H;
        }
        y += crate::view::SECTION_GAP + crate::view::SECTION_H;
        for p in &self.locations {
            out.push((y, p));
            y += crate::view::ROW_H;
        }
        out
    }

    fn sidebar_hit(&self, p: Point) -> Option<PathBuf> {
        if p.x > self.side_w() {
            return None;
        }
        self.sidebar_rows().into_iter().find(|(y, _)| p.y >= *y && p.y < *y + crate::view::ROW_H).map(|(_, pl)| pl.path.clone())
    }

    /// Where a drop at `p` lands: a folder in the view, a sidebar place, or the shown folder.
    pub fn drop_dir(&self, p: Point, dragged: &HashSet<u32>) -> Option<PathBuf> {
        if let Some(d) = self.sidebar_hit(p) {
            return Some(d);
        }
        let g = self.geom.get();
        if g.bounds.contains(p) {
            if let Some(pos) = g.hit(p) {
                let idx = self.listing.order[pos];
                if self.listing.entry(idx).is_dir() && !dragged.contains(&idx) {
                    return Some(self.listing.path_of(idx));
                }
            }
            return Some(self.listing.dir.clone());
        }
        None
    }

    // ---- update ---------------------------------------------------------------------------------------

    pub fn update(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::WindowId(id) => {
                self.window = id;
                if let Some(id) = id {
                    // our own Wayland objects on iced's connection: drag-out, drop-in, blur, shadow
                    let raw = window::run(id, |w| (minice_ui::dnd::Dnd::attach(w), minice_ui::window_fx::WindowFx::attach(w).map(Arc::new))).map(|(d, f)| Message::WindowRaw(d, f));
                    return raw.chain(window::size(id).map(Message::WindowSized));
                }
            }
            Message::WindowRaw(d, fx) => {
                if let Some(d) = d {
                    let tx = self.tx.clone();
                    d.set_sink(move |e| {
                        let _ = tx.unbounded_send(Message::Dnd(Arc::new(e)));
                    });
                    self.dnd = Some(d);
                }
                if !self.in_minice {
                    // outside MiniceOS: glass only where the compositor blurs it (sharp wallpaper behind a translucent
                    // sidebar looks broken), else the opaque tinted sidebar; and KWin draws our shadow
                    if !fx.as_ref().map(|f| f.can_blur()).unwrap_or(false) {
                        self.glass = false;
                    }
                    if let Some(f) = &fx {
                        f.set_shadow(crate::ui::WINDOW_R);
                    }
                    self.fx = fx;
                    self.update_blur();
                }
            }
            Message::WindowSized(size) => {
                if size != self.win_size {
                    let before = self.side_mode();
                    self.win_size = size;
                    if self.side_mode() != before {
                        // crossing the threshold while resizing: switch mode without a slide
                        self.side_open = false;
                        self.retarget_side(true);
                    }
                    self.update_blur();
                }
            }
            Message::ToggleSidebar => {
                match self.side_mode() {
                    SideMode::Docked => self.side_pref = !self.side_pref,
                    SideMode::Overlay => self.side_open = !self.side_open,
                }
                self.retarget_side(false);
            }
            Message::CloseSidebar => self.close_overlay_sidebar(),
            Message::SideTick(now) => {
                let dt = self.side_tick.map(|t| now.saturating_duration_since(t)).unwrap_or(Duration::from_millis(16));
                self.side_tick = Some(now);
                self.side.step(dt);
                if self.side.settled() {
                    self.side_tick = None;
                }
                self.update_blur();
            }
            Message::List(ev) => {
                let ev = Arc::try_unwrap(ev).unwrap_or_else(|a| (*a).clone());
                return self.on_list(ev);
            }
            Message::Sorted { gen, sort, base } => {
                if gen == self.listing.gen && sort == self.sort {
                    self.listing.base = Arc::try_unwrap(base).unwrap_or_else(|a| (*a).clone());
                    self.listing.derive();
                }
            }
            Message::Job(ev) => {
                let ev = Arc::try_unwrap(ev).unwrap_or_else(|a| (*a).clone());
                match ev {
                    JobEvent::Conflict { job, conflict, reply } => self.conflicts.push_back(PendingConflict { job, conflict, reply }),
                    JobEvent::Finished { job, report } => {
                        self.jobs.retain(|j| j.id != job);
                        self.conflicts.retain(|c| c.job != job);
                        if let Some(s) = report.summary() {
                            self.toast(s);
                        }
                        if report.undo.is_some() {
                            self.undo = report.undo.clone();
                        }
                        // select what landed in the shown folder
                        let here: Vec<(String, bool)> = report.done.iter().filter(|p| p.parent() == Some(self.listing.dir.as_path())).filter_map(|p| p.file_name()).map(|n| (n.to_string_lossy().into_owned(), false)).collect();
                        if !here.is_empty() {
                            self.pending_select = here;
                            return self.try_pending_select();
                        }
                    }
                }
            }
            Message::Thumb(d) => {
                let d = Arc::try_unwrap(d).unwrap_or_else(|a| thumbs::Done { gen: a.gen, key: a.key, img: a.img.clone() });
                if d.gen == self.listing.gen {
                    match d.img {
                        Some(img) => {
                            let handle = iced::advanced::image::Handle::from_rgba(img.w, img.h, img.px);
                            self.thumbs.insert(d.key, Thumb { handle, w: img.w, h: img.h, born: Instant::now() });
                        }
                        None => {
                            self.thumb_none.insert(d.key);
                        }
                    }
                }
            }
            Message::Places(p) => {
                let (f, l) = Arc::try_unwrap(p).unwrap_or_else(|a| (*a).clone());
                self.favorites_by_path = f
                    .iter()
                    .filter_map(|p| {
                        let s = match p.icon {
                            places::PlaceIcon::Desktop => Special::Desktop,
                            places::PlaceIcon::Documents => Special::Documents,
                            places::PlaceIcon::Downloads => Special::Downloads,
                            places::PlaceIcon::Pictures => Special::Pictures,
                            places::PlaceIcon::Music => Special::Music,
                            places::PlaceIcon::Videos => Special::Videos,
                            places::PlaceIcon::Home => Special::Home,
                            _ => return None,
                        };
                        Some((p.path.clone(), s))
                    })
                    .collect();
                self.favorites = f;
                self.locations = l;
                self.locations.push(places::trash_place(&self.trash.home));
                self.recompute_specials(0);
            }
            Message::View(ev) => return self.on_view(ev),
            Message::Navigate(p) => {
                self.close_menus();
                self.close_overlay_sidebar();
                if p != self.listing.dir {
                    self.open_dir(p, true);
                }
            }
            Message::Back => {
                if self.can_back() {
                    self.hist_pos -= 1;
                    let p = self.history[self.hist_pos].clone();
                    self.open_dir(p, false);
                }
            }
            Message::Forward => {
                if self.can_forward() {
                    self.hist_pos += 1;
                    let p = self.history[self.hist_pos].clone();
                    self.open_dir(p, false);
                }
            }
            Message::SetMode(m) => {
                self.mode = m;
                self.close_menus();
                if let Some(c) = self.listing.cursor {
                    self.reveal_idx(c);
                }
            }
            Message::SortBy(k) => {
                if self.sort.key == k {
                    self.sort.ascending = !self.sort.ascending;
                } else {
                    self.sort.key = k;
                    self.sort.ascending = true;
                }
                self.sort_menu = false;
                self.resort();
            }
            Message::FoldersFirst(b) => {
                self.sort.folders_first = b;
                self.resort();
            }
            Message::ToggleSortMenu => {
                self.sort_menu = !self.sort_menu;
                self.jobs_open = false;
                self.context = None;
            }
            Message::OpenSearch => {
                self.search_open = true;
                return operation::focus(SEARCH_ID);
            }
            Message::Search(s) => {
                self.search = s;
                self.listing.set_filter(&self.search);
            }
            Message::Key(key, mods, text) => return self.on_key(key, mods, text),
            Message::Focus(f) => self.focused = f,
            Message::Light(l) => {
                if let Some(id) = self.window {
                    return match l {
                        minice_ui::csd::Light::Close => window::close(id),
                        minice_ui::csd::Light::Minimize => window::minimize(id, true),
                        minice_ui::csd::Light::Zoom => window::toggle_maximize(id),
                    };
                }
            }
            Message::DragWindow => {
                self.close_menus();
                if let Some(id) = self.window {
                    return window::drag(id);
                }
            }
            Message::ToggleMaximize => {
                if let Some(id) = self.window {
                    return window::toggle_maximize(id);
                }
            }
            Message::Resize(d) => {
                if let Some(id) = self.window {
                    return window::drag_resize(id, d);
                }
            }
            Message::Answer(choice) => {
                if let Some(c) = self.conflicts.pop_front() {
                    let _ = c.reply.send(Answer { choice, apply_to_all: self.apply_all });
                    if self.apply_all && choice != Choice::Cancel {
                        // the job stops asking; drop its other queued questions (there are none while it waits)
                    }
                }
                self.apply_all = false;
            }
            Message::ApplyAll(b) => self.apply_all = b,
            Message::ConfirmDelete(yes) => {
                if let Some(paths) = self.confirm_delete.take() {
                    if yes {
                        self.start_job(JobKind::Delete(paths));
                    }
                }
            }
            Message::CancelJob(id) => {
                if let Some(j) = self.jobs.iter().find(|j| j.id == id) {
                    j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                self.conflicts.retain(|c| c.job != id);
            }
            Message::ToggleJobs => {
                self.jobs_open = !self.jobs_open;
                self.sort_menu = false;
            }
            Message::RenameInput(s) => {
                if let Some((_, n)) = &mut self.renaming {
                    *n = s;
                }
            }
            Message::RenameCommit => {
                if let Some((idx, name)) = self.renaming.take() {
                    let old = self.listing.path_of(idx);
                    if *self.listing.entry(idx).name != name {
                        if let Err(e) = ops::naming::validate(&name) {
                            self.toast(e);
                            return Task::none();
                        }
                        self.pending_select = vec![(name.clone(), false)];
                        spawn_io(&self.tx, move || ops::fsops::rename(&old, &name).map(|n| (old, n)).map_err(|e| ops::io_msg(&e)), Message::Renamed);
                    }
                }
            }
            Message::Renamed(r) => match r {
                Ok((before, now)) => {
                    self.undo = Some(Undo::Rename { now, before });
                    return self.try_pending_select();
                }
                Err(e) => {
                    self.pending_select.clear();
                    self.toast(format!("Couldn't rename: {e}"));
                }
            },
            Message::Created(r) => match r {
                Ok(p) => {
                    self.undo = Some(Undo::Created(vec![p.clone()]));
                    if let Some(n) = p.file_name() {
                        self.pending_select = vec![(n.to_string_lossy().into_owned(), true)];
                    }
                    return self.try_pending_select();
                }
                Err(e) => self.toast(format!("Couldn't create the folder: {e}")),
            },
            Message::Menu(a) => {
                self.context = None;
                return self.menu_action(a);
            }
            Message::CloseMenus => self.close_menus(),
            Message::Tick => {
                if let Some((_, t)) = &self.toast {
                    if t.elapsed() > Duration::from_secs(6) {
                        self.toast = None;
                    }
                }
            }
            Message::DragMove(p) => return self.drag_move(p),
            Message::DragEnd => self.drag_end(),
            Message::DragMods(m) => {
                self.mods = m;
                if let Some(d) = &mut self.drag {
                    d.copy = m.control();
                }
            }
            Message::Pasted(text) => {
                let paths = text.map(|t| parse_uri_list(&t)).unwrap_or_default();
                if !paths.is_empty() {
                    let dst = self.listing.dir.clone();
                    self.start_job(JobKind::Copy { srcs: paths, dst });
                }
            }
            Message::PastedUris(r) => match r {
                Some((uris, cut)) => {
                    let srcs: Vec<PathBuf> = uris.iter().filter_map(|u| uri_to_path(u)).collect();
                    let dst = self.listing.dir.clone();
                    if !srcs.is_empty() {
                        let job = paste_job(srcs, cut, dst, &mut self.clipboard, &mut self.cut_idx, self.dnd.as_ref().map(|d| d as &dyn SystemClipboard));
                        self.start_job(job);
                    }
                }
                None => return iced::clipboard::read().map(Message::Pasted),
            },
            Message::DropDecided(paths, dst, a) => {
                let how = if a == minice_ui::dnd::DropAction::Move { DropHow::Move } else { DropHow::Copy };
                if let Some(kind) = drop_job(&self.trash.home, paths, dst, how) {
                    self.start_job(kind);
                }
            }
            Message::Toast(s) => self.toast(s),
            Message::Script => return self.script_step(),
            Message::Shot(name, shot) => {
                let path = self.shots_dir.join(format!("{name}.png"));
                std::thread::spawn(move || {
                    let _ = image::save_buffer(&path, &shot.rgba, shot.size.width, shot.size.height, image::ExtendedColorType::Rgba8);
                    eprintln!("minice-files: screenshot {}", path.display());
                });
            }
            Message::Dnd(ev) => return self.on_dnd(&ev),
            Message::StartJob(k) => {
                let k = Arc::try_unwrap(k).unwrap_or_else(|a| (*a).clone());
                if trace_on() {
                    eprintln!("minice-files trace: job started {}", k.title());
                }
                self.start_job(k);
            }
        }
        Task::none()
    }

    fn recompute_specials(&mut self, from: usize) {
        if self.favorites_by_path.is_empty() {
            return;
        }
        let dir = self.listing.dir.clone();
        if !self.favorites_by_path.keys().any(|p| p.parent() == Some(dir.as_path())) {
            return;
        }
        for i in from..self.listing.entries.len() {
            let e = &self.listing.entries[i];
            if e.is_dir() {
                if let Some(s) = self.favorites_by_path.get(&dir.join(e.os_name())) {
                    self.specials.insert(i as u32, *s);
                }
            }
        }
    }

    fn on_list(&mut self, ev: ListEvent) -> Task<Message> {
        match ev {
            ListEvent::Batch { gen, entries, done } => {
                if gen != self.listing.gen {
                    return Task::none();
                }
                let from = self.listing.entries.len();
                self.listing.append(entries);
                self.recompute_specials(from);
                if done {
                    self.listing.complete = true;
                    if trace_on() {
                        eprintln!("minice-files trace: folder gen {} listing complete {:.1} ms after navigation ({} entries)", gen, self.listing.started.elapsed().as_secs_f64() * 1000.0, self.listing.entries.len());
                    }
                }
                return self.try_pending_select();
            }
            ListEvent::Failed { gen, error } => {
                if gen == self.listing.gen {
                    self.listing.complete = true;
                    self.listing.error = Some(error.clone());
                    self.toast(format!("Can't open this folder: {error}"));
                }
            }
            ListEvent::Changes { gen, upserts, removed } => {
                if gen != self.listing.gen {
                    return Task::none();
                }
                for u in &upserts {
                    if let Some(i) = self.listing.index_of_name(&u.name) {
                        self.thumbs.remove(&i);
                        self.thumb_none.remove(&i);
                    }
                }
                let from = self.listing.entries.len();
                self.listing.apply_changes(upserts, &removed);
                self.recompute_specials(from);
                if let Some((i, _)) = &self.renaming {
                    if self.listing.entry(*i).gone() {
                        self.renaming = None;
                    }
                }
                return self.try_pending_select();
            }
            ListEvent::Relist { gen } => {
                if gen == self.listing.gen {
                    self.reload();
                }
            }
            ListEvent::Space { gen, free } => {
                if gen == self.listing.gen {
                    self.free_space = free;
                }
            }
        }
        Task::none()
    }

    fn on_view(&mut self, ev: ViewEvent) -> Task<Message> {
        let had_menu = self.context.is_some() || self.sort_menu || self.jobs_open;
        if !matches!(ev, ViewEvent::Visible { .. } | ViewEvent::Context { .. }) {
            self.close_menus();
        }
        match ev {
            ViewEvent::Select { pos, mods } => {
                if let Some((_, _)) = &self.renaming {
                    return self.update(Message::RenameCommit);
                }
                if had_menu && pos.is_none() {
                    return Task::none();
                }
                match pos {
                    None => {
                        if !(mods.control() || mods.shift()) {
                            self.listing.selected.clear();
                            self.listing.cursor = None;
                        }
                        self.band_base = self.listing.selected.clone();
                    }
                    Some(pos) => {
                        let idx = self.listing.order[pos];
                        if mods.shift() {
                            let a = self.listing.anchor.and_then(|a| self.listing.position(a)).unwrap_or(pos);
                            let (lo, hi) = (a.min(pos), a.max(pos));
                            if !mods.control() {
                                self.listing.selected.clear();
                            }
                            for p in lo..=hi {
                                self.listing.selected.insert(self.listing.order[p]);
                            }
                            self.listing.cursor = Some(idx);
                        } else if mods.control() {
                            if !self.listing.selected.remove(&idx) {
                                self.listing.selected.insert(idx);
                            }
                            self.listing.cursor = Some(idx);
                            self.listing.anchor = Some(idx);
                        } else {
                            self.select_only(idx);
                        }
                    }
                }
            }
            ViewEvent::Open(pos) => {
                let idx = self.listing.order[pos];
                self.open_idx(idx);
            }
            ViewEvent::Context { pos, at } => {
                self.sort_menu = false;
                self.jobs_open = false;
                self.context = Some(ContextMenu { at, on_item: pos.is_some() });
            }
            ViewEvent::Band(positions) => {
                let mut s = self.band_base.clone();
                s.extend(positions.into_iter().map(|p| self.listing.order[p]));
                self.listing.selected = s;
            }
            ViewEvent::DragStart { at } => {
                let idxs: HashSet<u32> = self.listing.selected.clone();
                let paths = self.listing.selected_paths();
                if paths.is_empty() {
                    return Task::none();
                }
                let lead = self.listing.cursor.filter(|c| idxs.contains(c)).or_else(|| idxs.iter().next().copied()).map(|i| {
                    let e = self.listing.entry(i);
                    (e.is_dir(), e.kind)
                });
                if trace_on() {
                    eprintln!("minice-files trace: drag start {} items at {:?}", paths.len(), at);
                }
                self.drag = Some(Drag { paths, idxs, pos: at, copy: self.mods.control(), lead, external: false });
            }
            ViewEvent::Sort(k) => return self.update(Message::SortBy(k)),
            ViewEvent::Visible { first, last } => self.request_thumbs(first, last),
        }
        Task::none()
    }

    fn close_menus(&mut self) {
        self.context = None;
        self.sort_menu = false;
        self.jobs_open = false;
    }

    fn drag_move(&mut self, p: Point) -> Task<Message> {
        let win = self.window_bounds();
        let Some(d) = &mut self.drag else { return Task::none() };
        d.pos = p;
        // leaving the window during an internal drag hands it to the compositor (drag-out to other apps)
        if !d.external && !win.contains(p) {
            if let Some(dnd) = &self.dnd {
                let uris: Vec<String> = d.paths.iter().map(|p| thumbs::uri_for(p)).collect();
                let ok = dnd.start_drag(&uris, d.copy);
                if trace_on() {
                    eprintln!("minice-files trace: pointer left the window at {p:?}: system drag {}", if ok { "started" } else { "refused (no press serial)" });
                }
                if ok {
                    d.external = true;
                }
            }
        }
        Task::none()
    }

    fn window_bounds(&self) -> iced::Rectangle {
        let g = self.geom.get();
        iced::Rectangle { x: 0.0, y: 0.0, width: g.bounds.x + g.bounds.width, height: g.bounds.y + g.bounds.height + crate::ui::STATUS_H }
    }

    fn drag_end(&mut self) {
        let Some(d) = self.drag.take() else { return };
        if d.external {
            // the compositor owns it now; the result comes back as a Dnd event (or a drop on us)
            return;
        }
        let target = self.drop_dir(d.pos, &d.idxs);
        if trace_on() {
            eprintln!("minice-files trace: drop at {:?} on {:?}", d.pos, target);
        }
        let Some(dst) = target else { return };
        if let Some(kind) = drop_job(&self.trash.home, d.paths, dst, if d.copy { DropHow::Copy } else { DropHow::Auto }) {
            self.start_job(kind);
        }
    }

    fn on_dnd(&mut self, ev: &minice_ui::dnd::DndEvent) -> Task<Message> {
        use minice_ui::dnd::DndEvent;
        if trace_on() && !matches!(ev, DndEvent::Motion { .. }) {
            eprintln!("minice-files trace: dnd {ev:?}");
        }
        match ev {
            DndEvent::Enter { x, y } | DndEvent::Motion { x, y } => self.drop_hover = Some(Point::new(*x, *y)),
            DndEvent::Leave => self.drop_hover = None,
            DndEvent::Drop { x, y, uris, own, action, reply } => {
                self.drop_hover = None;
                let paths: Vec<PathBuf> = uris.iter().filter_map(|u| uri_to_path(u)).collect();
                if paths.is_empty() {
                    return Task::none();
                }
                let dragged: HashSet<u32> = if *own { self.listing.selected.clone() } else { HashSet::new() };
                let Some(dst) = self.drop_dir(Point::new(*x, *y), &dragged) else { return Task::none() };
                if let Some(reply) = reply.clone() {
                    // a negotiated Move: the Finder rule (move within one filesystem, copy across) on a worker, which
                    // finishes the offer with what is really done, so files never leave a USB stick by a drag
                    spawn_io(&self.tx, move || { let a = reply.decide(&paths, &dst); (paths, dst, a) }, |(p, d, a)| Message::DropDecided(p, d, a));
                    return Task::none();
                }
                // the offer was finished with this action: Move moves, anything else copies
                let how = match action {
                    minice_ui::dnd::DropAction::Move => DropHow::Move,
                    minice_ui::dnd::DropAction::Copy => DropHow::Copy,
                };
                if let Some(kind) = drop_job(&self.trash.home, paths, dst, how) {
                    self.start_job(kind);
                }
            }
            DndEvent::Selection { ours } => {
                // another app's clipboard now wins over files we copied or cut earlier
                if !ours {
                    self.clipboard = None;
                    self.cut_idx = None;
                }
            }
            DndEvent::SourceFinished { moved } => {
                // another app took our items; with a move it has copied them, the source stays (we never delete
                // on the receiver's word: the receiver moves or copies by itself)
                let _ = moved;
                self.drag = None;
            }
            DndEvent::SourceCancelled => self.drag = None,
        }
        Task::none()
    }

    fn menu_action(&mut self, a: MenuAction) -> Task<Message> {
        let sel = self.selected_or_cursor();
        match a {
            MenuAction::Open => {
                if let Some(&i) = self.listing.selected.iter().next() {
                    self.open_idx(i);
                }
            }
            MenuAction::Rename => {
                if let Some(i) = self.listing.cursor.filter(|c| self.listing.selected.contains(c)).or_else(|| self.listing.selected.iter().next().copied()) {
                    return self.start_rename(i);
                }
            }
            MenuAction::Duplicate => {
                if !sel.is_empty() {
                    self.start_job(JobKind::Duplicate(sel));
                }
            }
            MenuAction::Copy | MenuAction::Cut => {
                if !sel.is_empty() {
                    let cut = a == MenuAction::Cut;
                    self.cut_idx = cut.then(|| self.listing.selected.clone());
                    let text: String = sel.iter().map(|p| thumbs::uri_for(p) + "\r\n").collect();
                    self.clipboard = Some((sel, cut));
                    if let Some(d) = &self.dnd {
                        if let Some((paths, cut)) = &self.clipboard {
                            let uris: Vec<String> = paths.iter().map(|p| thumbs::uri_for(p)).collect();
                            if d.set_selection(&uris, *cut) {
                                return Task::none();
                            }
                        }
                    }
                    return iced::clipboard::write(text);
                }
            }
            MenuAction::Paste => {
                if let Some((paths, cut)) = self.clipboard.clone() {
                    let dst = self.listing.dir.clone();
                    let job = paste_job(paths, cut, dst, &mut self.clipboard, &mut self.cut_idx, self.dnd.as_ref().map(|d| d as &dyn SystemClipboard));
                    self.start_job(job);
                } else if let Some(d) = self.dnd.clone() {
                    // files another app copied or cut (text/uri-list, with KDE/GNOME cut markers)
                    spawn_io(&self.tx, move || d.read_selection_uris(), Message::PastedUris);
                } else {
                    return iced::clipboard::read().map(Message::Pasted);
                }
            }
            MenuAction::Trash => {
                if !sel.is_empty() {
                    if self.listing.dir.starts_with(&self.trash.home) {
                        self.confirm_delete = Some(sel);
                    } else {
                        self.start_job(JobKind::Trash(sel));
                    }
                }
            }
            MenuAction::DeletePermanently => {
                if !sel.is_empty() {
                    self.confirm_delete = Some(sel);
                }
            }
            MenuAction::NewFolder => {
                let dir = self.listing.dir.clone();
                spawn_io(&self.tx, move || ops::fsops::new_folder(&dir, None).map_err(|e| ops::io_msg(&e)), Message::Created);
            }
            MenuAction::ToggleHidden => {
                self.show_hidden = !self.show_hidden;
                self.resort();
            }
            MenuAction::CopyPath => {
                let text = sel.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n");
                return iced::clipboard::write(text);
            }
            MenuAction::ViewIcons => self.mode = Mode::Icons,
            MenuAction::ViewList => self.mode = Mode::List,
        }
        Task::none()
    }

    fn move_cursor(&mut self, delta: isize, extend: bool) {
        let n = self.listing.order.len();
        if n == 0 {
            return;
        }
        let cur = self.listing.cursor.and_then(|c| self.listing.position(c));
        let pos = match cur {
            None => {
                if delta >= 0 {
                    0
                } else {
                    n - 1
                }
            }
            Some(p) => (p as isize + delta).clamp(0, n as isize - 1) as usize,
        };
        let idx = self.listing.order[pos];
        if extend {
            let a = self.listing.anchor.and_then(|a| self.listing.position(a)).unwrap_or(pos);
            self.listing.selected = (a.min(pos)..=a.max(pos)).map(|p| self.listing.order[p]).collect();
            self.listing.cursor = Some(idx);
        } else {
            self.select_only(idx);
        }
        self.reveal_idx(idx);
    }

    fn on_key(&mut self, key: Key, mods: Modifiers, text: Option<String>) -> Task<Message> {
        self.mods = mods;
        let ctrl = mods.control();
        if let Some(c) = self.conflicts.front() {
            let _ = c;
            if let Key::Named(Named::Escape) = key {
                return self.update(Message::Answer(Choice::Cancel));
            }
            return Task::none();
        }
        if self.confirm_delete.is_some() {
            match key {
                Key::Named(Named::Escape) => return self.update(Message::ConfirmDelete(false)),
                Key::Named(Named::Enter) => return self.update(Message::ConfirmDelete(true)),
                _ => return Task::none(),
            }
        }
        if self.renaming.is_some() {
            if let Key::Named(Named::Escape) = key {
                self.renaming = None;
            }
            return Task::none();
        }
        let cols = self.geom.get().cols.max(1) as isize;
        let grid = self.mode == Mode::Icons;
        match key.as_ref() {
            Key::Named(Named::ArrowDown) if mods.alt() => {
                if let Some(&i) = self.listing.selected.iter().next() {
                    self.open_idx(i);
                }
            }
            Key::Named(Named::ArrowUp) if mods.alt() => {
                if let Some(p) = self.listing.dir.parent() {
                    let p = p.to_path_buf();
                    self.open_dir(p, true);
                }
            }
            Key::Named(Named::ArrowLeft) if mods.alt() => return self.update(Message::Back),
            Key::Named(Named::ArrowRight) if mods.alt() => return self.update(Message::Forward),
            Key::Named(Named::ArrowDown) => self.move_cursor(if grid { cols } else { 1 }, mods.shift()),
            Key::Named(Named::ArrowUp) => self.move_cursor(if grid { -cols } else { -1 }, mods.shift()),
            Key::Named(Named::ArrowRight) if grid => self.move_cursor(1, mods.shift()),
            Key::Named(Named::ArrowLeft) if grid => self.move_cursor(-1, mods.shift()),
            Key::Named(Named::Home) => self.move_cursor(-(self.listing.order.len() as isize), mods.shift()),
            Key::Named(Named::End) => self.move_cursor(self.listing.order.len() as isize, mods.shift()),
            Key::Named(Named::PageDown) => {
                let rows = (self.geom.get().bounds.height / crate::ui::file_view::ROW_H).max(1.0) as isize;
                self.move_cursor(if grid { cols * 4 } else { rows }, mods.shift())
            }
            Key::Named(Named::PageUp) => {
                let rows = (self.geom.get().bounds.height / crate::ui::file_view::ROW_H).max(1.0) as isize;
                self.move_cursor(-(if grid { cols * 4 } else { rows }), mods.shift())
            }
            Key::Named(Named::Enter) => {
                if self.listing.selected.len() == 1 {
                    let i = *self.listing.selected.iter().next().unwrap();
                    self.open_idx(i);
                }
            }
            Key::Named(Named::Backspace) => return self.update(Message::Back),
            Key::Named(Named::F2) => return self.menu_action(MenuAction::Rename),
            Key::Named(Named::F5) => self.reload(),
            Key::Named(Named::Delete) => return self.menu_action(if mods.shift() { MenuAction::DeletePermanently } else { MenuAction::Trash }),
            Key::Named(Named::Escape) => {
                if self.context.is_some() || self.sort_menu || self.jobs_open {
                    self.close_menus();
                } else if self.side_open && self.side_mode() == SideMode::Overlay {
                    self.close_overlay_sidebar();
                } else if !self.search.is_empty() {
                    self.search.clear();
                    self.listing.set_filter("");
                } else {
                    self.listing.selected.clear();
                }
            }
            Key::Character(c) if ctrl && mods.alt() && c.eq_ignore_ascii_case("s") => return self.update(Message::ToggleSidebar),
            Key::Character(c) if ctrl => match c.to_lowercase().as_str() {
                "c" => return self.menu_action(MenuAction::Copy),
                "x" => return self.menu_action(MenuAction::Cut),
                "v" => return self.menu_action(MenuAction::Paste),
                "a" => {
                    self.listing.selected = self.listing.order.iter().copied().collect();
                }
                "n" if mods.shift() => return self.menu_action(MenuAction::NewFolder),
                "f" => return self.update(Message::OpenSearch),
                "h" => return self.menu_action(MenuAction::ToggleHidden),
                "z" => {
                    if let Some(u) = self.undo.take() {
                        self.start_job(JobKind::Undo(u));
                    }
                }
                "d" => return self.menu_action(MenuAction::Duplicate),
                "1" => self.mode = Mode::Icons,
                "2" => self.mode = Mode::List,
                "r" => self.reload(),
                _ => {}
            },
            _ => {
                // type to select
                if let Some(t) = text.filter(|t| !ctrl && !mods.alt() && t.chars().all(|c| !c.is_control())) {
                    if self.typeahead.1.elapsed() > Duration::from_millis(900) {
                        self.typeahead.0.clear();
                    }
                    self.typeahead.0.push_str(&t.to_lowercase());
                    self.typeahead.1 = Instant::now();
                    let prefix = self.typeahead.0.clone();
                    if let Some(&idx) = self.listing.order.iter().find(|&&i| self.listing.entry(i).name.to_lowercase().starts_with(&prefix)) {
                        self.select_only(idx);
                        self.reveal_idx(idx);
                    }
                }
            }
        }
        Task::none()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![event::listen_with(|e, status, _id| match e {
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, text, .. }) if status == event::Status::Ignored => Some(Message::Key(key, modifiers, text.map(|t| t.to_string()))),
            Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => Some(Message::DragMods(m)),
            Event::Window(window::Event::Focused) => Some(Message::Focus(true)),
            Event::Window(window::Event::Resized(size)) => Some(Message::WindowSized(size)),
            Event::Window(window::Event::Unfocused) => Some(Message::Focus(false)),
            _ => None,
        })];
        if self.drag.is_some() {
            subs.push(event::listen_with(|e, _s, _id| match e {
                Event::Mouse(mouse::Event::CursorMoved { position }) => Some(Message::DragMove(position)),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => Some(Message::DragEnd),
                _ => None,
            }));
        }
        if !self.jobs.is_empty() || self.toast.is_some() {
            subs.push(minice_ui::sys::frame_tick(100).map(|_| Message::Tick));
        }
        if !self.side.settled() {
            // display-rate frames only while the sidebar slides
            subs.push(minice_ui::sys::frame_tick(16).map(Message::SideTick));
        }
        Subscription::batch(subs)
    }

    // ---- scripted runs (screenshots, measurements) ------------------------------------------------------

    fn script_step(&mut self) -> Task<Message> {
        let Some(line) = self.script.pop_front() else { return Task::none() };
        let words = split_quoted(&line);
        let cmd = words.first().map(String::as_str).unwrap_or("");
        let arg: Vec<&str> = words.iter().skip(1).map(String::as_str).collect();
        let next = |ms: u64| delay(ms, Message::Script);
        eprintln!("minice-files: script: {line}");
        match cmd {
            "wait" => return next(arg.first().and_then(|a| a.parse().ok()).unwrap_or(300)),
            "shot" => {
                let name = arg.first().unwrap_or(&"shot").to_string();
                if let Some(id) = self.window {
                    return Task::batch([window::screenshot(id).map(move |s| Message::Shot(name.clone(), s)), next(150)]);
                }
            }
            "cshot" => {
                // the composited desktop from minice-comp (--dev-ipc): shadow, rounded clip, blur
                let path = self.shots_dir.join(format!("{}.png", arg.first().unwrap_or(&"cshot")));
                std::thread::spawn(move || {
                    use std::io::Write;
                    let sock = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default()).join("minice/comp.sock");
                    if let Ok(mut s) = std::os::unix::net::UnixStream::connect(sock) {
                        let _ = writeln!(s, "{{\"cmd\":\"screenshot\",\"path\":\"{}\"}}", path.display());
                        std::thread::sleep(Duration::from_millis(400));
                    }
                });
                return next(600);
            }
            "cd" => {
                let p = PathBuf::from(arg.join(" "));
                self.open_dir(p, true);
            }
            "view" => self.mode = if arg.first() == Some(&"list") { Mode::List } else { Mode::Icons },
            "select" => {
                for a in arg {
                    if let Some(i) = self.listing.index_of_name(a) {
                        self.listing.selected.insert(i);
                        self.listing.cursor = Some(i);
                        self.reveal_idx(i);
                    }
                }
            }
            "selectn" => {
                let n: usize = arg.first().and_then(|a| a.parse().ok()).unwrap_or(1);
                self.listing.selected = self.listing.order.iter().take(n).copied().collect();
            }
            "drop" => {
                // drop <dst>  <src...>: a Drop job like a mouse drop
                if let Some((dst, srcs)) = arg.split_first() {
                    let srcs: Vec<PathBuf> = srcs.iter().map(PathBuf::from).collect();
                    self.start_job(JobKind::Drop { srcs, dst: PathBuf::from(dst) });
                }
            }
            "copyjob" => {
                // copyjob <dst> <src...>: an explicit copy (a drop on the same filesystem would move)
                if let Some((dst, srcs)) = arg.split_first() {
                    let srcs: Vec<PathBuf> = srcs.iter().map(PathBuf::from).collect();
                    self.start_job(JobKind::Copy { srcs, dst: PathBuf::from(dst) });
                }
            }
            "copydir" => {
                // copydir <dst> <srcdir>: copy every entry of srcdir (listed on a worker), like a big drop
                if let (Some(dst), Some(src)) = (arg.first(), arg.get(1)) {
                    let (dst, src) = (PathBuf::from(dst), PathBuf::from(src));
                    spawn_io(&self.tx, move || std::fs::read_dir(&src).map(|r| r.flatten().map(|e| e.path()).collect::<Vec<_>>()).unwrap_or_default(), move |srcs| Message::StartJob(Arc::new(JobKind::Copy { srcs, dst })));
                }
            }
            "pss" => {
                let label = arg.first().unwrap_or(&"").to_string();
                std::thread::spawn(move || {
                    let s = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
                    let kb = |k: &str| s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).unwrap_or("?").to_string();
                    eprintln!("minice-files trace: pss {label}: Pss {} kB, Rss {} kB, Anon {} kB", kb("Pss:"), kb("Rss:"), kb("Pss_Anon:"));
                });
            }
            "jobs" => self.jobs_open = true,
            "sidebar" => return Task::batch([self.update(Message::ToggleSidebar), next(600)]),
            "winsize" => {
                // winsize WxH: resize the window (narrow/wide shots)
                if let (Some(id), Some((w, h))) = (self.window, arg.first().and_then(|a| a.split_once('x'))) {
                    if let (Ok(w), Ok(h)) = (w.parse(), h.parse()) {
                        return Task::batch([window::resize(id, Size::new(w, h)), next(600)]);
                    }
                }
            }
            "answer" => {
                let c = match arg.first().copied() {
                    Some("replace") => Choice::Replace,
                    Some("keep") => Choice::KeepBoth,
                    Some("skip") => Choice::Skip,
                    _ => Choice::Cancel,
                };
                if arg.get(1) == Some(&"all") {
                    self.apply_all = true;
                }
                return Task::batch([self.update(Message::Answer(c)), next(250)]);
            }
            "context" => self.context = Some(ContextMenu { at: Point::new(arg.first().and_then(|a| a.parse().ok()).unwrap_or(500.0), arg.get(1).and_then(|a| a.parse().ok()).unwrap_or(300.0)), on_item: true }),
            "sortmenu" => self.sort_menu = true,
            "close-menus" => self.close_menus(),
            "hover-drag" => {
                // hover-drag x y: show an internal drag preview at (x, y)
                let paths = self.listing.selected_paths();
                let idxs = self.listing.selected.clone();
                let lead = idxs.iter().next().map(|&i| (self.listing.entry(i).is_dir(), self.listing.entry(i).kind));
                let p = Point::new(arg.first().and_then(|a| a.parse().ok()).unwrap_or(400.0), arg.get(1).and_then(|a| a.parse().ok()).unwrap_or(300.0));
                self.drag = Some(Drag { paths, idxs, pos: p, copy: false, lead, external: false });
            }
            "end-drag" => self.drag = None,
            "rename" => {
                if let Some(&i) = self.listing.selected.iter().next() {
                    return Task::batch([self.start_rename(i), next(300)]);
                }
            }
            "search" => {
                self.search = arg.join(" ");
                self.listing.set_filter(&self.search);
            }
            "key" => {
                let k = arg.first().copied().unwrap_or("");
                let (mods, key) = match k {
                    "escape" => (Modifiers::empty(), Key::Named(Named::Escape)),
                    "down" => (Modifiers::empty(), Key::Named(Named::ArrowDown)),
                    "right" => (Modifiers::empty(), Key::Named(Named::ArrowRight)),
                    "end" => (Modifiers::empty(), Key::Named(Named::End)),
                    "pagedown" => (Modifiers::empty(), Key::Named(Named::PageDown)),
                    _ => (Modifiers::empty(), Key::Character(k.into())),
                };
                let t = self.on_key(key, mods, None);
                return Task::batch([t, next(200)]);
            }
            "quit" => return iced::exit(),
            _ => eprintln!("minice-files: unknown script command {cmd}"),
        }
        next(250)
    }
}

fn trace_on() -> bool {
    static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *T.get_or_init(|| std::env::var_os("MINICE_FILES_TRACE").is_some())
}

/// Split a script line on spaces, keeping "double quoted" words together.
fn split_quoted(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut q = false;
    for c in s.chars() {
        match c {
            '"' => q = !q,
            ' ' | '\t' if !q => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn delay(ms: u64, m: Message) -> Task<Message> {
    Task::perform(
        async move {
            let (tx, rx) = iced::futures::channel::oneshot::channel();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(ms));
                let _ = tx.send(());
            });
            let _ = rx.await;
        },
        move |_| m.clone(),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropHow {
    /// In-app drag without Ctrl: move within a filesystem, copy across (Finder's rule).
    Auto,
    Copy,
    Move,
}

/// The job for a drop of `paths` on `dst`. A drop on the Trash (its `files` folder) trashes properly (with
/// .trashinfo) instead of moving into it; a drop onto the items' own folder, or of a folder onto itself, is nothing.
pub fn drop_job(trash_home: &Path, paths: Vec<PathBuf>, dst: PathBuf, how: DropHow) -> Option<JobKind> {
    if paths.is_empty() || paths.iter().any(|p| p == &dst) {
        return None;
    }
    if dst.starts_with(trash_home) {
        let srcs: Vec<PathBuf> = paths.into_iter().filter(|p| !p.starts_with(trash_home)).collect();
        return (!srcs.is_empty()).then_some(JobKind::Trash(srcs));
    }
    if how != DropHow::Copy && paths.iter().all(|p| p.parent() == Some(dst.as_path())) {
        return None;
    }
    Some(match how {
        DropHow::Copy => JobKind::Copy { srcs: paths, dst },
        DropHow::Move => JobKind::Move { srcs: paths, dst },
        DropHow::Auto => JobKind::Drop { srcs: paths, dst },
    })
}

/// text/uri-list or plain paths (one per line) → paths.
pub fn parse_uri_list(s: &str) -> Vec<PathBuf> {
    s.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).filter_map(|l| if l.starts_with('/') { Some(PathBuf::from(l)) } else { uri_to_path(l) }).collect()
}

pub fn uri_to_path(u: &str) -> Option<PathBuf> {
    let rest = u.trim().strip_prefix("file://")?;
    // file://host/path: only local (empty host or localhost)
    let path = if rest.starts_with('/') { rest } else { rest.strip_prefix("localhost")? };
    let bytes: Vec<u8> = percent_encoding::percent_decode_str(path).collect();
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

#[allow(dead_code)]
fn is_parent(p: &Path, dir: &Path) -> bool {
    p.parent() == Some(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasting_a_cut_empties_both_clipboards_and_a_copy_keeps_them() {
        struct Watch(std::cell::Cell<u32>);
        impl SystemClipboard for Watch {
            fn clear(&self) {
                self.0.set(self.0.get() + 1);
            }
        }
        let w = Watch(std::cell::Cell::new(0));
        let mut clip = Some((vec![PathBuf::from("/a")], false));
        let mut idx = Some(HashSet::from([1]));
        let j = paste_job(vec![PathBuf::from("/a")], false, PathBuf::from("/d"), &mut clip, &mut idx, Some(&w));
        assert!(matches!(j, JobKind::Copy { .. }) && clip.is_some() && idx.is_some() && w.0.get() == 0);
        clip = Some((vec![PathBuf::from("/a")], true));
        let j = paste_job(vec![PathBuf::from("/a")], true, PathBuf::from("/d"), &mut clip, &mut idx, Some(&w));
        assert!(matches!(j, JobKind::Move { .. }));
        assert!(clip.is_none() && idx.is_none());
        assert_eq!(w.0.get(), 1, "the system clipboard is emptied after a cut is pasted");
    }

    #[test]
    fn sidebar_blur_covers_the_sidebar_and_follows_the_round_corners() {
        let v = sidebar_blur_rects(700.0, 212.0, 16.0);
        let area: i64 = v.iter().map(|&(_, _, w, h)| w as i64 * h as i64).sum();
        assert!(area < 212 * 700 && area > 212 * 700 - 2 * 16 * 16, "{area}");
        assert!(v.iter().all(|&(x, y, w, h)| x >= 0 && y >= 0 && x + w <= 212 && y + h <= 700));
        // the first row is inset by most of the radius, the 16th not at all
        let row = |y: i32| v.iter().find(|r| r.1 == y && r.3 == 1).copied().unwrap();
        assert!(row(0).0 >= 10 && row(15).0 <= 1);
        assert_eq!(row(699).0, row(0).0, "bottom corner mirrors the top");
        // middle covers the rest exactly
        assert!(v.contains(&(0, 16, 212, 700 - 32)));
    }

    #[test]
    fn drops_on_the_trash_trash_and_actions_are_honoured() {
        let th = PathBuf::from("/h/.local/share/Trash");
        let a = vec![PathBuf::from("/h/a.txt")];
        assert!(matches!(drop_job(&th, a.clone(), th.join("files"), DropHow::Auto), Some(JobKind::Trash(v)) if v == a));
        assert!(matches!(drop_job(&th, a.clone(), th.join("files"), DropHow::Copy), Some(JobKind::Trash(_))));
        assert!(matches!(drop_job(&th, a.clone(), "/x".into(), DropHow::Copy), Some(JobKind::Copy { .. })));
        assert!(matches!(drop_job(&th, a.clone(), "/x".into(), DropHow::Move), Some(JobKind::Move { .. })));
        assert!(matches!(drop_job(&th, a.clone(), "/x".into(), DropHow::Auto), Some(JobKind::Drop { .. })));
        assert!(drop_job(&th, a.clone(), "/h".into(), DropHow::Auto).is_none());
        assert!(drop_job(&th, vec!["/h/d".into()], "/h/d".into(), DropHow::Copy).is_none());
    }

    #[test]
    fn uris() {
        assert_eq!(uri_to_path("file:///home/u/My%20File.txt"), Some(PathBuf::from("/home/u/My File.txt")));
        assert_eq!(uri_to_path("file://localhost/etc/x"), Some(PathBuf::from("/etc/x")));
        assert_eq!(uri_to_path("file://otherhost/etc/x"), None);
        assert_eq!(uri_to_path("https://example.com/a"), None);
        assert_eq!(parse_uri_list("# comment\r\nfile:///a/b\r\n/c/d\n"), vec![PathBuf::from("/a/b"), PathBuf::from("/c/d")]);
        let p = PathBuf::from("/tmp/a b#c");
        assert_eq!(uri_to_path(&thumbs::uri_for(&p)), Some(p));
        use std::os::unix::ffi::OsStringExt;
        let raw = PathBuf::from(std::ffi::OsString::from_vec(b"/tmp/caf\xe9.txt".to_vec()));
        assert_eq!(thumbs::uri_for(&raw), "file:///tmp/caf%E9.txt");
        assert_eq!(uri_to_path(&thumbs::uri_for(&raw)), Some(raw));
        assert_eq!(split_quoted("drop \"/a b\" /c"), vec!["drop", "/a b", "/c"]);
    }
}
