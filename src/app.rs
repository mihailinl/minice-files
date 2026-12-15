//! Application state and update. Every filesystem call goes to a worker (lister, watcher, job threads,
//! thumbnail pool, small one-shot threads); results come back as messages through one channel.
use crate::lang::{tr, trf};
use crate::dnd::{Dnd, DndEvent, DropAction};
use crate::info::Info;
use crate::lister::{self, Current, ListEvent};
use crate::model::{Listing, Sort, SortKey};
use crate::ops::jobs::{self, Job, JobEvent, JobKind};
use crate::ops::{self, trash::Trash, Answer, Choice, Conflict, Undo};
use crate::places::{self, Place, PlaceIcon};
use crate::tabs::Tabs;
use crate::thumbs;
use crate::uri;
use crate::ui::file_view::{Geom, Mode, Thumb, ThumbLook, ViewEvent};
use crate::ui::tiles::Special;
use iced::futures::channel::mpsc;
use iced::keyboard::Modifiers;
use iced::widget::operation;
use iced::{event, keyboard, mouse, window, Event, Point, Size, Subscription, Task};
use minice_glass::motion::{self, Tween};
use minice_glass::window_fx::WindowFx;
use minice_glass::{Glass, System, WinAction};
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
    /// another app asked to show folders or items (`crate::filemanager1`)
    Reveal(crate::filemanager1::Reveal),
    /// the file chooser's own messages (src/portal/dialog/)
    Chooser(crate::portal::dialog::update::Msg),
    WindowId(Option<window::Id>),
    WindowRaw(Option<Dnd>, Option<Arc<WindowFx>>),
    WindowSized(Size),
    Maximized(bool),
    System(Box<System>),
    List(Arc<ListEvent>),
    Sorted { gen: u64, sort: Sort, base: Arc<Vec<u32>> },
    Job(Arc<JobEvent>),
    Thumb(Arc<thumbs::Done>),
    Places(Arc<(Vec<Place>, Vec<Place>)>),
    /// UDisks' disks, now and after every change (`crate::udisks::bus::watch`)
    Volumes(Arc<Vec<crate::udisks::Volume>>),
    /// a click on a disk that is not mounted: mount it, or ask for its passphrase first
    OpenVolume(Box<Place>),
    /// the passphrase dialog
    Unlock(UnlockMsg),
    /// a disk was mounted (unlocked first when it was locked): its mount point
    VolumeOpened(Result<PathBuf, crate::udisks::BusError>),
    Info(Arc<Info>),
    View(ViewEvent),
    Navigate(PathBuf),
    Back,
    Forward,
    Tab(usize),
    CloseTab(usize),
    NewTab,
    SetMode(Mode),
    SortBy(SortKey),
    Search(String),
    /// the location bar's text mode (`crate::location`)
    Location(crate::location::LocMsg),
    ToggleInfo,
    Zoom(f32),
    Key(keyboard::Key, Modifiers, Option<String>),
    Focus(bool),
    Win(WinAction),
    DragWindow,
    ToggleMaximize,
    WindowMenu,
    Resize(window::Direction),
    Answer(Choice),
    ApplyAll(bool),
    ConfirmDelete(bool),
    /// a double-clicked file was opened or run, or needs a question first (`crate::opener::activate`)
    Opened(crate::opener::Outcome),
    /// the answer to the run question
    LaunchReply(crate::opener::Reply),
    CancelJob(u64),
    PauseJob(u64),
    RenameInput(String),
    RenameCommit,
    Renamed(Result<(PathBuf, PathBuf), String>),
    Created(Result<PathBuf, String>),
    Menu(MenuAction),
    /// a right click on a sidebar row (window coordinates)
    PlaceMenu(Place, Point),
    /// a right click on a tab
    TabMenu(usize, Point),
    /// the Properties window's facts (`props_gen` at the request)
    Props(Arc<crate::properties::Props>, u64),
    CloseProps,
    /// the Trash's items to empty, after the question
    EmptyTrashAsk(Vec<PathBuf>),
    CloseMenus,
    Tick,
    Anim,
    DragMove(Point),
    DragEnd,
    DragMods(Modifiers),
    Pasted(Option<String>),
    PastedUris(Option<(Vec<String>, bool)>),
    DropDecided(Vec<PathBuf>, PathBuf, DropAction),
    Toast(String),
    Script,
    Shot(String, window::Screenshot),
    Dnd(Arc<DndEvent>),
    StartJob(Arc<JobKind>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    Open,
    OpenWith,
    OpenInNewTab,
    Terminal,
    Compress,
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
    Properties,
    ViewGrid,
    ViewList,
    Sort(SortKey),
    EmptyTrash,
    NewTab,
    CloseTab,
    CloseOtherTabs,
    Unmount,
    /// unmount, then lock the LUKS container
    Lock,
    Eject,
}

/// The passphrase dialog's input.
#[derive(Debug, Clone)]
pub enum UnlockMsg {
    Input(crate::udisks::Secret),
    Show(bool),
    Submit,
    Cancel,
}

/// The passphrase dialog of a locked disk. The passphrase is zeroed when the dialog closes.
pub struct UnlockDialog {
    pub volume: crate::udisks::Volume,
    pub pass: crate::udisks::Secret,
    pub show: bool,
    pub error: Option<String>,
    /// unlocking and mounting
    pub busy: bool,
}

/// What a context menu is about.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuTarget {
    /// the selection in the view; `on_dir`: the item under the pointer is a folder (Open in new tab, terminal)
    Items { on_dir: bool },
    /// empty space in the shown folder
    Background,
    /// a sidebar row: a place, a disk, a network mount or the Trash
    Place(Place),
    /// a tab in the tabs row
    Tab(usize),
}

