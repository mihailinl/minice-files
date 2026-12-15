//! The location bar's text mode: a click on the capsule (not on a crumb), Ctrl+L or F6 turn the crumbs into a field
//! holding the folder's path (`~/…` under home), all of it selected. Enter goes there: a folder opens, a file opens
//! its folder with the file selected, anything else stays in the field with a short red hint. Escape, or a click
//! outside the field, brings the crumbs back without going anywhere. Tab completes a folder name.
//!
//! What the text means is decided by pure functions ([`parse`], [`resolve`], [`complete`]) that get the filesystem as
//! a closure; the app asks the real one on an io thread (a dead network mount must not freeze the window).
use crate::lang::tr;
use crate::app::{spawn_io, App, Message};
use iced::keyboard::{key::Named, Key, Modifiers};
use iced::widget::operation;
use iced::Task;
use std::io;
use std::path::{Component, Path, PathBuf};

/// The field's widget id (focus, select all, cursor to the end).
pub const LOCATION_ID: &str = "location";

/// The field while it is open.
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    pub text: String,
    /// why the last Enter went nowhere (cleared by typing)
    pub error: Option<Problem>,
}

/// Where typed text leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Dir(PathBuf),
    /// a file: its folder opens with it selected
    File { dir: PathBuf, name: String },
}

/// Why typed text leads nowhere; [`Problem::hint`] is what the field shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    Empty,
    /// a URI that is not a local `file://` one
    NotLocal,
    Missing,
    /// a path with a trailing `/` that names a file
    NotAFolder,
    NoAccess,
}

impl Problem {
    pub fn hint(self) -> &'static str {
        match self {
            Problem::Empty => tr("Type a path"),
            Problem::NotLocal => tr("Not a local path"),
            Problem::Missing => tr("Not found"),
            Problem::NotAFolder => tr("Not a folder"),
            Problem::NoAccess => tr("No access"),
        }
    }
}

/// The location bar's messages.
#[derive(Debug, Clone)]
pub enum LocMsg {
    /// open the field (a click on the capsule, Ctrl+L, F6)
    Open,
    Input(String),
    /// Enter
    Submit,
    /// the io thread's answer for this text
    Resolved(String, Result<Target, Problem>),
    /// Escape or a click elsewhere: back to the crumbs
    Cancel,
    /// a mouse button went down somewhere while the field is open: is the field still focused?
    Probe,
    Focused(bool),
    /// Tab
    Complete,
    /// the io thread's completion of this text
    Completed(String, String),
}

/// The text the field opens with: the folder's path, `~` for home and `~/…` under it (as the info panel shows it).
pub fn display(dir: &Path, home: &Path) -> String {
    if crate::recent::is_dir(dir) {
        return dir.to_string_lossy().into_owned();
    }
    crate::info::tilde(dir, home)
}

/// Typed text as an absolute, lexically clean path (`.` and `..` folded, as a path bar does), and whether it ended
/// with `/` (then it must be a folder). `~` and `~/…` are home; a relative path is taken from `cwd`; a `file://`
/// URI is percent-decoded; surrounding blanks and one pair of matching quotes (a path pasted from a terminal) go.
/// Environment variables are not expanded.
pub fn parse(input: &str, cwd: &Path, home: &Path) -> Result<(PathBuf, bool), Problem> {
    let mut s = input.trim();
    for q in ['\'', '"'] {
        if s.len() >= 2 && s.starts_with(q) && s.ends_with(q) {
            s = &s[1..s.len() - 1];
            break;
        }
    }
    if s.is_empty() {
        return Err(Problem::Empty);
    }
    if crate::recent::is_dir(Path::new(s)) || s == "recent:/" {
        return Ok((crate::recent::dir(), true));
    }
    let raw: PathBuf = if s.starts_with("file:") {
        crate::uri::to_path(s).ok_or(Problem::NotLocal)?
    } else if s.contains("://") {
        return Err(Problem::NotLocal);
    } else if s == "~" {
        home.to_path_buf()
    } else if let Some(rest) = s.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(s)
    };
    let dir_only = raw.as_os_str().as_encoded_bytes().ends_with(b"/") && raw != Path::new("/");
    let abs = if raw.is_absolute() { raw } else { cwd.join(raw) };
    Ok((clean(&abs), dir_only))
}

