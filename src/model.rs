//! The folder model: entries in arrival order plus a sorted, filtered `order` of indices.
//! Entries are never removed while a folder is shown (a removal sets a tombstone flag), so indices stay
//! stable for the selection, the thumbnails and the view.
use crate::kind::Kind;
use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

pub const F_DIR: u8 = 1;
pub const F_LINK: u8 = 2;
pub const F_HIDDEN: u8 = 4;
pub const F_EXEC: u8 = 8;
pub const F_GONE: u8 = 16;
pub const F_BROKEN: u8 = 32;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: Box<str>,
    pub size: u64,
    /// Seconds since the epoch.
    pub mtime: i64,
    pub kind: Kind,
    pub flags: u8,
    /// What few entries have (None for most, so an entry stays small in a 100k folder).
    pub extra: Option<Box<Extra>>,
}

/// The rare parts of an [`Entry`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extra {
    /// The real name when it is not valid UTF-8 (`name` is then a lossy copy for display).
    pub raw: Option<Box<std::ffi::OsStr>>,
    /// What the grid and the list show instead of the file name: a launcher's `Name=` in the user's language.
    pub label: Option<Box<str>>,
    /// The folder the entry is in, when it is not the listing's (the chooser's Recent place lists files from anywhere).
    pub dir: Option<Box<std::path::Path>>,
}

impl Extra {
    /// None when there is nothing to keep.
    pub fn boxed(raw: Option<Box<std::ffi::OsStr>>, label: Option<Box<str>>) -> Option<Box<Extra>> {
        (raw.is_some() || label.is_some()).then(|| Box::new(Extra { raw, label, dir: None }))
    }
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.flags & F_DIR != 0
    }
    pub fn hidden(&self) -> bool {
        self.flags & F_HIDDEN != 0
    }
    pub fn gone(&self) -> bool {
        self.flags & F_GONE != 0
    }
    pub fn os_name(&self) -> &std::ffi::OsStr {
        self.extra.as_ref().and_then(|x| x.raw.as_deref()).unwrap_or_else(|| std::ffi::OsStr::new(&*self.name))
    }
    /// The folder the entry is in when it is not the listing's (Recent).
    pub fn dir(&self) -> Option<&std::path::Path> {
        self.extra.as_ref().and_then(|x| x.dir.as_deref())
    }
    /// A launcher's own name, when it has one.
    pub fn label(&self) -> Option<&str> {
        self.extra.as_ref().and_then(|x| x.label.as_deref())
    }
    /// The name the grid and the list show (and sort by): the label, else the file name. Rename, Properties and every
    /// file operation use `name`.
    pub fn shown_name(&self) -> &str {
        self.label().unwrap_or(&self.name)
    }
    /// Whether the search text (lowercase) finds this entry: in the shown name or the file name.
    pub fn matches(&self, filter: &str) -> bool {
        filter.is_empty() || self.name.to_lowercase().contains(filter) || self.label().is_some_and(|l| l.to_lowercase().contains(filter))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Modified,
    Size,
    Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub key: SortKey,
    pub ascending: bool,
    pub folders_first: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self { key: SortKey::Name, ascending: true, folders_first: true }
    }
}

/// Case-insensitive natural order: "file2" < "file10".
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let (x, y) = (a[i], b[j]);
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let si = i;
            while i < a.len() && a[i] == b'0' {
                i += 1;
            }
            let sj = j;
            while j < b.len() && b[j] == b'0' {
                j += 1;
            }
            let (ni, nj) = (i, j);
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let o = (i - ni).cmp(&(j - nj)).then_with(|| a[ni..i].cmp(&b[nj..j])).then_with(|| (ni - si).cmp(&(nj - sj)));
            if o != Ordering::Equal {
                return o;
            }
            continue;
        }
        if x < 0x80 && y < 0x80 {
            let o = x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase());
            if o != Ordering::Equal {
                return o;
            }
            i += 1;
            j += 1;
            continue;
        }
        // non-ASCII: compare the rest by lowercased chars
        let ra = std::str::from_utf8(&a[i..]).unwrap_or("");
        let rb = std::str::from_utf8(&b[j..]).unwrap_or("");
        let o = ra.chars().flat_map(char::to_lowercase).cmp(rb.chars().flat_map(char::to_lowercase));
        return if o == Ordering::Equal { a.cmp(b) } else { o };
    }
    (a.len() - i).cmp(&(b.len() - j)).then_with(|| a.cmp(b))
}

