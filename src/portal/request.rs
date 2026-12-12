//! What a file chooser request asks for: `ChooserRequest`, read from the portal's `a{sv}` options
//! (<https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.impl.portal.FileChooser.html>).
//!
//! This is the seam's input: everything the dialog has to show comes from here, already checked and resolved (the
//! folder to start in, the name to suggest, the filter that is on). An option of the wrong type is ignored like a
//! missing one (the portal frontend already validated what apps send); nothing in a request fails it.
use super::rawpath;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use zbus::zvariant::{OwnedValue, Value};

/// Which method was called and what only it carries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Mode {
    /// OpenFile: pick existing files (`multiple`: more than one), or folders (`directory`: "Choose folder").
    Open { multiple: bool, directory: bool },
    /// SaveFile: pick one name in a folder. `name` is the suggestion (from `current_name`, else `current_file`'s
    /// name); `existing` is `current_file`, the file being saved again ("Save as" over itself).
    Save {
        name: String,
        #[serde(with = "rawpath::opt")]
        existing: Option<PathBuf>,
    },
    /// SaveFiles: pick a folder; the app saves `files` (plain names) into it.
    SaveFiles {
        #[serde(with = "rawpath::vec")]
        files: Vec<PathBuf>,
    },
}

/// A filter's pattern: a shell glob (`*.png`, case-insensitive) or a MIME type (`image/png`, `image/*`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pattern {
    Glob(String),
    Mime(String),
}

/// A named filter ("Images" = `*.png`, `image/jpeg`): a file passes when any pattern matches it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Filter {
    pub name: String,
    pub patterns: Vec<Pattern>,
}

/// An extra control the app adds to the dialog: a combo box (`options` = (id, label) pairs) or, with no options, a
/// check box whose value is "true"/"false". `selected` is the option id (or "true"/"false") it starts with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub id: String,
    pub label: String,
    pub options: Vec<(String, String)>,
    pub selected: String,
}

impl Choice {
    pub fn is_check_box(&self) -> bool {
        self.options.is_empty()
    }

    /// Whether `value` is something this choice can hold.
    pub fn accepts(&self, value: &str) -> bool {
        if self.is_check_box() {
            value == "true" || value == "false"
        } else {
            self.options.iter().any(|(id, _)| id == value)
        }
    }
}

/// The window the dialog belongs to (the portal's `parent_window` string).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Parent {
    #[default]
    None,
    /// An xdg-foreign v2 handle exported by the app (`wayland:HANDLE`).
    Wayland(String),
    /// An X11 window id (`x11:HEX`); kept for completeness, a Wayland dialog cannot sit on an X11 window.
    X11(u32),
}

impl Parent {
    pub fn parse(s: &str) -> Parent {
        if let Some(h) = s.strip_prefix("wayland:").filter(|h| !h.is_empty()) {
            Parent::Wayland(h.to_string())
        } else if let Some(Ok(id)) = s.strip_prefix("x11:").map(|x| u32::from_str_radix(x, 16)) {
            Parent::X11(id)
        } else {
            Parent::None
        }
    }
}

/// One dialog's worth of request: what the UI shows and what the answer may contain.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChooserRequest {
    pub mode: Mode,
    /// The calling app's id (`org.mozilla.firefox`, or "" for an unsandboxed app the portal could not name).
    pub app_id: String,
    pub parent: Parent,
    /// The window title the app asked for ("Save File", "Open Image").
    pub title: String,
    /// The primary button's label (mnemonic underscores as sent, "_Open"); `None` = Open / Save / Choose.
    pub accept_label: Option<String>,
    /// Whether the dialog should block its parent (default true).
    pub modal: bool,
    /// The filters to offer, in the app's order (may be empty: every file).
    pub filters: Vec<Filter>,
    /// The filter that is on at the start: an index into `filters`.
    pub current_filter: Option<usize>,
    pub choices: Vec<Choice>,
    /// The folder the app asked to start in, as sent (`current_folder`).
    #[serde(with = "rawpath::opt")]
    pub current_folder: Option<PathBuf>,
    /// Where the dialog opens: `current_file`'s folder, `current_folder`, the folder this app used last, home, the
    /// first of them that exists (`start_folder`).
    #[serde(with = "rawpath::one")]
    pub start_folder: PathBuf,
}

