//! Recently used files: `$XDG_DATA_HOME/recently-used.xbel`, the file GTK (`GtkRecentManager`) and KDE
//! (`KRecentDocument`) write. The file chooser shows it as its Recent place (a virtual folder, [`DIR`]: each entry keeps
//! the folder it lives in, `Extra::dir`) and adds what the user chose on Open / Save, as GTK's own dialog does.
//!
//! Reading takes the `<bookmark href="file://…" added= modified= visited=>` elements (private ones, which only their
//! own apps may show, are skipped). Writing changes the file only when it looks like an XBEL file, by a whole-file
//! replace (a temporary file in the same folder, synced, then renamed over it), so a crash or a full disk leaves the
//! old file, never a cut one. Two writers at once can lose one entry, not the file (GTK writes the same way).
//! Neither happens when the desktop turned recent files off (GTK's `gtk-recent-files-enabled`, KDE's `UseRecent`).
use crate::lister::{make_entry, Current, ListEvent};
use crate::model::{Entry, F_HIDDEN};
use std::collections::HashSet;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// The Recent place's path: not a real folder (`App::open_dir` lists it from the XBEL file).
pub const DIR: &str = "recent:///";

pub fn dir() -> PathBuf {
    PathBuf::from(DIR)
}

pub fn is_dir(p: &Path) -> bool {
    p.as_os_str() == DIR
}

/// The Recent place's order: what was used last first, folders among files (`SortKey::Modified` "ascending" is
/// newest first; an entry's `mtime` there is its last use).
pub const SORT: crate::model::Sort = crate::model::Sort { key: crate::model::SortKey::Modified, ascending: true, folders_first: false };

/// How many entries of the file the Recent place looks at (the newest), and how many it shows.
const LOOK_AT: usize = 400;
const SHOW: usize = 150;

/// One recently used file or folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Used {
    pub path: PathBuf,
    /// When it was last used (seconds since the epoch): the newest of added / modified / visited.
    pub when: i64,
}

fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| crate::ops::trash::home_dir().join(".local/share"))
}

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| crate::ops::trash::home_dir().join(".config"))
}

pub fn xbel_path() -> PathBuf {
    data_home().join("recently-used.xbel")
}

/// Whether the desktop keeps recent files: off when GTK's settings.ini or KDE's kdeglobals says so.
pub fn enabled() -> bool {
    enabled_in(&config_home())
}

fn enabled_in(config: &Path) -> bool {
    let off = |v: Option<&str>| v.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "false" | "0" | "no"));
    for gtk in ["gtk-3.0", "gtk-4.0"] {
        if let Some(ini) = minice_glass::ini::Ini::read(&config.join(gtk).join("settings.ini")) {
            if off(ini.get("Settings", "gtk-recent-files-enabled")) {
                return false;
            }
        }
    }
    !minice_glass::ini::Ini::read(&config.join("kdeglobals")).is_some_and(|ini| off(ini.get("RecentDocuments", "UseRecent")))
}

/// The local files of an XBEL text, newest first (one per path).
pub fn parse(text: &str) -> Vec<Used> {
    let mut out: Vec<Used> = Vec::new();
    for b in bookmarks(text) {
        if b.body.contains("bookmark:private") {
            continue;
        }
        let Some(path) = attr(b.tag, "href").and_then(|h| crate::uri::to_path(&h)) else { continue };
        let when = ["added", "modified", "visited"].iter().filter_map(|k| attr(b.tag, k)).filter_map(|t| parse_time(&t)).max().unwrap_or(0);
        out.push(Used { path, when });
    }
    out.sort_by_key(|u| std::cmp::Reverse(u.when));
    let mut seen = HashSet::new();
    out.retain(|u| seen.insert(u.path.clone()));
    out
}

/// One `<bookmark …>` element: its start tag (attributes) and what is inside, as slices of the text; `start..end` is
/// the whole element.
struct Bookmark<'a> {
    tag: &'a str,
    body: &'a str,
    tag_start: usize,
    tag_end: usize,
}

