//! What the dialog answers (`ChooserResult`, the seam's output) and the portal reply built from it: the response code
//! and the `uris` / `choices` / `current_filter` results.
//!
//! The reply never trusts the dialog beyond the request: one path unless `multiple`, choices only with ids and values
//! the app offered (the others keep their start value), a filter only from the app's list, and for SaveFiles a URI per
//! requested name inside the chosen folder.
use super::rawpath;
use super::request::{ChooserRequest, Mode, Pattern};
use crate::uri;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use zbus::zvariant::{OwnedValue, Value};

/// The portal's response codes.
pub const SUCCESS: u32 = 0;
pub const CANCELLED: u32 = 1;
pub const OTHER: u32 = 2;

/// What the user did.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ChooserResult {
    /// Cancel, Escape, the window closed, or the app closed the request.
    Cancelled,
    Chosen(Chosen),
    /// The dialog could not be shown or answered (no display, a crash): the app sees "other".
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Chosen {
    /// Open: the files or folders picked. Save: the one file to write (the user already agreed to replace it if it
    /// exists). SaveFiles: the one folder to save into.
    #[serde(with = "rawpath::vec")]
    pub paths: Vec<PathBuf>,
    /// (choice id, value) for the app's extra controls.
    pub choices: Vec<(String, String)>,
    /// The filter that was on: an index into the request's `filters`.
    pub filter: Option<usize>,
}

pub type Results = HashMap<String, OwnedValue>;

fn owned<'a>(v: impl Into<Value<'a>>) -> OwnedValue {
    v.into().try_into_owned().expect("plain values have no fds")
}

/// The URIs to hand back for `paths`, by mode; `None` when the answer does not fit the request.
fn uris(req: &ChooserRequest, paths: &[PathBuf]) -> Option<Vec<String>> {
    let abs: Vec<&PathBuf> = paths.iter().filter(|p| p.is_absolute()).collect();
    let first = abs.first()?;
    Some(match &req.mode {
        Mode::Open { multiple: true, .. } => abs.iter().map(|p| uri::from_path(p)).collect(),
        Mode::Open { .. } | Mode::Save { .. } => vec![uri::from_path(first)],
        Mode::SaveFiles { files } => files.iter().map(|name| uri::from_path(&first.join(name))).collect(),
    })
}

/// The portal reply for a result: (response code, results).
pub fn build(req: &ChooserRequest, result: &ChooserResult) -> (u32, Results) {
    let chosen = match result {
        ChooserResult::Cancelled => return (CANCELLED, Results::new()),
        ChooserResult::Failed(_) => return (OTHER, Results::new()),
        ChooserResult::Chosen(c) => c,
    };
    let Some(uris) = uris(req, &chosen.paths) else {
        return (OTHER, Results::new());
    };
    let mut out = Results::new();
    out.insert("uris".into(), owned(uris));
    if !req.choices.is_empty() {
        let picked: Vec<(String, String)> = req
            .choices
            .iter()
            .map(|c| {
                let v = chosen.choices.iter().find(|(id, v)| *id == c.id && c.accepts(v)).map(|(_, v)| v.clone());
                (c.id.clone(), v.unwrap_or_else(|| c.selected.clone()))
            })
            .collect();
        out.insert("choices".into(), owned(picked));
    }
    if let Some(f) = chosen.filter.and_then(|i| req.filters.get(i)) {
        let patterns: Vec<(u32, String)> = f
            .patterns
            .iter()
            .map(|p| match p {
                Pattern::Glob(g) => (0, g.clone()),
                Pattern::Mime(m) => (1, m.clone()),
            })
            .collect();
        out.insert("current_filter".into(), owned((f.name.clone(), patterns)));
    }
    (SUCCESS, out)
}