/// `.` and `..` folded without asking the filesystem (`/..` stays `/`).
fn clean(p: &Path) -> PathBuf {
    let mut out = PathBuf::from("/");
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(n) => out.push(n),
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    out
}

/// Where typed text leads. `is_dir` asks the filesystem (following links): a folder, a file, or why not.
pub fn resolve(input: &str, cwd: &Path, home: &Path, is_dir: impl Fn(&Path) -> io::Result<bool>) -> Result<Target, Problem> {
    let (path, dir_only) = parse(input, cwd, home)?;
    if crate::recent::is_dir(&path) {
        return Ok(Target::Dir(path));
    }
    match is_dir(&path) {
        Ok(true) => Ok(Target::Dir(path)),
        Ok(false) if dir_only => Err(Problem::NotAFolder),
        Ok(false) => match (path.parent(), path.file_name()) {
            (Some(dir), Some(name)) => Ok(Target::File { dir: dir.to_path_buf(), name: name.to_string_lossy().into_owned() }),
            _ => Err(Problem::Missing),
        },
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Err(Problem::NoAccess),
        Err(_) => Err(Problem::Missing),
    }
}

/// Tab: the text with its last part completed to the folder names that start with it (as far as they agree; a
/// single match gets its `/`). `dirs` lists a folder's subfolder names. The typed part before the last `/` is kept
/// as typed (`~/Ga` -> `~/Games/`). Hidden folders only for a part that starts with a dot. `None`: nothing to add.
pub fn complete(text: &str, cwd: &Path, home: &Path, dirs: impl Fn(&Path) -> Vec<String>) -> Option<String> {
    if text.contains("://") || text == "~" {
        return (text == "~").then(|| "~/".to_string());
    }
    let (head, part) = match text.rfind('/') {
        Some(i) => text.split_at(i + 1),
        None => ("", text),
    };
    let dir = if head.is_empty() { cwd.to_path_buf() } else { parse(head, cwd, home).ok()?.0 };
    let all: Vec<String> = dirs(&dir).into_iter().filter(|n| part.starts_with('.') || !n.starts_with('.')).collect();
    // as typed first; when no name starts so, any case (`~/pic` -> `~/Pictures/`)
    let lower = part.to_lowercase();
    let mut names: Vec<&String> = all.iter().filter(|n| n.starts_with(part)).collect();
    if names.is_empty() {
        names = all.iter().filter(|n| n.to_lowercase().starts_with(&lower)).collect();
    }
    let first = names.first()?;
    let common = names.iter().skip(1).fold(first.as_str(), |acc, n| {
        let same = acc.char_indices().zip(n.chars()).take_while(|((_, a), b)| a.to_lowercase().eq(b.to_lowercase())).last().map_or(0, |((i, a), _)| i + a.len_utf8());
        &acc[..same]
    });
    // never shorter than what was typed (two names that differ only in case)
    let common = if common.chars().count() < part.chars().count() { part } else { common };
    let mut out = format!("{head}{common}");
    if names.len() == 1 {
        out.push('/');
    }
    (out != text).then_some(out)
}

/// A key the open field let through (Files' key handler sees only those): Escape closes it, Tab completes, F6 or
/// Ctrl+L select the text again. Everything else is nobody's: never the file view's (arrows, Delete, F2, Enter...).
pub fn key_while_editing(key: &Key, mods: Modifiers) -> Option<LocMsg> {
    let plain = !mods.control() && !mods.alt() && !mods.shift();
    match key.as_ref() {
        Key::Named(Named::Escape) => Some(LocMsg::Cancel),
        Key::Named(Named::Tab) if plain => Some(LocMsg::Complete),
        Key::Named(Named::F6) => Some(LocMsg::Open),
        Key::Character(c) if mods.control() && c.eq_ignore_ascii_case("l") => Some(LocMsg::Open),
        _ => None,
    }
}

/// The real filesystem for [`resolve`].
fn fs_is_dir(p: &Path) -> io::Result<bool> {
    std::fs::metadata(p).map(|m| m.is_dir())
}