pub fn compare(a: &Entry, b: &Entry, s: Sort) -> Ordering {
    if s.folders_first && a.is_dir() != b.is_dir() {
        return if a.is_dir() { Ordering::Less } else { Ordering::Greater };
    }
    let o = match s.key {
        SortKey::Name => Ordering::Equal,
        SortKey::Modified => a.mtime.cmp(&b.mtime).reverse(),
        SortKey::Size => a.size.cmp(&b.size).reverse(),
        SortKey::Kind => a.kind.cmp(&b.kind).then_with(|| {
            let (x, y) = (crate::kind::ext_of(&a.name).unwrap_or(""), crate::kind::ext_of(&b.name).unwrap_or(""));
            x.bytes().map(|c| c.to_ascii_lowercase()).cmp(y.bytes().map(|c| c.to_ascii_lowercase()))
        }),
    };
    let o = o.then_with(|| natural_cmp(a.shown_name(), b.shown_name())).then_with(|| natural_cmp(&a.name, &b.name));
    if s.ascending {
        o
    } else {
        o.reverse()
    }
}

#[derive(Debug)]
pub struct Listing {
    pub dir: PathBuf,
    /// Generation of the listing worker; batches from older generations are dropped.
    pub gen: u64,
    pub entries: Arc<Vec<Entry>>,
    /// Sorted indices of the entries shown without the search filter (hidden files and tombstones removed).
    pub base: Vec<u32>,
    /// What the view shows: `base` filtered by the search text.
    pub order: Vec<u32>,
    pub complete: bool,
    pub error: Option<String>,
    pub sort: Sort,
    pub show_hidden: bool,
    /// Lowercase filter (search field); empty = all.
    pub filter: String,
    pub selected: HashSet<u32>,
    /// Keyboard cursor and shift-range anchor (entry indices).
    pub cursor: Option<u32>,
    pub anchor: Option<u32>,
    /// When the listing was asked for (first-paint timing).
    pub started: std::time::Instant,
}

impl Listing {
    pub fn new(dir: PathBuf, gen: u64, sort: Sort, show_hidden: bool) -> Self {
        Self { dir, gen, entries: Arc::new(Vec::new()), base: Vec::new(), order: Vec::new(), complete: false, error: None, sort, show_hidden, filter: String::new(), selected: HashSet::new(), cursor: None, anchor: None, started: std::time::Instant::now() }
    }

    /// Shown in `base` (the search filter applies on top, in `derive`).
    pub fn visible(&self, e: &Entry) -> bool {
        !e.gone() && (self.show_hidden || !e.hidden())
    }

    fn matches(&self, e: &Entry) -> bool {
        e.matches(&self.filter)
    }

    /// `order` from `base` and the filter: O(n), no sort.
    pub fn derive(&mut self) {
        if self.filter.is_empty() {
            self.order.clone_from(&self.base);
        } else {
            let entries = &self.entries;
            self.order = self.base.iter().copied().filter(|&i| self.matches(&entries[i as usize])).collect();
        }
    }

    pub fn set_filter(&mut self, f: &str) {
        self.filter = f.to_lowercase();
        self.derive();
    }

    pub fn entry(&self, idx: u32) -> &Entry {
        &self.entries[idx as usize]
    }

    pub fn path_of(&self, idx: u32) -> PathBuf {
        let e = &self.entries[idx as usize];
        e.dir().unwrap_or(&self.dir).join(e.os_name())
    }