fn bookmarks(text: &str) -> Vec<Bookmark<'_>> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = text[at..].find("<bookmark") {
        let start = at + i;
        let after = start + "<bookmark".len();
        // `<bookmark:applications>` and the like are not bookmarks
        if !text[after..].starts_with(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/') {
            at = after;
            continue;
        }
        let Some(tag_end) = tag_end(text, after) else { break };
        let self_closing = text[..tag_end].ends_with("/>");
        let (body, next) = if self_closing {
            ("", tag_end)
        } else {
            match text[tag_end..].find("</bookmark>") {
                Some(j) => (&text[tag_end..tag_end + j], tag_end + j + "</bookmark>".len()),
                None => break,
            }
        };
        out.push(Bookmark { tag: &text[after..tag_end], body, tag_start: start, tag_end });
        at = next;
    }
    out
}

/// The index just past the `>` that closes a start tag (quotes respected).
fn tag_end(text: &str, from: usize) -> Option<usize> {
    let mut quote = None;
    for (i, c) in text[from..].char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return Some(from + i + 1),
            _ => {}
        }
    }
    None
}

/// The value of attribute `name` in a start tag's text, unescaped.
fn attr(tag: &str, name: &str) -> Option<String> {
    attr_span(tag, name).map(|(a, b)| unescape(&tag[a..b]))
}

/// Where the value of attribute `name` is in a start tag's text (inside the quotes).
fn attr_span(tag: &str, name: &str) -> Option<(usize, usize)> {
    let mut at = 0;
    while let Some(i) = tag[at..].find(name) {
        let start = at + i;
        let before_ok = start == 0 || tag[..start].ends_with(|c: char| c.is_ascii_whitespace());
        let rest = tag[start + name.len()..].trim_start();
        if before_ok {
            if let Some(rest) = rest.strip_prefix('=') {
                let rest_trim = rest.trim_start();
                let q = rest_trim.chars().next()?;
                if q == '"' || q == '\'' {
                    let vstart = tag.len() - rest_trim.len() + 1;
                    let vend = vstart + tag[vstart..].find(q)?;
                    return Some((vstart, vend));
                }
            }
        }
        at = start + name.len();
    }
    None
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';') else { break };
        let ent = &rest[1..end];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent.strip_prefix("#x").and_then(|h| u32::from_str_radix(h, 16).ok()).or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok())).and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// `2026-12-12T01:23:45.123456Z` (or `+hh:mm`, or no fraction) -> seconds since the epoch.