#[derive(Debug, Clone)]
pub struct ContextMenu {
    pub at: Point,
    pub target: MenuTarget,
    pub opened: Instant,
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
    /// The first item's look for the preview: (is_dir, kind, name).
    pub lead: Option<(bool, crate::kind::Kind, String)>,
    /// Turned into a system (Wayland) drag after leaving the window.
    pub external: bool,
}

/// Short-lived motion the view reads (handoff §4 "Motion"); all of it is instant with reduced motion.
pub struct Motion {
    /// information panel shown, 0..1 (300 ms)
    pub info: Tween,
    /// the copy toast, 0..1 (320 ms)
    pub toast: Tween,
    /// the file chooser rising into place as it opens, 0..1 (§6: 300 ms; Files' window is at 1)
    pub rise: Tween,
}

impl Motion {
    pub fn new(chooser: bool) -> Motion {
        let rise = Duration::from_millis(minice_glass::rise::RISE_MS);
        Motion { info: Tween::new(1.0, Duration::from_millis(300)), toast: Tween::new(0.0, Duration::from_millis(320)), rise: Tween::new(if chooser { 0.0 } else { 1.0 }, rise) }
    }

    /// How far the chooser has risen (1 with reduced motion: it is simply there).
    pub fn risen(&self, reduced: bool, now: Instant) -> f32 {
        if reduced {
            1.0
        } else {
            self.rise.value(now)
        }
    }
}

pub struct App {
    pub window: Option<window::Id>,
    pub glass: Glass,
    pub listing: Listing,
    current: Current,
    next_gen: u64,
    pub tabs: Tabs,
    pub mode: Mode,
    pub sort: Sort,
    pub show_hidden: bool,
    pub search: String,
    /// the location bar's field, while it is open instead of the crumbs (`crate::location`)
    pub location: Option<crate::location::Edit>,
    pub places: Vec<Place>,
    /// the Devices rows: `mounted` with `volumes` merged in (`places::merge_devices`)
    pub devices: Vec<Place>,
    /// mountinfo's disks
    pub(crate) mounted: Vec<Place>,
    /// UDisks' disks
    pub(crate) volumes: Vec<crate::udisks::Volume>,
    /// UDisks2, once connected (`crate::volumes`)
    pub(crate) disk_bus: Arc<std::sync::OnceLock<Arc<dyn crate::udisks::DiskBus>>>,
    pub unlock: Option<UnlockDialog>,
    pub network: Vec<Place>,
    pub trash: Trash,
    pub trash_place: Place,
    pub specials: HashMap<u32, Special>,
    pub thumbs: HashMap<u32, Thumb>,
    thumb_none: HashSet<u32>,
    pool: thumbs::Pool,
    pub geom: Rc<Cell<Geom>>,
    pub reveal: (u64, Option<usize>),
    pub jobs: Vec<Job>,
    next_job: u64,
    pub conflicts: VecDeque<PendingConflict>,
    pub apply_all: bool,
    pub confirm_delete: Option<Vec<PathBuf>>,
    /// the question before running a script, an unmarked program or an untrusted launcher
    pub launch_ask: Option<crate::opener::Question>,
    pub undo: Option<Undo>,
    clipboard: Option<(Vec<PathBuf>, bool)>,
    pub cut_idx: Option<HashSet<u32>>,
    pub renaming: Option<(u32, String)>,
    pub context: Option<ContextMenu>,
    /// the Properties window, and the request it answers (a newer request drops older answers)
    pub props: Option<Arc<crate::properties::Props>>,
    pub(crate) props_gen: u64,
    /// the delete question is about emptying the Trash (other words)
    pub confirm_empty: bool,
    pub drag: Option<Drag>,
    /// a drag from another app is over this point
    pub drop_hover: Option<Point>,
    pub(crate) typeahead: (String, Instant),
    pub toast: Option<(String, Instant)>,
    pub(crate) tx: mpsc::UnboundedSender<Message>,
    band_base: HashSet<u32>,
    pending_select: Vec<(String, bool)>,
    /// the boot folder is only a placeholder until the first FileManager1 call (`Args::service`)
    reveal_in_place: bool,
    pub free_space: Option<u64>,
    pub(crate) script: VecDeque<String>,
    pub(crate) shots_dir: PathBuf,
    pub(crate) mods: Modifiers,
    dnd: Option<Dnd>,
    pub win_size: Size,
    pub info_open: bool,
    pub info: Option<Arc<Info>>,
    info_for: Option<PathBuf>,
    pub zoom: f32,
    pub motion: Motion,
    favorites_by_path: HashMap<PathBuf, Special>,
    /// This window is the file chooser (`minice-files --chooser-ui`, src/portal/dialog/)
    pub chooser: Option<Box<crate::portal::dialog::ChooserUi>>,
}

pub struct Args {
    pub dir: PathBuf,
    /// names in `dir` to select once it is listed (`--select`, or a file named on the command line)
    pub select: Vec<String>,
    /// started by D-Bus activation: the first FileManager1 call replaces the boot folder instead of opening a tab
    pub service: bool,
    pub script: Option<PathBuf>,
    pub shots: PathBuf,
    /// run as the file chooser for this request
    pub chooser: Option<crate::portal::request::ChooserRequest>,
}

fn sink<T: Send + 'static>(tx: &mpsc::UnboundedSender<Message>, f: fn(T) -> Message) -> impl Fn(T) + Send + Sync + 'static {
    let tx = tx.clone();
    move |e| {
        let _ = tx.unbounded_send(f(e));
    }
}

/// The system clipboard as a paste sees it (a trait so tests can watch it).
trait SystemClipboard {
    fn clear(&self);
}