    /// Append a batch from the lister: sort the (small) batch and merge it into `order` in one pass.
    pub fn append(&mut self, batch: Vec<Entry>) {
        let base = self.entries.len() as u32;
        Arc::make_mut(&mut self.entries).extend(batch);
        let new: Vec<u32> = (base..self.entries.len() as u32).filter(|&i| self.visible(&self.entries[i as usize])).collect();
        self.merge(new);
    }

    /// Merge unsorted new visible indices into the sorted `order`: O(k log k + n).
    fn merge(&mut self, mut new: Vec<u32>) {
        let entries = &*self.entries;
        let s = self.sort;
        new.sort_unstable_by(|&x, &y| compare(&entries[x as usize], &entries[y as usize], s));
        if self.base.is_empty() {
            self.base = new;
            self.derive();
            return;
        }
        let old = std::mem::take(&mut self.base);
        let mut out = Vec::with_capacity(old.len() + new.len());
        let (mut i, mut j) = (0, 0);
        while i < old.len() && j < new.len() {
            if compare(&entries[new[j] as usize], &entries[old[i] as usize], s) == Ordering::Less {
                out.push(new[j]);
                j += 1;
            } else {
                out.push(old[i]);
                i += 1;
            }
        }
        out.extend_from_slice(&old[i..]);
        out.extend_from_slice(&new[j..]);
        self.base = out;
        self.derive();
    }

    /// Full re-sort / re-filter (sort key, hidden files or filter changed).
    pub fn refilter(&mut self) {
        self.base = sorted_order(&self.entries, self.sort, self.show_hidden, "");
        self.derive();
        let entries = &self.entries;
        self.selected.retain(|&i| !entries[i as usize].gone());
    }

    /// Live update: `removed` names no longer exist, `upserts` were added or changed. Incremental: the
    /// touched indices leave `order` and are merged back, so a 100k folder does not re-sort.
    pub fn apply_changes(&mut self, upserts: Vec<Entry>, removed: &HashSet<Box<str>>) {
        let mut ups: std::collections::HashMap<Box<str>, Entry> = upserts.into_iter().map(|u| (u.name.clone(), u)).collect();
        let mut touched = HashSet::new();
        let entries = Arc::make_mut(&mut self.entries);
        for (i, e) in entries.iter_mut().enumerate() {
            if e.gone() || (ups.is_empty() && removed.is_empty()) {
                continue;
            }
            if let Some(u) = ups.remove(&e.name) {
                *e = u;
                touched.insert(i as u32);
            } else if removed.contains(&e.name) {
                e.flags |= F_GONE;
                touched.insert(i as u32);
            }
        }
        let base = entries.len() as u32;
        entries.extend(ups.into_values());
        let end = entries.len() as u32;
        if !touched.is_empty() {
            self.base.retain(|i| !touched.contains(i));
        }
        let new: Vec<u32> = touched.iter().copied().chain(base..end).filter(|&i| self.visible(&self.entries[i as usize])).collect();
        self.merge(new);
        let entries = &self.entries;
        self.selected.retain(|&i| !entries[i as usize].gone());
        for c in [&mut self.cursor, &mut self.anchor] {
            if c.map(|i| entries[i as usize].gone()).unwrap_or(false) {
                *c = None;
            }
        }
    }

    pub fn index_of_name(&self, name: &str) -> Option<u32> {
        self.entries.iter().position(|e| !e.gone() && &*e.name == name).map(|i| i as u32)
    }

    pub fn position(&self, idx: u32) -> Option<usize> {
        self.order.iter().position(|&i| i == idx)
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        let mut v: Vec<u32> = self.selected.iter().copied().filter(|&i| !self.entries[i as usize].gone()).collect();
        v.sort_by_key(|&i| self.position(i).unwrap_or(usize::MAX));
        v.into_iter().map(|i| self.path_of(i)).collect()
    }

}