/// The folder to remember for the app after a result: the folder the user ended up in.
pub fn folder_to_remember(req: &ChooserRequest, result: &ChooserResult) -> Option<PathBuf> {
    let ChooserResult::Chosen(c) = result else { return None };
    let first = c.paths.first().filter(|p| p.is_absolute())?;
    match req.mode {
        // the folder saved into
        Mode::SaveFiles { .. } => Some(first.clone()),
        // a file's folder; a chosen folder's parent, so it is in view next time
        _ => first.parent().map(|p| p.to_path_buf()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::request::tests::opts;
    use super::super::request::{parse, Method};
    use super::*;
    use std::path::Path;

    fn req(m: Method, o: Vec<(&str, Value<'static>)>) -> ChooserRequest {
        parse(m, "app", "", "", &opts(o), None, Path::new("/home/u"), |_| true)
    }

    fn chosen(paths: &[&str]) -> ChooserResult {
        ChooserResult::Chosen(Chosen { paths: paths.iter().map(PathBuf::from).collect(), ..Default::default() })
    }

    fn uris_of(r: &Results) -> Vec<String> {
        Vec::<String>::try_from(r["uris"].try_clone().unwrap()).unwrap()
    }

    #[test]
    fn codes() {
        let r = req(Method::OpenFile, vec![]);
        assert_eq!(build(&r, &ChooserResult::Cancelled), (CANCELLED, Results::new()));
        assert_eq!(build(&r, &ChooserResult::Failed("no display".into())).0, OTHER);
        assert_eq!(build(&r, &chosen(&[])).0, OTHER, "chosen but nothing picked");
        assert_eq!(build(&r, &chosen(&["relative.txt"])).0, OTHER, "only absolute paths");
        let (code, res) = build(&r, &chosen(&["/home/u/a b.txt"]));
        assert_eq!(code, SUCCESS);
        assert_eq!(uris_of(&res), vec!["file:///home/u/a%20b.txt"]);
        assert!(!res.contains_key("choices") && !res.contains_key("current_filter"));
    }

    #[test]
    fn one_unless_multiple() {
        let two = chosen(&["/a", "/b"]);
        assert_eq!(uris_of(&build(&req(Method::OpenFile, vec![]), &two).1), vec!["file:///a"]);
        let multi = req(Method::OpenFile, vec![("multiple", Value::from(true))]);
        assert_eq!(uris_of(&build(&multi, &two).1), vec!["file:///a", "file:///b"]);
        assert_eq!(uris_of(&build(&req(Method::SaveFile, vec![]), &two).1), vec!["file:///a"]);
    }

    #[test]
    fn save_files_names_go_into_the_folder() {
        let files = Value::from(vec![b"a.txt\0".to_vec(), b"b c.png\0".to_vec()]);
        let r = req(Method::SaveFiles, vec![("files", files)]);
        let (code, res) = build(&r, &chosen(&["/home/u/Out"]));
        assert_eq!(code, SUCCESS);
        assert_eq!(uris_of(&res), vec!["file:///home/u/Out/a.txt", "file:///home/u/Out/b%20c.png"]);
    }

    #[test]
    fn choices_and_filter_come_back_checked() {
        let enc = ("enc".to_string(), "Encoding".to_string(), vec![("utf8".to_string(), "UTF-8".to_string()), ("latin1".to_string(), "L".to_string())], "utf8".to_string());
        let ro = ("ro".to_string(), "Read only".to_string(), Vec::<(String, String)>::new(), "false".to_string());
        let other = ("other".to_string(), "O".to_string(), vec![("x".to_string(), "X".to_string())], "x".to_string());
        let txt = ("Text".to_string(), vec![(0u32, "*.txt".to_string()), (1u32, "text/plain".to_string())]);
        let r = req(Method::OpenFile, vec![("choices", Value::from(vec![enc, ro, other])), ("filters", Value::from(vec![txt.clone()]))]);
        let answer = ChooserResult::Chosen(Chosen {
            paths: vec![PathBuf::from("/a.txt")],
            // latin1 is valid, "maybe" is not a check box value, "bogus" is no choice of the app's
            choices: vec![("enc".into(), "latin1".into()), ("ro".into(), "maybe".into()), ("bogus".into(), "1".into())],
            filter: Some(0),
        });
        let (_, res) = build(&r, &answer);
        let c = Vec::<(String, String)>::try_from(res["choices"].try_clone().unwrap()).unwrap();
        assert_eq!(c, vec![("enc".into(), "latin1".into()), ("ro".into(), "false".into()), ("other".into(), "x".into())]);
        let f = <(String, Vec<(u32, String)>)>::try_from(Value::from(res["current_filter"].try_clone().unwrap())).unwrap();
        assert_eq!(f, txt);
        // an index outside the list: no current_filter
        let bad = ChooserResult::Chosen(Chosen { paths: vec![PathBuf::from("/a")], filter: Some(5), ..Default::default() });
        assert!(!build(&r, &bad).1.contains_key("current_filter"));
    }

    #[test]
    fn signatures_match_the_spec() {
        let txt = ("Text".to_string(), vec![(0u32, "*.txt".to_string())]);
        let ch = ("ro".to_string(), "R".to_string(), Vec::<(String, String)>::new(), "true".to_string());
        let r = req(Method::OpenFile, vec![("choices", Value::from(vec![ch])), ("filters", Value::from(vec![txt]))]);
        let answer = ChooserResult::Chosen(Chosen { paths: vec![PathBuf::from("/a")], filter: Some(0), ..Default::default() });
        let (_, res) = build(&r, &answer);
        let sig = |k: &str| res[k].value_signature().to_string();
        assert_eq!((sig("uris"), sig("choices"), sig("current_filter")), ("as".into(), "a(ss)".into(), "(sa(us))".into()));
    }

    #[test]
    fn remembered_folder() {
        let open = req(Method::OpenFile, vec![]);
        assert_eq!(folder_to_remember(&open, &chosen(&["/home/u/Docs/a.txt"])), Some(PathBuf::from("/home/u/Docs")));
        let dir = req(Method::OpenFile, vec![("directory", Value::from(true))]);
        assert_eq!(folder_to_remember(&dir, &chosen(&["/home/u/Docs"])), Some(PathBuf::from("/home/u")), "a chosen folder: where it was picked");
        assert_eq!(folder_to_remember(&open, &ChooserResult::Cancelled), None);
        let many = req(Method::SaveFiles, vec![]);
        assert_eq!(folder_to_remember(&many, &chosen(&["/home/u/Out"])), Some(PathBuf::from("/home/u/Out")));
    }
}
