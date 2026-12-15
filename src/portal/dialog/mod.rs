//! The file chooser dialog (handoff v8 `apps/README.md` §6): Files' own window in a chooser mode. The engine (lister,
//! model, thumbnails, watcher, places), the sidebar, the crumbs and search, the file view and the preview are Files';
//! this module adds what a chooser is: the variant the request asks for, which items it can take, the footer (name
//! field + type list, chips, target folder), the Replace sheet, and the answer.
//!
//! `ChooserUi` is the state, the free functions are the rules (tested below), `update.rs` wires them into `App`,
//! `view.rs` draws the dialog.
pub mod update;
pub mod view;

use crate::lang::{tr, trn};
use super::request::{ChooserRequest, Filter, Mode};
use super::response::{ChooserResult, Chosen};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The answer, set once by the dialog and read by `--chooser-ui` after the window closed.
pub static ANSWER: OnceLock<ChooserResult> = OnceLock::new();

/// The dialog's size (§6).
pub const W: f32 = 940.0;
pub const H: f32 = 600.0;

/// The screens of §6.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    /// SaveFile: name field and type list; Replace sheet over an existing file.
    Save,
    /// OpenFile: preview, filter list.
    Open,
    /// OpenFile + multiple: check boxes, chips, "Open N".
    OpenMany,
    /// OpenFile + directory: files dimmed, the target path.
    Folder,
    /// SaveFiles: a folder for several files.
    SaveMany,
}

pub fn variant(mode: &Mode) -> Variant {
    match mode {
        Mode::Save { .. } => Variant::Save,
        Mode::Open { directory: true, .. } => Variant::Folder,
        Mode::Open { multiple: true, .. } => Variant::OpenMany,
        Mode::Open { .. } => Variant::Open,
        Mode::SaveFiles { .. } => Variant::SaveMany,
    }
}

impl Variant {
    /// Picks folders (files are shown dimmed).
    pub fn picks_folder(self) -> bool {
        matches!(self, Variant::Folder | Variant::SaveMany)
    }
    pub fn has_preview(self) -> bool {
        matches!(self, Variant::Open | Variant::OpenMany)
    }
    /// "New folder" in the toolbar.
    pub fn can_create(self) -> bool {
        matches!(self, Variant::Save | Variant::Folder | Variant::SaveMany)
    }
    /// The type list in the footer.
    pub fn has_types(self) -> bool {
        matches!(self, Variant::Save | Variant::Open | Variant::OpenMany)
    }
}

/// Whether the request can take this item: folders always (they are opened), files when the variant picks files and
/// the filter that is on lets them through (by name, or by the MIME type their name gives).
pub fn allowed(v: Variant, filter: Option<&Filter>, name: &str, is_dir: bool) -> bool {
    if is_dir {
        return true;
    }
    if v.picks_folder() {
        return false;
    }
    if v == Variant::Save {
        // existing files stay clickable in Save: a click copies the name
        return true;
    }
    filter.is_none_or(|f| f.matches(name, crate::thumbnailers::mime_for(name)))
}

/// Where the stem of a file name ends (the extension stays when the stem is typed over): at the last dot, like the
/// mockup; a leading dot (".bashrc") is not an extension.
pub fn stem_end(name: &str) -> usize {
    match name.rfind('.') {
        Some(i) if i > 0 => i,
        _ => name.len(),
    }
}