pub fn parse_time(s: &str) -> Option<i64> {
    let s = s.trim();
    let num = |a: usize, b: usize| s.get(a..b).and_then(|x| x.parse::<i64>().ok());
    let (y, mo, d, h, mi, se) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if s.as_bytes().get(4) != Some(&b'-') || s.as_bytes().get(10).is_none_or(|c| *c != b'T' && *c != b' ') {
        return None;
    }
    let mut rest = &s[19..];
    if let Some(r) = rest.strip_prefix('.') {
        rest = r.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let offset = match rest {
        "" | "Z" => 0,
        r if r.len() == 6 && (r.starts_with('+') || r.starts_with('-')) => {
            let sign = if r.starts_with('-') { -1 } else { 1 };
            sign * (r[1..3].parse::<i64>().ok()? * 3600 + r[4..6].parse::<i64>().ok()? * 60)
        }
        _ => return None,
    };
    Some(days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + se - offset)
}

pub fn format_time(t: i64) -> String {
    let (y, m, d) = civil_from_days(t.div_euclid(86400));
    let s = t.rem_euclid(86400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

/// What the Recent place lists: files the request can take (Open), or the folders recent files live in (Save and
/// the folder variants: a place to save into).
pub enum Want {
    Files(Box<dyn Fn(&str) -> bool + Send>),
    Folders,
}

/// The entries of the Recent place, newest first: each a real file (stat'ed now; gone ones are left out) with its
/// folder in `Extra::dir` and its last use as `mtime`.
pub fn entries(used: &[Used], want: &Want) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut budget = 50;
    for u in used.iter().take(LOOK_AT) {
        if out.len() >= SHOW {
            break;
        }
        let (path, folder_wanted) = match want {
            Want::Files(_) => (u.path.clone(), false),
            // a recent folder itself, else the folder a recent file is in
            Want::Folders => match std::fs::metadata(&u.path) {
                Ok(m) if m.is_dir() => (u.path.clone(), true),
                Ok(_) => match u.path.parent() {
                    Some(p) => (p.to_path_buf(), true),
                    None => continue,
                },
                Err(_) => continue,
            },
        };
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else { continue };
        if folder_wanted && !seen.insert(path.clone()) {
            continue;
        }
        let Some(mut e) = make_entry(parent, name, &HashSet::new(), &mut budget) else { continue };
        match want {
            Want::Files(take) if e.is_dir() || !take(&e.name) => continue,
            Want::Folders if !e.is_dir() => continue,
            _ => {}
        }
        // what was used is shown, dot file or not
        e.flags &= !F_HIDDEN;
        e.mtime = u.when;
        let mut extra = e.extra.take().map(|b| *b).unwrap_or_default();
        extra.dir = Some(parent.into());
        e.extra = Some(Box::new(extra));
        out.push(e);
    }
    out
}

/// List the Recent place on a thread, as one batch (the file is small and the entries few).
pub fn spawn_list(gen: u64, current: Current, want: Want, sink: impl Fn(ListEvent) + Send + 'static) {
    std::thread::Builder::new()
        .name("recent".into())
        .spawn(move || {
            let used = std::fs::read_to_string(xbel_path()).map(|t| parse(&t)).unwrap_or_default();
            if !current.is(gen) {
                return;
            }
            sink(ListEvent::Batch { gen, entries: entries(&used, &want), done: true });
        })
        .expect("spawn recent");
}

/// The XBEL text with `path` marked as used at `now`: its bookmark's `modified` and `visited` set, or a new bookmark
/// (mime type, this app as the one that used it) before `</xbel>`. `None` when the text does not look like an XBEL
/// file: then it is left alone.
fn with_used(text: Option<&str>, path: &Path, mime: &str, now: i64) -> Option<String> {
    let href = crate::uri::from_path(path);
    let stamp = format_time(now);
    let Some(text) = text else {
        return Some(format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<xbel version=\"1.0\"\n      xmlns:bookmark=\"http://www.freedesktop.org/standards/desktop-bookmarks\"\n      xmlns:mime=\"http://www.freedesktop.org/standards/shared-mime-info\"\n>\n{}</xbel>\n",
            new_bookmark(&href, mime, &stamp)
        ));
    };
    if !text.contains("<xbel") {
        return None;
    }
    let close = text.rfind("</xbel>")?;
    if let Some(b) = bookmarks(text).into_iter().find(|b| attr(b.tag, "href").is_some_and(|h| h == href)) {
        let mut tag = b.tag.to_string();
        for key in ["modified", "visited"] {
            tag = match attr_span(&tag, key) {
                Some((a, z)) => format!("{}{}{}", &tag[..a], stamp, &tag[z..]),
                None => {
                    let end = tag.trim_end_matches('>').trim_end_matches('/').trim_end().len();
                    format!("{} {key}=\"{stamp}\"{}", &tag[..end], &tag[end..])
                }
            };
        }
        let after = b.tag_start + "<bookmark".len();
        return Some(format!("{}{}{}", &text[..after], tag, &text[b.tag_end..]));
    }
    Some(format!("{}{}{}", &text[..close], new_bookmark(&href, mime, &stamp), &text[close..]))
}

fn new_bookmark(href: &str, mime: &str, stamp: &str) -> String {
    format!(
        "  <bookmark href=\"{href}\" added=\"{stamp}\" modified=\"{stamp}\" visited=\"{stamp}\">\n    <info>\n      <metadata owner=\"http://freedesktop.org\">\n        <mime:mime-type type=\"{mime}\"/>\n        <bookmark:applications>\n          <bookmark:application name=\"Minice Files\" exec=\"&apos;minice-files %u&apos;\" modified=\"{stamp}\" count=\"1\"/>\n        </bookmark:applications>\n      </metadata>\n    </info>\n  </bookmark>\n",
        href = escape(href),
        mime = escape(mime),
    )
}

/// Mark `paths` as used now in the user's recently-used.xbel (the chooser's Open and Save). Does nothing when recent
/// files are off; errors are returned for the log and change nothing.
pub fn record(paths: &[PathBuf]) -> std::io::Result<()> {
    if paths.is_empty() || !enabled() {
        return Ok(());
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    record_in(&xbel_path(), paths, now)
}

fn record_in(file: &Path, paths: &[PathBuf], now: i64) -> std::io::Result<()> {
    let old = match std::fs::read(file) {
        Ok(b) => Some(String::from_utf8(b).map_err(|_| std::io::Error::other("recently-used.xbel is not UTF-8"))?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let mut text = old.clone();
    for p in paths {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mime = crate::thumbnailers::mime_for(&name).unwrap_or("application/octet-stream");
        text = Some(with_used(text.as_deref(), p, mime, now).ok_or_else(|| std::io::Error::other("recently-used.xbel does not look like XBEL"))?);
    }
    let Some(text) = text else { return Ok(()) };
    replace_file(file, text.as_bytes(), old.is_none())
}

/// Replace `file` by `bytes` in one step: a temporary file beside it, synced, keeping the old file's permissions (a new
/// one is private), renamed over it.
fn replace_file(file: &Path, bytes: &[u8], new: bool) -> std::io::Result<()> {
    let dir = file.parent().ok_or_else(|| std::io::Error::other("no folder"))?;
    std::fs::create_dir_all(dir)?;
    let mode = if new { 0o600 } else { std::fs::metadata(file)?.permissions().mode() & 0o7777 };
    let tmp = dir.join(format!(".{}.minice-{}.tmp", file.file_name().and_then(|n| n.to_str()).unwrap_or("xbel"), std::process::id()));
    let write = || -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.set_permissions(std::fs::Permissions::from_mode(mode))?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, file)?;
        // the rename itself survives a crash once the folder is synced
        std::fs::File::open(dir).and_then(|d| d.sync_all())
    };
    let r = write();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What GTK 4 writes (two apps, a private bookmark, an escaped name), and KDE's shorter form.
    const FIXTURE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<xbel version="1.0"
      xmlns:bookmark="http://www.freedesktop.org/standards/desktop-bookmarks"
      xmlns:mime="http://www.freedesktop.org/standards/shared-mime-info"
>
  <bookmark href="file:///home/u/Documents/report%20Q3.pdf" added="2026-12-01T09:00:00.123456Z" modified="2026-12-10T18:30:00.5Z" visited="2026-12-01T09:00:00.123456Z">
    <info>
      <metadata owner="http://freedesktop.org">
        <mime:mime-type type="application/pdf"/>
        <bookmark:applications>
          <bookmark:application name="Papers" exec="&apos;papers %u&apos;" modified="2026-12-10T18:30:00.5Z" count="3"/>
        </bookmark:applications>
      </metadata>
    </info>
  </bookmark>
  <bookmark href="file:///home/u/Pictures/a&amp;b.png" added="2026-12-11T08:00:00Z" modified="2026-12-11T08:00:00Z" visited="2026-12-11T08:00:00Z">
    <info><metadata owner="http://freedesktop.org"><mime:mime-type type="image/png"/><bookmark:private/></metadata></info>
  </bookmark>
  <bookmark href="https://example.com/x" added="2026-12-11T09:00:00Z" modified="2026-12-11T09:00:00Z" visited="2026-12-11T09:00:00Z"/>
  <bookmark href="file:///home/u/notes.txt" added="2026-12-05T10:00:00+02:00" modified="2026-12-05T10:00:00+02:00" visited="1970-01-01T00:00:00Z">
    <info><metadata owner="http://freedesktop.org"><mime:mime-type type="text/plain"/></metadata></info>
  </bookmark>
</xbel>
"#;

    #[test]
    fn local_public_bookmarks_newest_first() {
        let used = parse(FIXTURE);
        assert_eq!(used.iter().map(|u| u.path.to_str().unwrap()).collect::<Vec<_>>(), ["/home/u/Documents/report Q3.pdf", "/home/u/notes.txt"]);
        assert_eq!(used[0].when, parse_time("2026-12-10T18:30:00Z").unwrap(), "the newest of added / modified / visited");
        assert_eq!(used[1].when, parse_time("2026-12-05T08:00:00Z").unwrap(), "an offset is applied");
    }

    #[test]
    fn times_both_ways() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_time("2026-12-12T01:02:03.999999Z"), Some(1_797_037_323));
        assert_eq!(parse_time("2000-02-29T12:00:00Z").map(format_time).as_deref(), Some("2000-02-29T12:00:00Z"));
        for t in [0, 951_825_600, 1_796_000_123, -86_399] {
            assert_eq!(parse_time(&format_time(t)), Some(t));
        }
        assert_eq!(parse_time("yesterday"), None);
        assert_eq!(parse_time("2026-12-12T01:02:03+0200"), None);
    }

    #[test]
    fn attributes_and_entities() {
        assert_eq!(attr(r#" href="a&amp;b" added='x'"#, "href").as_deref(), Some("a&b"));
        assert_eq!(attr(r#" href="a" added='x'"#, "added").as_deref(), Some("x"));
        assert_eq!(attr(r#" xhref="a""#, "href"), None, "a longer name that ends the same is not it");
        assert_eq!(unescape("&lt;&#65;&#x42;&unknown;"), "<AB&unknown;");
    }

    #[test]
    fn a_new_file_gets_a_bookmark_and_an_old_one_its_time() {
        let now = parse_time("2026-12-12T12:00:00Z").unwrap();
        let p = Path::new("/home/u/new file.txt");
        let added = with_used(Some(FIXTURE), p, "text/plain", now).unwrap();
        assert!(added.starts_with(&FIXTURE[..FIXTURE.rfind("</xbel>").unwrap()]), "the old text stays as it was");
        let used = parse(&added);
        assert_eq!(used[0], Used { path: p.into(), when: now });
        assert_eq!(used.len(), 3);
        assert!(added.contains(r#"href="file:///home/u/new%20file.txt""#));

        let touched = with_used(Some(FIXTURE), Path::new("/home/u/notes.txt"), "text/plain", now).unwrap();
        let used = parse(&touched);
        assert_eq!((used[0].path.to_str().unwrap(), used[0].when, used.len()), ("/home/u/notes.txt", now, 2));
        assert_eq!(touched.matches("<bookmark ").count(), FIXTURE.matches("<bookmark ").count(), "no second bookmark");
        assert!(touched.contains(r#"modified="2026-12-12T12:00:00Z" visited="2026-12-12T12:00:00Z""#));

        // a self-closing bookmark without the attributes gets them
        let bare = "<xbel version=\"1.0\">\n<bookmark href=\"file:///x\"/>\n</xbel>\n";
        let out = with_used(Some(bare), Path::new("/x"), "text/plain", now).unwrap();
        assert!(out.contains("<bookmark href=\"file:///x\" modified=\"2026-12-12T12:00:00Z\" visited=\"2026-12-12T12:00:00Z\"/>"), "{out}");

        let fresh = with_used(None, p, "text/plain", now).unwrap();
        assert_eq!(parse(&fresh), [Used { path: p.into(), when: now }]);
        assert_eq!(with_used(Some("not xml at all"), p, "text/plain", now), None);
        assert_eq!(with_used(Some("<xbel version=\"1.0\">\n<bookmark href="), p, "text/plain", now), None, "a cut file is left alone");
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("minice-recent-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn recording_replaces_the_file_whole_and_keeps_its_mode() {
        let d = tmp("record");
        let f = d.join("recently-used.xbel");
        std::fs::write(&f, FIXTURE).unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o640)).unwrap();
        record_in(&f, &[d.join("a.txt"), d.join("b.pdf")], 1_000_000_000).unwrap();
        let used = parse(&std::fs::read_to_string(&f).unwrap());
        assert_eq!(used.len(), 4);
        assert!(used.iter().any(|u| u.path == d.join("b.pdf")));
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o640);
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1, "no temporary file left");

        // something that is not XBEL is never overwritten
        std::fs::write(&f, "garbage").unwrap();
        assert!(record_in(&f, &[d.join("a.txt")], 1).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "garbage");

        // a new file is private
        let g = d.join("sub/recently-used.xbel");
        record_in(&g, &[d.join("a.txt")], 1).unwrap();
        assert_eq!(std::fs::metadata(&g).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_place_shows_the_last_used_first() {
        let d = tmp("order");
        for n in ["old.txt", "new.txt", "mid"] {
            if n == "mid" { std::fs::create_dir_all(d.join(n)).unwrap() } else { std::fs::write(d.join(n), b"x").unwrap() }
        }
        // newest first, as `parse` gives them
        let used = [("new.txt", 30), ("mid", 20), ("old.txt", 1)].map(|(n, when)| Used { path: d.join(n), when });
        let es = entries(&used, &Want::Folders).into_iter().chain(entries(&used, &Want::Files(Box::new(|_| true)))).collect::<Vec<_>>();
        let order = crate::model::sorted_order(&es, SORT, false, "");
        let names: Vec<&str> = order.iter().map(|&i| &*es[i as usize].name).collect();
        // d (the folder new.txt is in, used at 30, "minice-…" sorts before "new.txt"), new.txt, mid, old.txt
        assert_eq!(names, [d.file_name().unwrap().to_str().unwrap(), "new.txt", "mid", "old.txt"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_desktop_can_turn_it_off() {
        let d = tmp("enabled");
        assert!(enabled_in(&d));
        std::fs::create_dir_all(d.join("gtk-3.0")).unwrap();
        std::fs::write(d.join("gtk-3.0/settings.ini"), "[Settings]\ngtk-recent-files-enabled = false\n").unwrap();
        assert!(!enabled_in(&d));
        std::fs::write(d.join("gtk-3.0/settings.ini"), "[Settings]\ngtk-recent-files-enabled=true\n").unwrap();
        assert!(enabled_in(&d));
        std::fs::write(d.join("kdeglobals"), "[RecentDocuments]\nUseRecent=false\n").unwrap();
        assert!(!enabled_in(&d));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_place_lists_real_files_with_their_folder() {
        let d = tmp("entries");
        std::fs::create_dir_all(d.join("Docs/sub")).unwrap();
        std::fs::write(d.join("Docs/a.pdf"), b"%PDF").unwrap();
        std::fs::write(d.join("Docs/.b.txt"), b"x").unwrap();
        std::fs::write(d.join("c.png"), b"x").unwrap();
        let used = vec![
            Used { path: d.join("Docs/a.pdf"), when: 30 },
            Used { path: d.join("gone.txt"), when: 25 },
            Used { path: d.join("Docs/.b.txt"), when: 20 },
            Used { path: d.join("Docs/sub"), when: 15 },
            Used { path: d.join("c.png"), when: 10 },
        ];
        let files = entries(&used, &Want::Files(Box::new(|n: &str| !n.ends_with(".png"))));
        assert_eq!(files.iter().map(|e| &*e.name).collect::<Vec<_>>(), ["a.pdf", ".b.txt"], "gone, folders and filtered out are left out");
        assert_eq!(files[0].extra.as_ref().unwrap().dir.as_deref(), Some(d.join("Docs").as_path()));
        assert_eq!((files[0].mtime, files[1].hidden()), (30, false));

        let folders = entries(&used, &Want::Folders);
        assert_eq!(folders.iter().map(|e| &*e.name).collect::<Vec<_>>(), ["Docs", "sub", d.file_name().unwrap().to_str().unwrap()]);
        assert_eq!(folders[1].extra.as_ref().unwrap().dir.as_deref(), Some(d.join("Docs").as_path()));
        let _ = std::fs::remove_dir_all(&d);
    }
}