/// The options map as zbus hands it over.
pub type Options = HashMap<String, OwnedValue>;

fn get<T>(o: &Options, key: &str) -> Option<T>
where
    T: TryFrom<Value<'static>>,
{
    let v: Value<'static> = o.get(key)?.try_clone().ok()?.into();
    T::try_from(v).ok()
}

/// A portal byte-string path (`ay`, NUL-terminated by the spec, tolerated without).
fn byte_path(o: &Options, key: &str) -> Option<PathBuf> {
    let mut b: Vec<u8> = get(o, key)?;
    while b.last() == Some(&0) {
        b.pop();
    }
    (!b.is_empty()).then(|| PathBuf::from(OsString::from_vec(b)))
}

type RawFilter = (String, Vec<(u32, String)>);
/// (id, label, options, initial)
type RawChoice = (String, String, Vec<(String, String)>, String);

fn filter(raw: RawFilter) -> Option<Filter> {
    let patterns: Vec<Pattern> = raw
        .1
        .into_iter()
        .filter_map(|(kind, p)| match kind {
            0 => Some(Pattern::Glob(p)),
            1 => Some(Pattern::Mime(p)),
            _ => None,
        })
        .collect();
    (!patterns.is_empty()).then_some(Filter { name: raw.0, patterns })
}

/// The `filters` and `current_filter` options: the list, and which one is on. A `current_filter` that is not in the
/// list is added to it when the list is empty (the spec: "applied unconditionally") and ignored otherwise.
fn filters(o: &Options) -> (Vec<Filter>, Option<usize>) {
    let mut list: Vec<Filter> = get::<Vec<RawFilter>>(o, "filters").unwrap_or_default().into_iter().filter_map(filter).collect();
    let current = get::<RawFilter>(o, "current_filter").and_then(filter);
    let idx = match current {
        Some(c) => match list.iter().position(|f| *f == c) {
            Some(i) => Some(i),
            None if list.is_empty() => {
                list.push(c);
                Some(0)
            }
            None => None,
        },
        None => None,
    };
    (list, idx)
}

fn choices(o: &Options) -> Vec<Choice> {
    let raw: Vec<RawChoice> = get(o, "choices").unwrap_or_default();
    raw.into_iter()
        .map(|(id, label, options, initial)| {
            let mut c = Choice { id, label, options, selected: String::new() };
            c.selected = if c.accepts(&initial) {
                initial
            } else if c.is_check_box() {
                "false".into()
            } else {
                c.options[0].0.clone()
            };
            c
        })
        .collect()
}

/// The three methods.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    OpenFile,
    SaveFile,
    SaveFiles,
}

/// The request for one call. `remembered` is the folder this app last chose in (see `memory`), `is_dir` decides which
/// candidate start folders exist (injected for tests).
#[allow(clippy::too_many_arguments)]
pub fn parse(method: Method, app_id: &str, parent_window: &str, title: &str, o: &Options, remembered: Option<PathBuf>, home: &Path, is_dir: impl Fn(&Path) -> bool) -> ChooserRequest {
    let current_folder = byte_path(o, "current_folder");
    let (mode, existing) = match method {
        Method::OpenFile => (Mode::Open { multiple: get(o, "multiple").unwrap_or(false), directory: get(o, "directory").unwrap_or(false) }, None),
        Method::SaveFile => {
            let existing = byte_path(o, "current_file");
            let from_file = existing.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
            let name = get::<String>(o, "current_name").filter(|n| !n.is_empty()).or(from_file).unwrap_or_default();
            (Mode::Save { name, existing: existing.clone() }, existing)
        }
        Method::SaveFiles => {
            let raw: Vec<Vec<u8>> = get(o, "files").unwrap_or_default();
            let files = raw
                .into_iter()
                .filter_map(|mut b| {
                    while b.last() == Some(&0) {
                        b.pop();
                    }
                    // only a plain name: a path would let a request write outside the folder the user picked
                    let p = PathBuf::from(OsString::from_vec(b));
                    let name = p.file_name()?.to_owned();
                    Some(PathBuf::from(name))
                })
                .collect();
            (Mode::SaveFiles { files }, None)
        }
    };
    let (filters, current_filter) = if method == Method::SaveFiles { (Vec::new(), None) } else { filters(o) };
    let start_folder = [existing.as_deref().and_then(Path::parent).map(Path::to_path_buf), current_folder.clone(), remembered]
        .into_iter()
        .flatten()
        .find(|p| p.is_absolute() && is_dir(p))
        .unwrap_or_else(|| home.to_path_buf());
    ChooserRequest {
        mode,
        app_id: app_id.to_string(),
        parent: Parent::parse(parent_window),
        title: title.to_string(),
        accept_label: get::<String>(o, "accept_label").filter(|l| !l.is_empty()),
        modal: get(o, "modal").unwrap_or(true),
        filters,
        current_filter,
        choices: choices(o),
        current_folder,
        start_folder,
    }
}