/// Mnemonic underscores of a GTK/Qt label ("_Save" -> "Save", "__" -> "_").
pub fn strip_mnemonic(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '_' {
            if it.peek() == Some(&'_') {
                out.push('_');
                it.next();
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// What the selection is, as the footer and the accept button need it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selection {
    pub files: Vec<PathBuf>,
    /// the one selected folder, when exactly one item (a folder) is selected
    pub folder: Option<PathBuf>,
}

/// The accept button's text and whether it is off (§6 table; `accept_label` from the request wins, except where the
/// button opens a folder or counts files). `dir` is the folder shown: in the Recent place there is none to save into,
/// so only a selected folder can be taken there.
pub fn accept_label(req: &ChooserRequest, v: Variant, dir: &Path, sel: &Selection, name: &str) -> (String, bool) {
    let custom = req.accept_label.as_deref().map(strip_mnemonic).filter(|l| !l.is_empty());
    let no_folder = crate::recent::is_dir(dir) && sel.folder.is_none();
    match v {
        Variant::OpenMany => {
            let n = sel.files.len();
            (if n > 0 { format!("{} {n}", custom.unwrap_or_else(|| tr("Open").into())) } else { custom.unwrap_or_else(|| tr("Open").into()) }, n == 0)
        }
        Variant::Save if sel.folder.is_some() => (tr("Open").into(), false),
        Variant::Save => (custom.unwrap_or_else(|| tr("Save").into()), name.trim().is_empty() || no_folder),
        Variant::Open if sel.folder.is_some() => (tr("Open").into(), false),
        Variant::Open => (custom.unwrap_or_else(|| tr("Open").into()), sel.files.is_empty()),
        Variant::Folder => (custom.unwrap_or_else(|| tr("Select").into()), no_folder),
        Variant::SaveMany => (custom.unwrap_or_else(|| tr("Save here").into()), no_folder),
    }
}

/// What the accept button (or Enter) does.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Nothing,
    /// open this folder instead of accepting
    Navigate(PathBuf),
    /// Save over an existing file: ask first
    AskReplace(PathBuf),
    Finish(ChooserResult),
}

/// The rules of the accept button (§6: "The accept button opens a selected folder instead of accepting").
/// `kind_of` says what is at a path: `Some(true)` a folder, `Some(false)` something else, `None` nothing (injected
/// for tests). `dir` is the folder shown; the Recent place is none (nothing is saved or chosen "in" it).
pub fn accept(v: Variant, dir: &Path, sel: &Selection, name: &str, kind_of: impl Fn(&Path) -> Option<bool>) -> Action {
    let chosen = |paths: Vec<PathBuf>| Action::Finish(ChooserResult::Chosen(Chosen { paths, ..Default::default() }));
    let virtual_dir = crate::recent::is_dir(dir);
    match v {
        Variant::Save => {
            if let Some(f) = &sel.folder {
                return Action::Navigate(f.clone());
            }
            if virtual_dir {
                return Action::Nothing;
            }
            let name = name.trim();
            if name.is_empty() || name.contains('/') || name == "." || name == ".." {
                return Action::Nothing;
            }
            let target = dir.join(name);
            match kind_of(&target) {
                Some(true) => Action::Navigate(target),
                Some(false) => Action::AskReplace(target),
                None => chosen(vec![target]),
            }
        }
        Variant::Open => match (&sel.folder, sel.files.first()) {
            (Some(f), _) => Action::Navigate(f.clone()),
            (None, Some(f)) => chosen(vec![f.clone()]),
            _ => Action::Nothing,
        },
        Variant::OpenMany => {
            if sel.files.is_empty() {
                return Action::Nothing;
            }
            chosen(sel.files.clone())
        }
        Variant::Folder | Variant::SaveMany => match &sel.folder {
            Some(f) => chosen(vec![f.clone()]),
            None if virtual_dir => Action::Nothing,
            None => chosen(vec![dir.to_path_buf()]),
        },
    }
}

/// A path for the footer: `~/Projects/astra`.
pub fn tilde(p: &Path, home: &Path) -> String {
    crate::info::tilde(p, home)
}

/// The app that asked: its name and icon, from its `.desktop` file (the request's app id), for the header.
#[derive(Clone, Debug, Default)]
pub struct Asker {
    pub name: String,
    pub icon: Option<PathBuf>,
}

/// Read the asking app's launcher: `<app_id>.desktop` in the data dirs (blocking, small).
pub fn asker(app_id: &str) -> Asker {
    if app_id.is_empty() {
        return Asker::default();
    }
    let locale = minice_glass::desktop_entry::messages_locale();
    for dir in minice_glass::icons::data_dirs() {
        let p = dir.join("applications").join(format!("{app_id}.desktop"));
        if let Ok(text) = std::fs::read_to_string(&p) {
            let name = minice_glass::desktop_entry::name(&text, locale.as_deref()).unwrap_or_else(|| app_id.to_string());
            let theme = minice_glass::icons::current_theme();
            let icon = minice_glass::desktop_entry::icon(&text).and_then(|i| if i.starts_with('/') { Some(PathBuf::from(i)) } else { minice_glass::icons::find_icon(&i, theme.as_deref(), 26, &minice_glass::icons::data_dirs()) });
            return Asker { name, icon };
        }
    }
    // no launcher: the last part of a reverse-DNS id ("org.telegram.desktop" -> "telegram")
    let name = app_id.rsplit('.').find(|s| !s.is_empty() && *s != "desktop").unwrap_or(app_id).to_string();
    Asker { name, icon: None }
}

/// The chooser's own state, next to Files' (`App::chooser`).
pub struct ChooserUi {
    pub req: ChooserRequest,
    pub variant: Variant,
    pub asker: Asker,
    /// Save: the name field; `name_touched` ends the pre-selected stem
    pub name: String,
    pub name_touched: bool,
    pub filter: Option<usize>,
    /// the value of each request choice, in order
    pub choices: Vec<String>,
    /// the Replace sheet: the file it asks about
    pub replace: Option<PathBuf>,
    /// items the request cannot take, for (listing generation, entry count, filter)
    pub disabled: HashSet<u32>,
    pub disabled_key: (u64, usize, Option<usize>),
    /// folders' item counts for the list, for one listing generation
    pub counts: HashMap<u32, u32>,
    pub counts_gen: u64,
    /// a folder this dialog created and is naming: removed again if the naming is cancelled while it is empty
    pub created: Option<PathBuf>,
}

impl ChooserUi {
    pub fn new(req: ChooserRequest) -> ChooserUi {
        let variant = variant(&req.mode);
        let name = match &req.mode {
            Mode::Save { name, .. } => name.clone(),
            _ => String::new(),
        };
        let choices = req.choices.iter().map(|c| c.selected.clone()).collect();
        let asker = asker(&req.app_id);
        ChooserUi {
            filter: req.current_filter,
            variant,
            asker,
            name,
            name_touched: false,
            choices,
            replace: None,
            disabled: HashSet::new(),
            disabled_key: (u64::MAX, 0, None),
            counts: HashMap::new(),
            counts_gen: u64::MAX,
            created: None,
            req,
        }
    }

    /// The window title: the request's, else the variant's.
    pub fn title(&self) -> String {
        if !self.req.title.is_empty() {
            return self.req.title.clone();
        }
        match self.variant {
            Variant::Save => tr("Save File").into(),
            Variant::Open => tr("Open File").into(),
            Variant::OpenMany => tr("Open Files").into(),
            Variant::Folder => tr("Select Folder").into(),
            Variant::SaveMany => match &self.req.mode {
                Mode::SaveFiles { files } => trn("Save {n} File|Save {n} Files", files.len() as u64),
                _ => tr("Save Files").into(),
            },
        }
    }

    /// The finished answer with the footer's choices and filter.
    pub fn finish(&self, r: ChooserResult) -> ChooserResult {
        match r {
            ChooserResult::Chosen(mut c) => {
                c.choices = self.req.choices.iter().zip(&self.choices).map(|(c, v)| (c.id.clone(), v.clone())).collect();
                c.filter = self.filter;
                ChooserResult::Chosen(c)
            }
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::portal::request::{parse, tests::opts, Method, Options, Pattern};
    use zbus::zvariant::Value;

    fn req(m: Method, o: Vec<(&str, Value<'static>)>) -> ChooserRequest {
        parse(m, "", "", "", &opts(o), None, Path::new("/home/u"), |_| true)
    }

    #[test]
    fn variants_follow_the_request() {
        assert_eq!(variant(&req(Method::SaveFile, vec![]).mode), Variant::Save);
        assert_eq!(variant(&req(Method::OpenFile, vec![]).mode), Variant::Open);
        assert_eq!(variant(&req(Method::OpenFile, vec![("multiple", Value::from(true))]).mode), Variant::OpenMany);
        assert_eq!(variant(&req(Method::OpenFile, vec![("directory", Value::from(true)), ("multiple", Value::from(true))]).mode), Variant::Folder);
        assert_eq!(variant(&req(Method::SaveFiles, vec![]).mode), Variant::SaveMany);
    }

    #[test]
    fn what_each_variant_can_take() {
        let images = Filter { name: "Images".into(), patterns: vec![Pattern::Mime("image/*".into())] };
        assert!(allowed(Variant::Open, Some(&images), "a.jpg", false));
        assert!(!allowed(Variant::Open, Some(&images), "logo-sketch.md", false), "other types under a filter are inert");
        assert!(allowed(Variant::Open, Some(&images), "Screenshots", true), "folders always open");
        assert!(!allowed(Variant::Folder, None, "a.jpg", false), "files when choosing a folder");
        assert!(!allowed(Variant::SaveMany, None, "a.jpg", false));
        assert!(allowed(Variant::Save, Some(&images), "notes.txt", false), "Save: a click copies the name");
        assert!(allowed(Variant::OpenMany, None, "x", false));
    }

    #[test]
    fn stems_and_mnemonics() {
        assert_eq!(stem_end("wallpaper-ember-2560x1440.jpg"), 25);
        assert_eq!(stem_end("archive.tar.gz"), 11);
        assert_eq!(stem_end(".bashrc"), 7);
        assert_eq!(stem_end("README"), 6);
        assert_eq!(strip_mnemonic("_Save"), "Save");
        assert_eq!(strip_mnemonic("Save __as"), "Save _as");
    }

    #[test]
    fn accept_labels() {
        let none = Selection::default();
        let open = req(Method::OpenFile, vec![]);
        assert_eq!(accept_label(&open, Variant::Open, Path::new("/d"), &none, ""), ("Open".into(), true));
        let one = Selection { files: vec!["/a".into()], folder: None };
        assert_eq!(accept_label(&open, Variant::Open, Path::new("/d"), &one, ""), ("Open".into(), false));
        let three = Selection { files: vec!["/a".into(), "/b".into(), "/c".into()], folder: None };
        assert_eq!(accept_label(&open, Variant::OpenMany, Path::new("/d"), &three, ""), ("Open 3".into(), false));
        let save = req(Method::SaveFile, vec![("accept_label", Value::from("_Export"))]);
        assert_eq!(accept_label(&save, Variant::Save, Path::new("/d"), &none, "x.png"), ("Export".into(), false));
        assert_eq!(accept_label(&save, Variant::Save, Path::new("/d"), &none, "  "), ("Export".into(), true));
        let folder = Selection { files: vec![], folder: Some("/d".into()) };
        assert_eq!(accept_label(&save, Variant::Save, Path::new("/d"), &folder, "x"), ("Open".into(), false), "a selected folder opens");
        assert_eq!(accept_label(&open, Variant::Folder, Path::new("/d"), &none, ""), ("Select".into(), false));
        assert_eq!(accept_label(&open, Variant::SaveMany, Path::new("/d"), &none, ""), ("Save here".into(), false));
        // the Recent place: nothing to save into unless a folder is selected
        let recent = crate::recent::dir();
        assert_eq!(accept_label(&save, Variant::Save, &recent, &none, "x.png"), ("Export".into(), true));
        assert_eq!(accept_label(&save, Variant::Save, &recent, &folder, "x.png"), ("Open".into(), false));
        assert_eq!(accept_label(&open, Variant::Folder, &recent, &none, ""), ("Select".into(), true));
        assert_eq!(accept_label(&open, Variant::SaveMany, &recent, &folder, ""), ("Save here".into(), false));
        assert_eq!(accept_label(&open, Variant::Open, &recent, &one, ""), ("Open".into(), false));
    }

    #[test]
    fn accept_rules() {
        let dir = Path::new("/home/u/Downloads");
        let nothing = |_: &Path| None;
        let none = Selection::default();
        let fin = |p: &str| Action::Finish(ChooserResult::Chosen(Chosen { paths: vec![PathBuf::from(p)], ..Default::default() }));
        assert_eq!(accept(Variant::Save, dir, &none, "a.jpg", nothing), fin("/home/u/Downloads/a.jpg"));
        assert_eq!(accept(Variant::Save, dir, &none, "a.jpg", |_| Some(false)), Action::AskReplace(dir.join("a.jpg")), "an existing file asks first");
        assert_eq!(accept(Variant::Save, dir, &none, "Sub", |_| Some(true)), Action::Navigate(dir.join("Sub")), "a typed folder name opens it");
        assert_eq!(accept(Variant::Save, dir, &none, "a/b", nothing), Action::Nothing, "no paths in a name");
        assert_eq!(accept(Variant::Save, dir, &none, " ", nothing), Action::Nothing);
        let folder = Selection { files: vec![], folder: Some(dir.join("Sub")) };
        assert_eq!(accept(Variant::Save, dir, &folder, "a.jpg", nothing), Action::Navigate(dir.join("Sub")));
        assert_eq!(accept(Variant::Open, dir, &folder, "", nothing), Action::Navigate(dir.join("Sub")));
        assert_eq!(accept(Variant::Folder, dir, &folder, "", nothing), fin("/home/u/Downloads/Sub"), "Folder: the selected sub-folder");
        assert_eq!(accept(Variant::Folder, dir, &none, "", nothing), fin("/home/u/Downloads"), "else the current one");
        assert_eq!(accept(Variant::SaveMany, dir, &none, "", nothing), fin("/home/u/Downloads"));
        assert_eq!(accept(Variant::OpenMany, dir, &none, "", nothing), Action::Nothing);
        let two = Selection { files: vec![dir.join("a"), dir.join("b")], folder: None };
        assert_eq!(accept(Variant::OpenMany, dir, &two, "", nothing), Action::Finish(ChooserResult::Chosen(Chosen { paths: two.files.clone(), ..Default::default() })));
        // the Recent place is not a folder: a file or a selected folder is taken, never "recent:///name"
        let recent = crate::recent::dir();
        assert_eq!(accept(Variant::Save, &recent, &none, "a.jpg", nothing), Action::Nothing);
        assert_eq!(accept(Variant::Save, &recent, &folder, "a.jpg", nothing), Action::Navigate(dir.join("Sub")));
        assert_eq!(accept(Variant::Folder, &recent, &none, "", nothing), Action::Nothing);
        assert_eq!(accept(Variant::SaveMany, &recent, &folder, "", nothing), fin("/home/u/Downloads/Sub"));
        let one = Selection { files: vec![dir.join("a")], folder: None };
        assert_eq!(accept(Variant::Open, &recent, &one, "", nothing), fin("/home/u/Downloads/a"));
    }

    #[test]
    fn the_answer_carries_choices_and_filter() {
        let enc = ("enc".to_string(), "Encoding".to_string(), vec![("utf8".to_string(), "UTF-8".to_string()), ("l1".to_string(), "L1".to_string())], "utf8".to_string());
        let mut ui = ChooserUi::new(req(Method::OpenFile, vec![("choices", Value::from(vec![enc])), ("filters", Value::from(vec![("T".to_string(), vec![(0u32, "*.t".to_string())])]))]));
        ui.choices[0] = "l1".into();
        let r = ui.finish(ChooserResult::Chosen(Chosen { paths: vec!["/a".into()], ..Default::default() }));
        assert_eq!(r, ChooserResult::Chosen(Chosen { paths: vec!["/a".into()], choices: vec![("enc".into(), "l1".into())], filter: None }));
        assert_eq!(ui.finish(ChooserResult::Cancelled), ChooserResult::Cancelled);
        let _ = Options::new();
    }

    #[test]
    fn titles() {
        let files = Value::from(vec![b"a\0".to_vec(), b"b\0".to_vec()]);
        assert_eq!(ChooserUi::new(req(Method::SaveFiles, vec![("files", files)])).title(), "Save 2 Files");
        assert_eq!(ChooserUi::new(req(Method::OpenFile, vec![("directory", Value::from(true))])).title(), "Select Folder");
    }
}