/// The real filesystem for [`complete`]: subfolders (links to folders too), sorted.
fn fs_dirs(p: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(p) else { return Vec::new() };
    let mut v: Vec<String> = rd.take(100_000).flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) || (e.file_type().is_ok_and(|t| t.is_symlink()) && e.path().is_dir())).filter_map(|e| e.file_name().into_string().ok()).collect();
    v.sort();
    v
}

impl App {
    /// The folder relative paths are taken from (home in the virtual Recent place).
    fn location_cwd(&self) -> PathBuf {
        if crate::recent::is_dir(&self.listing.dir) {
            crate::ops::trash::home_dir()
        } else {
            self.listing.dir.clone()
        }
    }

    pub(crate) fn on_location(&mut self, m: LocMsg) -> Task<Message> {
        let home = crate::ops::trash::home_dir();
        match m {
            LocMsg::Open => {
                self.close_menus();
                // open already (Ctrl+L again): the typed text stays, all of it selected
                if self.location.is_none() {
                    self.location = Some(Edit { text: display(&self.listing.dir, &home), error: None });
                }
                return Task::batch([operation::focus(LOCATION_ID), operation::select_all(LOCATION_ID)]);
            }
            LocMsg::Input(s) => {
                if let Some(e) = self.location.as_mut() {
                    e.text = s;
                    e.error = None;
                }
            }
            LocMsg::Submit => {
                let Some(e) = &self.location else { return Task::none() };
                let (text, cwd) = (e.text.clone(), self.location_cwd());
                spawn_io(&self.tx, move || { let r = resolve(&text, &cwd, &home, fs_is_dir); (text, r) }, |(t, r)| Message::Location(LocMsg::Resolved(t, r)));
            }
            LocMsg::Resolved(text, r) => {
                // typed on meanwhile: that text is not what was asked
                if self.location.as_ref().is_none_or(|e| e.text != text) {
                    return Task::none();
                }
                return self.location_go(r);
            }
            LocMsg::Cancel => return self.location_close(),
            LocMsg::Probe => {
                if self.location.is_some() {
                    return operation::is_focused(LOCATION_ID).map(|f| Message::Location(LocMsg::Focused(f)));
                }
            }
            LocMsg::Focused(f) => {
                if !f && self.location.is_some() {
                    return self.location_close();
                }
            }
            LocMsg::Complete => {
                let Some(e) = &self.location else { return Task::none() };
                let (text, cwd) = (e.text.clone(), self.location_cwd());
                spawn_io(&self.tx, move || { let c = complete(&text, &cwd, &home, fs_dirs); (text, c) }, |(t, c)| match c {
                    Some(c) => Message::Location(LocMsg::Completed(t, c)),
                    None => Message::Location(LocMsg::Focused(true)),
                });
            }
            LocMsg::Completed(before, after) => {
                if let Some(e) = self.location.as_mut().filter(|e| e.text == before) {
                    e.text = after;
                    e.error = None;
                    return operation::move_cursor_to_end(LOCATION_ID);
                }
            }
        }
        Task::none()
    }

    /// Enter's answer: go there, or show why not.
    fn location_go(&mut self, r: Result<Target, Problem>) -> Task<Message> {
        match r {
            Err(p) => {
                if let Some(e) = self.location.as_mut() {
                    e.error = Some(p);
                }
                Task::none()
            }
            Ok(Target::Dir(d)) => {
                let close = self.location_close();
                if d != self.listing.dir {
                    self.open_dir(d, true);
                }
                close
            }
            Ok(Target::File { dir, name }) => {
                let close = self.location_close();
                if dir != self.listing.dir {
                    self.open_dir(dir, true);
                }
                if let Some(ui) = self.chooser.as_mut() {
                    // the file chooser's Save takes the name, as a click on the file does
                    if ui.variant == crate::portal::dialog::Variant::Save {
                        ui.name = name.clone();
                        ui.name_touched = true;
                    }
                }
                Task::batch([close, self.select_by_name(name)])
            }
        }
    }