pub fn sorted_order(entries: &[Entry], sort: Sort, show_hidden: bool, filter: &str) -> Vec<u32> {
    let mut o: Vec<u32> = (0..entries.len() as u32)
        .filter(|&i| {
            let e = &entries[i as usize];
            !e.gone() && (show_hidden || !e.hidden()) && e.matches(filter)
        })
        .collect();
    o.sort_unstable_by(|&x, &y| compare(&entries[x as usize], &entries[y as usize], sort));
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, dir: bool, size: u64, mtime: i64) -> Entry {
        Entry { name: name.into(), extra: None, size, mtime, kind: Kind::Generic, flags: if dir { F_DIR } else { 0 } | if name.starts_with('.') { F_HIDDEN } else { 0 } }
    }

    #[test]
    fn launchers_show_sort_and_search_by_their_own_name() {
        let launcher = |file: &str, label: &str| Entry { extra: Extra::boxed(None, Some(label.into())), ..e(file, false, 1, 1) };
        let entries = vec![launcher("steam.desktop", "Steam"), e("notes.txt", false, 1, 1), launcher("zz-app.desktop", "Atlas"), e("photo.png", false, 1, 1)];
        assert_eq!(entries[0].shown_name(), "Steam");
        assert_eq!(&*entries[0].name, "steam.desktop", "the file name stays for rename, Properties and file operations");
        assert_eq!(entries[1].shown_name(), "notes.txt");
        let names = |o: Vec<u32>| o.iter().map(|&i| entries[i as usize].shown_name()).collect::<Vec<_>>();
        assert_eq!(names(sorted_order(&entries, Sort::default(), false, "")), ["Atlas", "notes.txt", "photo.png", "Steam"]);
        // the search finds a launcher by what it shows and by its file name
        assert_eq!(names(sorted_order(&entries, Sort::default(), false, "atl")), ["Atlas"]);
        assert_eq!(names(sorted_order(&entries, Sort::default(), false, "zz-app")), ["Atlas"]);
        assert_eq!(Extra::boxed(None, None), None);
    }

    #[test]
    fn natural() {
        let mut v = vec!["file10", "file2", "File1", "a", "B", "file02", "Äpfel", "zebra"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["a", "B", "File1", "file2", "file02", "file10", "zebra", "Äpfel"]);
    }

    #[test]
    fn streaming_merge_equals_full_sort() {
        let mut l = Listing::new("/x".into(), 1, Sort::default(), false);
        let names: Vec<String> = (0..500).map(|i| format!("n{}", (i * 7919) % 1000)).collect();
        for chunk in names.chunks(37) {
            l.append(chunk.iter().enumerate().map(|(k, n)| e(n, k % 5 == 0, 0, 0)).collect());
        }
        let want = sorted_order(&l.entries, l.sort, false, "");
        assert_eq!(l.order, want);
        // folders first
        let first_file = l.order.iter().position(|&i| !l.entry(i).is_dir()).unwrap();
        assert!(l.order[first_file..].iter().all(|&i| !l.entry(i).is_dir()));
    }

    #[test]
    fn hidden_filter_and_live_changes() {
        let mut l = Listing::new("/x".into(), 1, Sort { key: SortKey::Size, ascending: true, folders_first: false }, false);
        l.append(vec![e(".h", false, 1, 0), e("a", false, 10, 0), e("b", false, 20, 0)]);
        assert_eq!(l.order.len(), 2);
        assert_eq!(l.entry(l.order[0]).name.as_ref(), "b", "size sorts biggest first");
        l.show_hidden = true;
        l.refilter();
        assert_eq!(l.order.len(), 3);
        l.set_filter("A");
        assert_eq!(l.order.len(), 1);
        l.set_filter("");
        l.selected.insert(l.index_of_name("a").unwrap());
        let removed: HashSet<Box<str>> = ["a".into()].into_iter().collect();
        l.apply_changes(vec![e("c", false, 5, 0), e("b", false, 1, 0)], &removed);
        assert!(l.selected.is_empty());
        let names: Vec<&str> = l.order.iter().map(|&i| &*l.entry(i).name).collect();
        assert_eq!(names, vec!["c", ".h", "b"]);
    }
}