impl Filter {
    /// Whether a file passes this filter: by its name for globs, by its MIME type (when known) for MIME patterns.
    pub fn matches(&self, name: &str, mime: Option<&str>) -> bool {
        self.patterns.iter().any(|p| match p {
            Pattern::Glob(g) => glob_match(&g.to_lowercase(), &name.to_lowercase()),
            Pattern::Mime(m) => mime.is_some_and(|t| mime_match(m, t)),
        })
    }
}

fn mime_match(pattern: &str, mime: &str) -> bool {
    match pattern.strip_suffix("/*") {
        Some(major) => mime.split('/').next() == Some(major),
        None => pattern == "*" || pattern.eq_ignore_ascii_case(mime),
    }
}

/// Shell glob: `*`, `?`, `[abc]`, `[a-z]`, `[!x]`.
pub fn glob_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    fn class(p: &[char], c: char) -> Option<(bool, usize)> {
        // p[0] == '['; returns (matched, length of the class)
        let mut i = 1;
        let neg = matches!(p.get(i), Some('!') | Some('^'));
        if neg {
            i += 1;
        }
        let mut hit = false;
        let mut first = true;
        while i < p.len() && (p[i] != ']' || first) {
            first = false;
            if i + 2 < p.len() && p[i + 1] == '-' && p[i + 2] != ']' {
                hit |= p[i] <= c && c <= p[i + 2];
                i += 3;
            } else {
                hit |= p[i] == c;
                i += 1;
            }
        }
        (i < p.len()).then_some((hit != neg, i + 1))
    }
    fn go(p: &[char], n: &[char]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some('*') => (0..=n.len()).any(|k| go(&p[1..], &n[k..])),
            Some('?') => !n.is_empty() && go(&p[1..], &n[1..]),
            Some('[') if !n.is_empty() => match class(p, n[0]) {
                Some((true, len)) => go(&p[len..], &n[1..]),
                Some((false, _)) => false,
                None => n[0] == '[' && go(&p[1..], &n[1..]),
            },
            Some(c) => n.first() == Some(c) && go(&p[1..], &n[1..]),
        }
    }
    go(&p, &n)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use zbus::zvariant::Value;

    pub fn opts(pairs: Vec<(&str, Value<'static>)>) -> Options {
        pairs.into_iter().map(|(k, v)| (k.to_string(), v.try_into_owned().unwrap())).collect()
    }

    fn ay(s: &str) -> Value<'static> {
        let mut b = s.as_bytes().to_vec();
        b.push(0);
        Value::from(b)
    }

    fn images() -> (String, Vec<(u32, String)>) {
        ("Images".into(), vec![(0, "*.png".into()), (1, "image/jpeg".into())])
    }

    fn all_dirs(_: &Path) -> bool {
        true
    }

    fn req(m: Method, o: &Options) -> ChooserRequest {
        parse(m, "org.example.App", "", "Title", o, None, Path::new("/home/u"), all_dirs)
    }

    #[test]
    fn open_defaults() {
        let r = req(Method::OpenFile, &Options::new());
        assert_eq!(r.mode, Mode::Open { multiple: false, directory: false });
        assert!(r.modal, "modal unless the app says otherwise");
        assert_eq!((r.filters.len(), r.current_filter, r.choices.len()), (0, None, 0));
        assert_eq!(r.start_folder, PathBuf::from("/home/u"));
        assert_eq!((r.title.as_str(), r.app_id.as_str(), r.accept_label.clone()), ("Title", "org.example.App", None));
    }

    #[test]
    fn open_options() {
        let o = opts(vec![
            ("multiple", Value::from(true)),
            ("directory", Value::from(true)),
            ("modal", Value::from(false)),
            ("accept_label", Value::from("_Pick")),
            ("current_folder", ay("/data/photos")),
        ]);
        let r = req(Method::OpenFile, &o);
        assert_eq!(r.mode, Mode::Open { multiple: true, directory: true });
        assert!(!r.modal);
        assert_eq!(r.accept_label.as_deref(), Some("_Pick"));
        assert_eq!(r.current_folder, Some(PathBuf::from("/data/photos")));
        assert_eq!(r.start_folder, PathBuf::from("/data/photos"));
    }

    #[test]
    fn wrong_types_are_ignored() {
        let o = opts(vec![("multiple", Value::from("yes")), ("filters", Value::from(7u32)), ("current_folder", Value::from("/x"))]);
        let r = req(Method::OpenFile, &o);
        assert_eq!(r.mode, Mode::Open { multiple: false, directory: false });
        assert!(r.filters.is_empty() && r.current_folder.is_none());
    }

    #[test]
    fn filters_and_the_current_one() {
        let text = ("Text".to_string(), vec![(0u32, "*.txt".to_string())]);
        let o = opts(vec![("filters", Value::from(vec![images(), text.clone()])), ("current_filter", Value::from(text.clone()))]);
        let r = req(Method::OpenFile, &o);
        assert_eq!(r.filters.len(), 2);
        assert_eq!(r.filters[0].patterns, vec![Pattern::Glob("*.png".into()), Pattern::Mime("image/jpeg".into())]);
        assert_eq!(r.current_filter, Some(1));
        // a current filter that is not in a non-empty list is ignored
        let o = opts(vec![("filters", Value::from(vec![images()])), ("current_filter", Value::from(text.clone()))]);
        assert_eq!(req(Method::OpenFile, &o).current_filter, None);
        // ... and with no list it is the one filter, applied
        let o = opts(vec![("current_filter", Value::from(text))]);
        let r = req(Method::OpenFile, &o);
        assert_eq!((r.filters.len(), r.current_filter, r.filters[0].name.as_str()), (1, Some(0), "Text"));
        // unknown pattern kinds go; a filter left without patterns goes
        let odd = ("Odd".to_string(), vec![(7u32, "x".to_string())]);
        let o = opts(vec![("filters", Value::from(vec![odd, images()]))]);
        assert_eq!(req(Method::OpenFile, &o).filters.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["Images"]);
    }

    #[test]
    fn choices_start_valid() {
        let enc = ("encoding".to_string(), "Encoding".to_string(), vec![("utf8".to_string(), "UTF-8".to_string()), ("latin1".to_string(), "Latin-1".to_string())], "latin1".to_string());
        let bad = ("enc2".to_string(), "E".to_string(), vec![("a".to_string(), "A".to_string())], "zzz".to_string());
        let check = ("reencode".to_string(), "Re-encode".to_string(), Vec::<(String, String)>::new(), "true".to_string());
        let blank = ("ro".to_string(), "Read only".to_string(), Vec::<(String, String)>::new(), String::new());
        let o = opts(vec![("choices", Value::from(vec![enc, bad, check, blank]))]);
        let c = req(Method::OpenFile, &o).choices;
        assert_eq!(c.iter().map(|c| c.selected.as_str()).collect::<Vec<_>>(), vec!["latin1", "a", "true", "false"]);
        assert!(c[2].is_check_box() && !c[0].is_check_box());
        assert_eq!(c[0].label, "Encoding");
    }

    #[test]
    fn save_name_and_folders() {
        let o = opts(vec![("current_name", Value::from("report.pdf")), ("current_folder", ay("/home/u/Documents"))]);
        let r = req(Method::SaveFile, &o);
        assert_eq!(r.mode, Mode::Save { name: "report.pdf".into(), existing: None });
        assert_eq!(r.start_folder, PathBuf::from("/home/u/Documents"));
        // current_file: its folder and its name win
        let o = opts(vec![("current_file", ay("/home/u/a/old.txt")), ("current_folder", ay("/home/u/Documents"))]);
        let r = req(Method::SaveFile, &o);
        assert_eq!(r.mode, Mode::Save { name: "old.txt".into(), existing: Some(PathBuf::from("/home/u/a/old.txt")) });
        assert_eq!(r.start_folder, PathBuf::from("/home/u/a"));
        // current_name beats current_file's name
        let o = opts(vec![("current_file", ay("/home/u/a/old.txt")), ("current_name", Value::from("new.txt"))]);
        assert!(matches!(req(Method::SaveFile, &o).mode, Mode::Save { ref name, .. } if name == "new.txt"));
    }

    #[test]
    fn start_folder_falls_back_to_what_exists() {
        let o = opts(vec![("current_folder", ay("/gone"))]);
        let exists = |p: &Path| p != Path::new("/gone");
        let r = parse(Method::OpenFile, "a", "", "", &o, Some(PathBuf::from("/last")), Path::new("/home/u"), exists);
        assert_eq!(r.start_folder, PathBuf::from("/last"), "the app's folder is gone: the remembered one");
        let r = parse(Method::OpenFile, "a", "", "", &o, Some(PathBuf::from("relative")), Path::new("/home/u"), exists);
        assert_eq!(r.start_folder, PathBuf::from("/home/u"), "never a relative path");
        let r = parse(Method::OpenFile, "a", "", "", &Options::new(), Some(PathBuf::from("/last")), Path::new("/home/u"), exists);
        assert_eq!(r.start_folder, PathBuf::from("/last"));
    }

    #[test]
    fn save_files_keeps_plain_names() {
        let files = Value::from(vec![b"a.txt\0".to_vec(), b"../../etc/evil\0".to_vec(), b"/abs/b.png".to_vec(), b"\0".to_vec()]);
        let o = opts(vec![("files", files), ("filters", Value::from(vec![images()]))]);
        let r = req(Method::SaveFiles, &o);
        assert_eq!(r.mode, Mode::SaveFiles { files: vec![PathBuf::from("a.txt"), PathBuf::from("evil"), PathBuf::from("b.png")] });
        assert!(r.filters.is_empty(), "SaveFiles has no filters");
    }

    #[test]
    fn parents() {
        assert_eq!(Parent::parse("wayland:abc-123"), Parent::Wayland("abc-123".into()));
        assert_eq!(Parent::parse("x11:1a2b"), Parent::X11(0x1a2b));
        assert_eq!(Parent::parse("wayland:"), Parent::None);
        assert_eq!(Parent::parse("x11:zz"), Parent::None);
        assert_eq!(Parent::parse(""), Parent::None);
    }

    #[test]
    fn filter_matching() {
        let f = Filter { name: "I".into(), patterns: vec![Pattern::Glob("*.png".into()), Pattern::Mime("image/*".into())] };
        assert!(f.matches("A.PNG", None), "globs ignore case");
        assert!(f.matches("x.jpg", Some("image/jpeg")));
        assert!(!f.matches("x.txt", Some("text/plain")));
        assert!(glob_match("photo-[0-9]?.jp*g", "photo-1a.jpeg"));
        assert!(!glob_match("[!a]*", "abc"));
        assert!(glob_match("[]x]", "]"));
        assert!(glob_match("a[b", "a[b"), "an unclosed class is a literal");
        assert!(glob_match("*", ""));
    }

    #[test]
    fn requests_survive_the_process_boundary() {
        let raw = PathBuf::from(OsString::from_vec(b"/tmp/caf\xe9".to_vec()));
        let mut r = req(Method::SaveFile, &opts(vec![("current_name", Value::from("x"))]));
        r.start_folder = raw.clone();
        r.mode = Mode::SaveFiles { files: vec![PathBuf::from(OsString::from_vec(b"n\xff".to_vec()))] };
        let back: ChooserRequest = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
        assert_eq!(back, r, "non-UTF-8 paths are kept byte for byte");
    }
}