    /// Back to the crumbs. The file chooser's name field gets the keyboard back (Save).
    fn location_close(&mut self) -> Task<Message> {
        if self.location.take().is_none() {
            return Task::none();
        }
        match &self.chooser {
            Some(ui) if ui.variant == crate::portal::dialog::Variant::Save => {
                let id = crate::portal::dialog::update::NAME_ID;
                Task::batch([operation::focus(id), operation::move_cursor_to_end(id)])
            }
            _ => Task::none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    const HOME: &str = "/home/u";
    const CWD: &str = "/home/u/Games";

    fn parse_ok(s: &str) -> (PathBuf, bool) {
        parse(s, Path::new(CWD), Path::new(HOME)).unwrap()
    }

    #[test]
    fn home_relative_absolute_and_uris() {
        assert_eq!(parse_ok("~"), (p(HOME), false));
        assert_eq!(parse_ok("~/Games/Astra-preview"), (p("/home/u/Games/Astra-preview"), false));
        assert_eq!(parse_ok("Astra-preview"), (p("/home/u/Games/Astra-preview"), false));
        assert_eq!(parse_ok("../Downloads/"), (p("/home/u/Downloads"), true));
        assert_eq!(parse_ok("./a/./b/../c"), (p("/home/u/Games/a/c"), false));
        assert_eq!(parse_ok("/etc/"), (p("/etc"), true));
        assert_eq!(parse_ok("/"), (p("/"), false));
        assert_eq!(parse_ok("/.."), (p("/"), false));
        assert_eq!(parse_ok("file:///home/u/My%20Files/"), (p("/home/u/My Files"), true));
        assert_eq!(parse_ok("file://localhost/tmp/a%23b"), (p("/tmp/a#b"), false));
        // a path pasted with a newline, or quoted by a terminal
        assert_eq!(parse_ok("  /tmp/x\n"), (p("/tmp/x"), false));
        assert_eq!(parse_ok("'/tmp/with space'"), (p("/tmp/with space"), false));
        // no shell: `~user`, `$HOME` and `~` inside a name are names
        assert_eq!(parse_ok("$HOME"), (p("/home/u/Games/$HOME"), false));
        assert_eq!(parse_ok("~other"), (p("/home/u/Games/~other"), false));
        assert_eq!(parse_ok("recent:///"), (crate::recent::dir(), true));
    }

    #[test]
    fn what_cannot_be_parsed() {
        let e = |s: &str| parse(s, Path::new(CWD), Path::new(HOME)).unwrap_err();
        assert_eq!(e(""), Problem::Empty);
        assert_eq!(e("  \n"), Problem::Empty);
        assert_eq!(e("''"), Problem::Empty);
        assert_eq!(e("https://example.com/a"), Problem::NotLocal);
        assert_eq!(e("file://otherhost/a"), Problem::NotLocal);
        assert_eq!(e("smb://nas/share"), Problem::NotLocal);
    }

    /// A small tree: /home/u/{Games/{Astra-preview/{Astra.x86_64}}, notes.txt}; /root unreadable.
    fn fake(q: &Path) -> io::Result<bool> {
        match q.to_str().unwrap() {
            "/" | "/home" | "/home/u" | "/home/u/Games" | "/home/u/Games/Astra-preview" => Ok(true),
            "/home/u/notes.txt" | "/home/u/Games/Astra-preview/Astra.x86_64" => Ok(false),
            s if s.starts_with("/root/") => Err(io::ErrorKind::PermissionDenied.into()),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }

    fn go(s: &str) -> Result<Target, Problem> {
        resolve(s, Path::new(CWD), Path::new(HOME), fake)
    }

    #[test]
    fn folders_files_and_missing() {
        assert_eq!(go("~/Games/Astra-preview"), Ok(Target::Dir(p("/home/u/Games/Astra-preview"))));
        assert_eq!(go("Astra-preview/"), Ok(Target::Dir(p("/home/u/Games/Astra-preview"))));
        assert_eq!(go("/"), Ok(Target::Dir(p("/"))));
        assert_eq!(go("~/notes.txt"), Ok(Target::File { dir: p(HOME), name: "notes.txt".into() }));
        assert_eq!(go("file:///home/u/Games/Astra-preview/Astra.x86_64"), Ok(Target::File { dir: p("/home/u/Games/Astra-preview"), name: "Astra.x86_64".into() }));
        assert_eq!(go("~/notes.txt/"), Err(Problem::NotAFolder));
        assert_eq!(go("~/Gmaes"), Err(Problem::Missing));
        assert_eq!(go("~/Gmaes/"), Err(Problem::Missing));
        assert_eq!(go("/root/secret"), Err(Problem::NoAccess));
        assert_eq!(go(""), Err(Problem::Empty));
        assert_eq!(go("recent:///"), Ok(Target::Dir(crate::recent::dir())));
    }

    #[test]
    fn the_field_opens_with_home_as_tilde() {
        let h = Path::new(HOME);
        assert_eq!(display(Path::new("/home/u/Games/Astra-preview"), h), "~/Games/Astra-preview");
        assert_eq!(display(h, h), "~");
        assert_eq!(display(Path::new("/mnt/Storage"), h), "/mnt/Storage");
        // what the field shows goes back where it came from
        for d in ["/home/u/Games/Astra-preview", "/home/u", "/mnt/Storage", "/"] {
            assert_eq!(parse(&display(Path::new(d), h), Path::new("/"), h).unwrap().0, p(d));
        }
        assert_eq!(display(&crate::recent::dir(), h), "recent:///");
    }

    #[test]
    fn the_view_gets_no_keys_while_the_field_is_open() {
        let none = Modifiers::empty();
        let named = |n| Key::Named(n);
        let ch = |c: &str| Key::Character(c.into());
        assert!(matches!(key_while_editing(&named(Named::Escape), none), Some(LocMsg::Cancel)));
        assert!(matches!(key_while_editing(&named(Named::Tab), none), Some(LocMsg::Complete)));
        assert!(matches!(key_while_editing(&named(Named::F6), none), Some(LocMsg::Open)));
        assert!(matches!(key_while_editing(&ch("l"), Modifiers::CTRL), Some(LocMsg::Open)));
        // what the field does not take is dropped, not handed to the file view (open, trash, rename, up, select all)
        for (k, m) in [
            (named(Named::Enter), none),
            (named(Named::Delete), none),
            (named(Named::Delete), Modifiers::SHIFT),
            (named(Named::Backspace), none),
            (named(Named::ArrowDown), none),
            (named(Named::ArrowUp), Modifiers::ALT),
            (named(Named::F2), none),
            (named(Named::Tab), Modifiers::SHIFT),
            (ch("a"), Modifiers::CTRL),
            (ch("v"), Modifiers::CTRL),
            (ch("x"), none),
        ] {
            assert!(key_while_editing(&k, m).is_none(), "{k:?} {m:?}");
        }
    }

    fn subdirs(q: &Path) -> Vec<String> {
        let v: &[&str] = match q.to_str().unwrap() {
            "/home/u" => &["Games", "Gallery", ".config", "Downloads"],
            "/home/u/Games" => &["Astra-preview", "Astra-old", "Factorio"],
            _ => &[],
        };
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn tab_completes_folder_names() {
        let c = |s: &str| complete(s, Path::new(CWD), Path::new(HOME), subdirs);
        // Games and Gallery: nothing to add yet
        assert_eq!(c("~/Ga"), None);
        assert_eq!(c("~/Gam").as_deref(), Some("~/Games/"));
        assert_eq!(c("~/Games/As").as_deref(), Some("~/Games/Astra-"));
        assert_eq!(c("~/Games/Astra-p").as_deref(), Some("~/Games/Astra-preview/"));
        // relative to the shown folder, hidden folders only when asked for
        assert_eq!(c("F").as_deref(), Some("Factorio/"));
        assert_eq!(c("~/.c").as_deref(), Some("~/.config/"));
        assert_eq!(c("~/D").as_deref(), Some("~/Downloads/"));
        assert_eq!(c("~").as_deref(), Some("~/"));
        // any case when nothing matches as typed; as typed first
        assert_eq!(c("~/gam").as_deref(), Some("~/Games/"));
        assert_eq!(c("~/Games/astra-P").as_deref(), Some("~/Games/Astra-preview/"));
        assert_eq!(c("fa").as_deref(), Some("Factorio/"));
        // nothing matches, or not a local path
        assert_eq!(c("~/Zz"), None);
        assert_eq!(c("~/nowhere/x"), None);
        assert_eq!(c("https://x/"), None);
        // a URI's names would need escaping: typed as is, never completed
        assert_eq!(c("file:///home/u/Gam"), None);
    }
}