impl SystemClipboard for Dnd {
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

/// Run a blocking closure on a short-lived thread and turn its result into a message.
pub(crate) fn spawn_io<T: Send + 'static>(tx: &mpsc::UnboundedSender<Message>, f: impl FnOnce() -> T + Send + 'static, to: impl FnOnce(T) -> Message + Send + 'static) {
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
        let glass = Glass::new();
        let mut app = App {
            window: None,
            glass,
            listing: Listing::new(args.dir.clone(), 0, Sort::default(), false),
            current: Current::default(),
            next_gen: 0,
            tabs: Tabs::new(args.dir.clone()),
            mode: Mode::Grid,
            sort: Sort::default(),
            show_hidden: false,
            search: String::new(),
            places: Vec::new(),
            devices: Vec::new(),
            mounted: Vec::new(),
            volumes: Vec::new(),
            disk_bus: Arc::new(std::sync::OnceLock::new()),
            unlock: None,
            network: Vec::new(),
            trash_place: places::trash_place(&Trash::from_env().home),
            trash: Trash::from_env(),
            specials: HashMap::new(),
            thumbs: HashMap::new(),
            thumb_none: HashSet::new(),
            pool,
            geom: Rc::new(Cell::new(Geom::default())),
            reveal: (0, None),
            jobs: Vec::new(),
            next_job: 0,
            conflicts: VecDeque::new(),
            apply_all: false,
            confirm_delete: None,
            launch_ask: None,
            undo: None,
            clipboard: None,
            cut_idx: None,
            renaming: None,
            location: None,
            context: None,
            props: None,
            props_gen: 0,
            confirm_empty: false,
            drag: None,
            drop_hover: None,
            typeahead: (String::new(), Instant::now()),
            toast: None,
            tx: tx.clone(),
            band_base: HashSet::new(),
            pending_select: Vec::new(),
            reveal_in_place: args.service,
            free_space: None,
            script,
            shots_dir: args.shots,
            mods: Modifiers::default(),
            dnd: None,
            win_size: Size::ZERO,
            info_open: true,
            info: None,
            info_for: None,
            zoom: 0.5,
            motion: Motion::new(args.chooser.is_some()),
            favorites_by_path: HashMap::new(),
            chooser: args.chooser.map(|r| Box::new(crate::portal::dialog::ChooserUi::new(r))),
        };
        app.spawn_places();
        app.spawn_disks();
        app.open_dir(args.dir, false);
        app.pending_select = args.select.into_iter().map(|n| (n, false)).collect();
        if app.chooser.is_none() {
            crate::filemanager1::serve(app.tx.clone());
        }
        if let Some(ms) = crate::ui::file_view::trace_ms() {
            eprintln!("minice-files trace: boot done {ms:.1} ms after start");
        }
        let mut tasks = vec![Task::run(rx, |m| m), window::oldest().map(Message::WindowId), app.chooser_boot()];
        if !app.script.is_empty() {
            tasks.push(crate::script::delay(900, Message::Script));
        }
        (app, Task::batch(tasks))
    }

    /// Places and mounted disks, read on a worker.
    fn read_places() -> (Vec<Place>, Vec<Place>) {
        let home = ops::trash::home_dir();
        let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
        (places::favorites(&home, &config), places::locations())
    }

    /// Read the places again now (free space after a job), besides the mount watcher's own reads.
    pub(crate) fn refresh_places(&self) {
        spawn_io(&self.tx, Self::read_places, |p| Message::Places(Arc::new(p)));
    }

    fn spawn_places(&self) {
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new().name("places".into()).spawn(move || {
            loop {
                if tx.unbounded_send(Message::Places(Arc::new(Self::read_places()))).is_err() {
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

    /// List `path` in the active tab; `record` adds it to the tab's history (Back and Forward pass false).
    pub(crate) fn open_dir(&mut self, path: PathBuf, record: bool) {
        self.next_gen += 1;
        let gen = self.next_gen;
        self.current.0.store(gen, std::sync::atomic::Ordering::Relaxed);
        let came_from = self.listing.dir.clone();
        self.listing = Listing::new(path.clone(), gen, self.sort, self.show_hidden);
        if !self.search.is_empty() {
            self.search.clear();
        }
        self.thumbs.clear();
        self.thumb_none.clear();
        self.specials.clear();
        self.renaming = None;
        self.location = None;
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
            self.tabs.cur_mut().visit(path.clone());
        }
        self.pool.set_wanted(Vec::new());
        if crate::recent::is_dir(&path) {
            self.listing.sort = crate::recent::SORT;
            crate::recent::spawn_list(gen, self.current.clone(), self.recent_want(), sink(&self.tx, |e| Message::List(Arc::new(e))));
        } else {
            lister::spawn_list(path.clone(), gen, self.current.clone(), sink(&self.tx, |e| Message::List(Arc::new(e))));
            lister::spawn_watch(path, gen, self.current.clone(), sink(&self.tx, |e| Message::List(Arc::new(e))));
        }
        self.refresh_info();
    }

    /// Show what another app asked for: a tab per folder (the boot tab itself when Files was started for this), the
    /// items selected in the last one, the window raised.
    fn reveal(&mut self, r: crate::filemanager1::Reveal) -> Task<Message> {
        let n = r.folders.len();
        for (i, (dir, names)) in r.folders.into_iter().enumerate() {
            if std::mem::take(&mut self.reveal_in_place) {
                self.open_dir(dir, true);
            } else {
                self.tabs.open(dir.clone());
                self.open_dir(dir, false);
            }
            if i + 1 == n {
                self.pending_select = names.into_iter().map(|n| (n, false)).collect();
            }
        }
        if r.properties && !self.info_open {
            self.info_open = true;
            self.motion.info.set(1.0, Instant::now());
        }
        let select = self.try_pending_select();
        match self.window {
            Some(id) => Task::batch([select, window::gain_focus(id)]),
            None => select,
        }
    }

    pub(crate) fn reload(&mut self) {
        let sel: Vec<String> = self.listing.selected.iter().map(|&i| self.listing.entry(i).name.to_string()).collect();
        let dir = self.listing.dir.clone();
        self.open_dir(dir, false);
        self.pending_select = sel.into_iter().map(|n| (n, false)).collect();
    }

    pub fn can_back(&self) -> bool {
        self.tabs.cur().can_back()
    }
    pub fn can_forward(&self) -> bool {
        self.tabs.cur().can_forward()
    }

    /// A folder's name for people: "Home", "Trash", "System" for `/`, "Recent" for the chooser's Recent place.
    pub fn dir_name(&self, d: &Path) -> String {
        if crate::recent::is_dir(d) {
            return tr("Recent").into();
        }
        if d == ops::trash::home_dir() {
            return tr("Home").into();
        }
        if d == self.trash.home.join("files") {
            return tr("Trash").into();
        }
        d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| tr("System").into())
    }

    pub fn title(&self) -> String {
        self.dir_name(&self.listing.dir)
    }

    /// The glyph of a folder (tabs): its place's (Downloads, Pictures, a drive, the Trash), code for projects,
    /// else a plain folder.
    pub fn dir_glyph(&self, d: &Path) -> &'static str {
        if crate::recent::is_dir(d) {
            return minice_glass::glyph::CLOCK;
        }
        if d.starts_with(self.trash.home.join("files")) {
            return minice_glass::glyph::TRASH;
        }
        if let Some(p) = self.places.iter().chain(&self.devices).chain(&self.network).find(|p| p.path == d) {
            return crate::ui::tiles::place_glyph(p.icon);
        }
        if let Some(p) = self.places.iter().find(|p| p.icon == PlaceIcon::Projects) {
            if d.starts_with(&p.path) {
                return minice_glass::glyph::CODE;
            }
        }
        if d.starts_with(ops::trash::home_dir()) {
            return minice_glass::glyph::FOLDER;
        }
        minice_glass::glyph::DRIVE
    }

    /// The location capsule's glyph: home for anything under home (the mockup's), else the place's.
    pub fn location_glyph(&self) -> &'static str {
        let d = &self.listing.dir;
        if !d.starts_with(self.trash.home.join("files")) && d.starts_with(ops::trash::home_dir()) {
            return minice_glass::glyph::HOME;
        }
        self.dir_glyph(d)
    }

    pub fn in_trash(&self) -> bool {
        self.listing.dir.starts_with(self.trash.home.join("files"))
    }

    // ---- selection ------------------------------------------------------------------------------------

    pub(crate) fn select_only(&mut self, idx: u32) {
        self.listing.selected.clear();
        self.listing.selected.insert(idx);
        self.listing.cursor = Some(idx);
        self.listing.anchor = Some(idx);
    }

    pub(crate) fn reveal_idx(&mut self, idx: u32) {
        self.reveal = (self.reveal.0 + 1, self.listing.position(idx));
    }

    /// Select `name` in the shown folder: now, or as soon as the listing has it.
    pub(crate) fn select_by_name(&mut self, name: String) -> Task<Message> {
        self.pending_select = vec![(name, false)];
        self.try_pending_select()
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
        self.refresh_info();
        match rename {
            Some(i) => self.start_rename(i),
            None => Task::none(),
        }
    }

    pub(crate) fn start_rename(&mut self, idx: u32) -> Task<Message> {
        let name = self.listing.entry(idx).name.to_string();
        let is_dir = self.listing.entry(idx).is_dir();
        let stem = ops::naming::split_ext(&name, is_dir).0.chars().count();
        self.renaming = Some((idx, name));
        self.reveal_idx(idx);
        Task::batch([operation::focus(RENAME_ID), operation::select_range(RENAME_ID, 0, stem)])
    }

    fn selected_or_cursor(&self) -> Vec<PathBuf> {
        let mut v = self.listing.selected_paths();
        if v.is_empty() {
            if let Some(c) = self.listing.cursor {
                v.push(self.listing.path_of(c));
            }
        }
        v
    }

    // ---- information panel ------------------------------------------------------------------------------

    /// What the panel describes: the one selected item, else the shown folder.
    pub fn info_target(&self) -> (PathBuf, crate::kind::Kind) {
        // the chooser's several files: the one clicked last
        if let Some(c) = self.listing.cursor.filter(|c| self.chooser.is_some() && self.listing.selected.contains(c)) {
            return (self.listing.path_of(c), self.listing.entry(c).kind);
        }
        if self.listing.selected.len() == 1 {
            let i = *self.listing.selected.iter().next().expect("one");
            return (self.listing.path_of(i), self.listing.entry(i).kind);
        }
        (self.listing.dir.clone(), crate::kind::Kind::Folder)
    }

    /// Load the panel's data for the current target on a worker (only when the panel is open and the target moved).
    pub(crate) fn refresh_info(&mut self) {
        if !self.info_open {
            return;
        }
        let (path, kind) = self.info_target();
        if self.info_for.as_ref() == Some(&path) {
            return;
        }
        self.info_for = Some(path.clone());
        spawn_io(&self.tx, move || crate::info::load(&path, kind), |i| Message::Info(Arc::new(i)));
    }

    /// Whether the panel is on screen: open, and the window wide enough for it.
    pub fn info_shown(&self) -> bool {
        self.info_open && (self.win_size.width == 0.0 || self.win_size.width >= crate::ui::INFO_MIN_WINDOW_W)
    }

    // ---- jobs -----------------------------------------------------------------------------------------

    pub(crate) fn start_job(&mut self, kind: JobKind) {
        self.next_job += 1;
        let job = jobs::spawn(self.next_job, kind, self.trash.clone(), sink(&self.tx, |e| Message::Job(Arc::new(e))));
        self.jobs.push(job);
    }

    /// The job the copy toast shows: the oldest copy, move or compress still running.
    pub fn toast_job(&self) -> Option<&Job> {
        self.jobs.iter().find(|j| j.kind != "other")
    }

    pub(crate) fn open_idx(&mut self, idx: u32) {
        let e = self.listing.entry(idx);
        let p = self.listing.path_of(idx);
        if e.is_dir() {
            self.open_dir(p, true);
        } else if self.chooser.is_none() {
            // the file chooser only picks files: it never opens or runs one
            spawn_io(&self.tx, move || crate::opener::activate(&p), Message::Opened);
        }
    }

    pub(crate) fn toast(&mut self, s: impl Into<String>) {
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
            if e.is_dir() {
                continue;
            }
            let Some(source) = thumbs::Source::for_file(&e.name, e.kind) else { continue };
            reqs.push(thumbs::Req { gen, key: idx, path: self.listing.path_of(idx), mtime: e.mtime, size: e.size, source });
        }
        self.pool.set_wanted(reqs);
        // keep memory bounded: drop thumbnails far from the view
        if self.thumbs.len() > 600 {
            let keep: HashSet<u32> = (lo..hi).map(|p| self.listing.order[p]).collect();
            self.thumbs.retain(|k, _| keep.contains(k));
        }
    }

    pub(crate) fn resort(&mut self) {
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

    /// Every sidebar place in its order, with the window y of its row's top (mirrors `view::sidebar`).
    pub fn sidebar_rows(&self) -> Vec<(f32, f32, &Place)> {
        crate::view::sidebar::rows(self)
    }

    fn sidebar_hit(&self, p: Point) -> Option<PathBuf> {
        if p.x > crate::ui::SIDEBAR_W {
            return None;
        }
        let trash_y = crate::view::sidebar::trash_y(self);
        if p.y >= trash_y && p.y < trash_y + 32.0 {
            return Some(self.trash_place.path.clone());
        }
        self.sidebar_rows().into_iter().find(|(y, h, _)| p.y >= *y && p.y < *y + *h).map(|(_, _, pl)| pl.path.clone()).filter(|p| !p.as_os_str().is_empty())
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
        if self.chooser.is_some() {
            if let Some(t) = self.chooser_gate(&msg) {
                self.chooser_after();
                self.refresh_info();
                return t;
            }
        }
        let t = self.update_inner(msg);
        // a right click elsewhere keeps iced's focus in the location field, but a menu means the user moved on
        if self.context.is_some() && self.location.is_some() {
            self.location = None;
        }
        self.chooser_after();
        // whatever changed the selection (clicks, keys, scripts, a finished job), the panel follows it
        self.refresh_info();
        t
    }

    fn update_inner(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::WindowId(id) => {
                self.window = id;
                // the chooser rises once its window is there
                self.motion.rise.set(1.0, Instant::now());
                if let Some(id) = id {
                    // our own Wayland objects on iced's connection: drag-out, drop-in, blur, shadow
                    let raw = window::run(id, |w| (Dnd::attach(w), WindowFx::attach(w).map(Arc::new))).map(|(d, f)| Message::WindowRaw(d, f));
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
                self.glass.attach(fx);
            }
            Message::WindowSized(size) => {
                if size != self.win_size {
                    let was_shown = self.info_shown();
                    self.win_size = size;
                    self.glass.resized(size);
                    if self.info_shown() != was_shown {
                        self.motion.info.snap(if self.info_shown() { 1.0 } else { 0.0 });
                        self.refresh_info();
                    }
                    if let Some(id) = self.window {
                        return window::is_maximized(id).map(Message::Maximized);
                    }
                }
            }
            Message::Maximized(m) => self.glass.set_maximized(m),
            Message::System(s) => {
                self.glass.set_system(*s);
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
                        if self.toast_job().is_none() {
                            self.motion.toast.set(0.0, Instant::now());
                        }
                        if let Some(s) = report.summary() {
                            self.toast(s);
                        }
                        // the disks' meters follow what the job wrote or freed
                        self.refresh_places();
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
                        Some(thumbs::Preview::Picture(img)) => {
                            // tiles are square: the picture fills its tile, cropped to the middle (a page: its top)
                            use crate::kind::Kind;
                            let top = matches!(self.listing.entries.get(d.key as usize).map(|e| e.kind), Some(Kind::Pdf | Kind::Document));
                            let (w, h, px) = crate::thumbs::crop_square(img.w, img.h, img.px, top);
                            let handle = iced::advanced::image::Handle::from_rgba(w, h, px);
                            self.thumbs.insert(d.key, Thumb { look: ThumbLook::Fill(handle), born: Instant::now() });
                        }
                        Some(thumbs::Preview::Icon { path, square }) => {
                            self.thumbs.insert(d.key, Thumb { look: ThumbLook::Icon(minice_glass::titlebar::TileIcon::from_path(path), square), born: Instant::now() });
                        }
                        None => {
                            self.thumb_none.insert(d.key);
                        }
                    }
                }
            }
            Message::Places(p) => {
                let (f, l) = Arc::try_unwrap(p).unwrap_or_else(|a| (*a).clone());
                self.favorites_by_path = f.iter().filter_map(|p| crate::ui::tiles::special_of(p.icon).map(|s| (p.path.clone(), s))).collect();
                self.places = f;
                self.mounted = l.iter().filter(|p| p.icon != PlaceIcon::Network).cloned().collect();
                self.devices = places::merge_devices(&self.mounted, &self.volumes);
                self.network = l.into_iter().filter(|p| p.icon == PlaceIcon::Network).collect();
                self.recompute_specials(0);
            }
            Message::Volumes(v) => self.set_volumes(Arc::try_unwrap(v).unwrap_or_else(|a| (*a).clone())),
            Message::OpenVolume(p) => return self.open_volume(*p),
            Message::Unlock(m) => return self.on_unlock(m),
            Message::VolumeOpened(r) => return self.volume_opened(r),
            Message::Info(i) => {
                if self.info_for.as_ref() == Some(&i.path) {
                    self.info = Some(i);
                }
            }
            Message::View(ev) => return self.on_view(ev),
            Message::Navigate(p) => {
                self.close_menus();
                if p != self.listing.dir {
                    self.open_dir(p, true);
                }
            }
            Message::Back => {
                if let Some(p) = self.tabs.cur_mut().back().map(Path::to_path_buf) {
                    self.open_dir(p, false);
                }
            }
            Message::Forward => {
                if let Some(p) = self.tabs.cur_mut().forward().map(Path::to_path_buf) {
                    self.open_dir(p, false);
                }
            }
            Message::Tab(i) => {
                if self.tabs.select(i) {
                    let d = self.tabs.cur().dir().to_path_buf();
                    self.open_dir(d, false);
                }
            }
            Message::CloseTab(i) => {
                let was = self.tabs.active;
                if self.tabs.close(i) && (i == was || self.tabs.cur().dir() != self.listing.dir) {
                    let d = self.tabs.cur().dir().to_path_buf();
                    self.open_dir(d, false);
                }
            }
            Message::Reveal(r) => return self.reveal(r),
            Message::NewTab => {
                self.tabs.open(ops::trash::home_dir());
                self.open_dir(ops::trash::home_dir(), false);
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
                    // "ascending" sizes and dates are biggest / newest first (model::compare)
                    self.sort.ascending = true;
                }
                self.resort();
            }
            Message::Search(s) => {
                self.search = s;
                self.listing.set_filter(&self.search);
            }
            Message::Location(m) => return self.on_location(m),
            Message::ToggleInfo => {
                self.info_open = !self.info_open;
                self.motion.info.set(if self.info_open { 1.0 } else { 0.0 }, Instant::now());
                self.refresh_info();
            }
            Message::Zoom(z) => self.zoom = z.clamp(0.0, 1.0),
            Message::Key(key, mods, text) => return self.on_key(key, mods, text),
            Message::Focus(f) => self.glass.active = f,
            Message::Win(a) => {
                if let Some(id) = self.window {
                    return minice_glass::window_action(id, a);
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
            Message::WindowMenu => {
                if let Some(id) = self.window {
                    return window::show_system_menu(id);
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
                }
                self.apply_all = false;
            }
            Message::ApplyAll(b) => self.apply_all = b,
            Message::ConfirmDelete(yes) => {
                self.confirm_empty = false;
                if let Some(paths) = self.confirm_delete.take() {
                    if yes {
                        self.start_job(JobKind::Delete(paths));
                    }
                }
            }
            Message::Opened(crate::opener::Outcome::Done(toast)) => self.toast(toast),
            Message::Opened(crate::opener::Outcome::Ask(q)) => self.launch_ask = Some(q),
            Message::LaunchReply(reply) => {
                if let Some(q) = self.launch_ask.take() {
                    if reply != crate::opener::Reply::Cancel {
                        spawn_io(&self.tx, move || q.answer(reply), Message::Toast);
                    }
                }
            }
            Message::CancelJob(id) => {
                if let Some(j) = self.jobs.iter().find(|j| j.id == id) {
                    j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                self.conflicts.retain(|c| c.job != id);
            }
            Message::PauseJob(id) => {
                if let Some(j) = self.jobs.iter().find(|j| j.id == id) {
                    let p = !j.pause.load(std::sync::atomic::Ordering::Relaxed);
                    j.pause.store(p, std::sync::atomic::Ordering::Relaxed);
                }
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
                    self.toast(trf("Couldn't rename: {error}", &[("error", &e.to_string())]));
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
                Err(e) => self.toast(trf("Couldn't create the folder: {error}", &[("error", &e.to_string())])),
            },
            Message::Menu(a) => {
                let target = self.context.take().map(|c| c.target);
                return self.menu_action_on(a, target);
            }
            Message::PlaceMenu(place, at) => self.context = Some(ContextMenu { at, target: MenuTarget::Place(place), opened: Instant::now() }),
            Message::TabMenu(i, at) => self.context = Some(ContextMenu { at, target: MenuTarget::Tab(i), opened: Instant::now() }),
            Message::Props(p, gen) => {
                if gen == self.props_gen {
                    self.props = Some(p);
                }
            }
            Message::CloseProps => {
                self.props = None;
                self.props_gen += 1;
            }
            Message::EmptyTrashAsk(paths) => {
                if !paths.is_empty() {
                    self.confirm_empty = true;
                    self.confirm_delete = Some(paths);
                }
            }
            Message::CloseMenus => self.close_menus(),
            Message::Tick => {
                if let Some((_, t)) = &self.toast {
                    if t.elapsed() > Duration::from_secs(6) {
                        self.toast = None;
                    }
                }
                // a copy shows its toast once it has run a moment (quick ones finish before it would flash)
                let show = self.toast_job().map(|j| j.started.elapsed() > Duration::from_millis(400)).unwrap_or(false);
                if show && self.motion.toast.target() < 1.0 {
                    self.motion.toast.set(1.0, Instant::now());
                }
            }
            Message::Anim => {}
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
                    let srcs: Vec<PathBuf> = uris.iter().filter_map(|u| uri::to_path(u)).collect();
                    let dst = self.listing.dir.clone();
                    if !srcs.is_empty() {
                        let job = paste_job(srcs, cut, dst, &mut self.clipboard, &mut self.cut_idx, self.dnd.as_ref().map(|d| d as &dyn SystemClipboard));
                        self.start_job(job);
                    }
                }
                None => return iced::clipboard::read().map(Message::Pasted),
            },
            Message::DropDecided(paths, dst, a) => {
                let how = if a == DropAction::Move { DropHow::Move } else { DropHow::Copy };
                if let Some(kind) = drop_job(&self.trash.home, paths, dst, how) {
                    self.start_job(kind);
                }
            }
            Message::Toast(s) => self.toast(s),
            Message::Script => return self.script_step(),
            Message::Chooser(m) => return self.chooser_msg(m),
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
                    self.toast(trf("Can't open this folder: {error}", &[("error", &error.to_string())]));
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

    pub(crate) fn on_view(&mut self, ev: ViewEvent) -> Task<Message> {
        let had_menu = self.context.is_some();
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
                let on_dir = pos.map(|p| self.listing.entry(self.listing.order[p]).is_dir()).unwrap_or(false);
                let target = if pos.is_some() { MenuTarget::Items { on_dir } } else { MenuTarget::Background };
                self.context = Some(ContextMenu { at, target, opened: Instant::now() });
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
                    (e.is_dir(), e.kind, e.name.to_string())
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

    pub(crate) fn close_menus(&mut self) {
        self.context = None;
    }

    fn drag_move(&mut self, p: Point) -> Task<Message> {
        let win = self.window_bounds();
        let Some(d) = &mut self.drag else { return Task::none() };
        d.pos = p;
        // leaving the window during an internal drag hands it to the compositor (drag-out to other apps)
        if !d.external && !win.contains(p) {
            if let Some(dnd) = &self.dnd {
                let uris: Vec<String> = d.paths.iter().map(|p| uri::from_path(p)).collect();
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
        iced::Rectangle { x: 0.0, y: 0.0, width: self.win_size.width, height: self.win_size.height }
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

    fn on_dnd(&mut self, ev: &DndEvent) -> Task<Message> {
        if trace_on() && !matches!(ev, DndEvent::Motion { .. }) {
            eprintln!("minice-files trace: dnd {ev:?}");
        }
        match ev {
            DndEvent::Enter { x, y } | DndEvent::Motion { x, y } => self.drop_hover = Some(Point::new(*x, *y)),
            DndEvent::Leave => self.drop_hover = None,
            DndEvent::Drop { x, y, uris, own, action, reply } => {
                self.drop_hover = None;
                let paths: Vec<PathBuf> = uris.iter().filter_map(|u| uri::to_path(u)).collect();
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
                    DropAction::Move => DropHow::Move,
                    DropAction::Copy => DropHow::Copy,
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

    pub(crate) fn menu_action(&mut self, a: MenuAction) -> Task<Message> {
        let sel = self.selected_or_cursor();
        let first_sel = self.listing.cursor.filter(|c| self.listing.selected.contains(c)).or_else(|| self.listing.selected.iter().next().copied());
        match a {
            MenuAction::Open => {
                if let Some(i) = first_sel {
                    self.open_idx(i);
                }
            }
            MenuAction::OpenWith => {
                if let Some(p) = sel.first().cloned() {
                    spawn_io(&self.tx, move || crate::opener::open_with(&p), Message::Toast);
                }
            }
            MenuAction::OpenInNewTab => {
                for p in sel.iter().filter(|p| p.is_dir()).take(8) {
                    self.tabs.open(p.clone());
                }
                let d = self.tabs.cur().dir().to_path_buf();
                if d != self.listing.dir {
                    self.open_dir(d, false);
                }
            }
            MenuAction::Terminal => {
                // a selected folder, else the shown one
                let dir = sel.iter().find(|p| p.is_dir()).cloned().unwrap_or_else(|| self.listing.dir.clone());
                spawn_io(&self.tx, move || crate::opener::open_terminal(&dir), Message::Toast);
            }
            MenuAction::Compress => {
                if !sel.is_empty() {
                    self.start_job(JobKind::Compress(sel));
                }
            }
            MenuAction::Rename => {
                if let Some(i) = first_sel {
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
                    let text: String = sel.iter().map(|p| uri::from_path(p) + "\r\n").collect();
                    self.clipboard = Some((sel, cut));
                    if let Some(d) = &self.dnd {
                        if let Some((paths, cut)) = &self.clipboard {
                            let uris: Vec<String> = paths.iter().map(|p| uri::from_path(p)).collect();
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
            MenuAction::Properties => {
                let target = if sel.is_empty() { crate::properties::Target::Paths(vec![self.listing.dir.clone()]) } else { crate::properties::Target::Paths(sel) };
                self.open_properties(target);
            }
            MenuAction::ViewGrid => self.mode = Mode::Grid,
            MenuAction::ViewList => self.mode = Mode::List,
            MenuAction::Sort(k) => {
                if self.sort.key != k {
                    return self.update(Message::SortBy(k));
                }
            }
            MenuAction::EmptyTrash => self.ask_empty_trash(),
            MenuAction::NewTab => return self.update(Message::NewTab),
            // tab and disk actions come with their target (menu_action_on)
            MenuAction::CloseTab | MenuAction::CloseOtherTabs | MenuAction::Unmount | MenuAction::Lock | MenuAction::Eject => {}
        }
        Task::none()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            event::listen_with(|e, status, _id| match e {
                Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, text, .. }) if status == event::Status::Ignored => Some(Message::Key(key, modifiers, text.map(|t| t.to_string()))),
                Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => Some(Message::DragMods(m)),
                Event::Window(window::Event::Focused) => Some(Message::Focus(true)),
                Event::Window(window::Event::Resized(size)) => Some(Message::WindowSized(size)),
                Event::Window(window::Event::Unfocused) => Some(Message::Focus(false)),
                _ => None,
            }),
            minice_glass::system::subscription().map(|s| Message::System(Box::new(s))),
        ];
        if self.drag.is_some() {
            subs.push(event::listen_with(|e, _s, _id| match e {
                Event::Mouse(mouse::Event::CursorMoved { position }) => Some(Message::DragMove(position)),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => Some(Message::DragEnd),
                _ => None,
            }));
        }
        if !self.jobs.is_empty() || self.toast.is_some() {
            subs.push(minice_glass::timer(100).map(|_| Message::Tick));
        }
        if self.animating(Instant::now()) {
            // the display's frames, only while something moves (a 60 a second timer judders on a 260 Hz screen)
            subs.push(minice_glass::frames().map(|_| Message::Anim));
        }
        if self.location.is_some() {
            // a click outside the location field unfocuses it (iced has no blur message): ask, and close it then
            subs.push(event::listen_with(|e, _s, _id| match e {
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => Some(Message::Location(crate::location::LocMsg::Probe)),
                _ => None,
            }));
            if self.chooser.is_none() {
                // the field captures Escape; the file chooser's own Escape listener asks the field first
                subs.push(event::listen_with(|e, _s, _id| match e {
                    Event::Keyboard(keyboard::Event::KeyPressed { key: keyboard::Key::Named(keyboard::key::Named::Escape), .. }) => Some(Message::Location(crate::location::LocMsg::Cancel)),
                    _ => None,
                }));
            }
        }
        if self.chooser.is_some() {
            subs.push(self.chooser_subscription());
        }
        Subscription::batch(subs)
    }

    /// Something in the window chrome is moving (panel, menu, toast sliding): the app then rebuilds the view every
    /// frame. A running copy is not such a thing: its toast's text follows the 100 ms `Tick`, and its bar's sheen
    /// redraws itself (`ui::progress`) without a rebuild.
    pub fn animating(&self, now: Instant) -> bool {
        let menu_opened = self.context.as_ref().map(|c| c.opened);
        chrome_moving(&self.motion, menu_opened, motion::reduced(), now)
    }

}

/// [`App::animating`] without the app: the info panel or the toast is sliding, or a menu is fading in.
fn chrome_moving(m: &Motion, menu_opened: Option<Instant>, reduced: bool, now: Instant) -> bool {
    if reduced {
        return false;
    }
    let menu = menu_opened.is_some_and(|t| now.saturating_duration_since(t) < crate::view::overlays::MENU_IN);
    m.info.running(now) || m.toast.running(now) || m.rise.running(now) || menu
}

pub(crate) fn trace_on() -> bool {
    static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *T.get_or_init(|| std::env::var_os("MINICE_FILES_TRACE").is_some())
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
    s.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).filter_map(|l| if l.starts_with('/') { Some(PathBuf::from(l)) } else { uri::to_path(l) }).collect()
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
    fn a_shown_copy_toast_does_not_rebuild_the_view_every_frame() {
        let t0 = Instant::now();
        let mut m = Motion::new(false);
        let t1 = t0 + Duration::from_secs(1);
        assert!(!chrome_moving(&m, None, false, t1));
        m.toast.set(1.0, t1);
        assert!(chrome_moving(&m, None, false, t1 + Duration::from_millis(100)), "the toast slides in");
        // shown: the copy may run for minutes, the frames stop
        assert!(!chrome_moving(&m, None, false, t1 + Duration::from_secs(1)));
        let t2 = t1 + Duration::from_secs(5);
        assert!(chrome_moving(&m, Some(t2), false, t2 + Duration::from_millis(50)), "a menu fades in");
        assert!(!chrome_moving(&m, Some(t2), true, t2 + Duration::from_millis(50)), "nothing moves with reduced motion");
    }

    #[test]
    fn the_chooser_rises_once_its_window_is_there() {
        let mut m = Motion::new(true);
        let t0 = Instant::now() + Duration::from_secs(1);
        assert_eq!(m.risen(false, t0), 0.0, "drawn low and small until the window exists");
        assert_eq!(m.risen(true, t0), 1.0, "reduced motion: in place at once");
        assert!(!chrome_moving(&m, None, false, t0));
        m.rise.set(1.0, t0);
        assert!(chrome_moving(&m, None, false, t0 + Duration::from_millis(150)), "frames while it rises");
        assert!(!chrome_moving(&m, None, true, t0 + Duration::from_millis(150)), "none with reduced motion");
        assert_eq!(m.risen(false, t0 + Duration::from_millis(minice_glass::rise::RISE_MS)), 1.0);
        assert!(!chrome_moving(&m, None, false, t0 + Duration::from_millis(minice_glass::rise::RISE_MS + 10)));
        assert_eq!(Motion::new(false).risen(false, t0), 1.0, "Files' own window does not rise");
    }

    #[test]
    fn uris() {
        assert_eq!(parse_uri_list("# comment\r\nfile:///a/b\r\n/c/d\n"), vec![PathBuf::from("/a/b"), PathBuf::from("/c/d")]);
        assert_eq!(crate::script::split_quoted("drop \"/a b\" /c"), vec!["drop", "/a b", "/c"]);
    }
}
