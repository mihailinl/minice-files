//! Tabs: each keeps its own folder and back/forward history (handoff §4). Pure data; the app lists the active tab's
//! folder.
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    history: Vec<PathBuf>,
    pos: usize,
}

impl Tab {
    pub fn new(dir: PathBuf) -> Tab {
        Tab { history: vec![dir], pos: 0 }
    }
    pub fn dir(&self) -> &Path {
        &self.history[self.pos]
    }
    /// Go to a folder: it becomes the newest history entry (forward entries are dropped).
    pub fn visit(&mut self, dir: PathBuf) {
        if dir == self.history[self.pos] {
            return;
        }
        self.history.truncate(self.pos + 1);
        self.history.push(dir);
        self.pos += 1;
    }
    pub fn can_back(&self) -> bool {
        self.pos > 0
    }
    pub fn can_forward(&self) -> bool {
        self.pos + 1 < self.history.len()
    }
    pub fn back(&mut self) -> Option<&Path> {
        self.can_back().then(|| {
            self.pos -= 1;
            self.history[self.pos].as_path()
        })
    }
    pub fn forward(&mut self) -> Option<&Path> {
        self.can_forward().then(|| {
            self.pos += 1;
            self.history[self.pos].as_path()
        })
    }
}

/// The open tabs and which one is active (never empty).
#[derive(Clone, Debug, PartialEq)]
pub struct Tabs {
    pub list: Vec<Tab>,
    pub active: usize,
}

impl Tabs {
    pub fn new(dir: PathBuf) -> Tabs {
        Tabs { list: vec![Tab::new(dir)], active: 0 }
    }
    pub fn cur(&self) -> &Tab {
        &self.list[self.active]
    }
    pub fn cur_mut(&mut self) -> &mut Tab {
        &mut self.list[self.active]
    }
    /// Open a tab after the active one and switch to it.
    pub fn open(&mut self, dir: PathBuf) {
        self.list.insert(self.active + 1, Tab::new(dir));
        self.active += 1;
    }
    /// Close a tab; the last one never closes (false). The neighbour on the right (else left) becomes active when the
    /// active one closes.
    pub fn close(&mut self, i: usize) -> bool {
        if self.list.len() <= 1 || i >= self.list.len() {
            return false;
        }
        self.list.remove(i);
        if i < self.active || self.active >= self.list.len() {
            self.active = self.active.saturating_sub(1);
        }
        true
    }
    pub fn select(&mut self, i: usize) -> bool {
        if i < self.list.len() && i != self.active {
            self.active = i;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn history_per_tab() {
        let mut t = Tabs::new(p("/h"));
        t.cur_mut().visit(p("/h/a"));
        t.cur_mut().visit(p("/h/a/b"));
        assert_eq!(t.cur_mut().back(), Some(p("/h/a").as_path()));
        t.open(p("/d"));
        assert!(!t.cur().can_back(), "a new tab has its own, empty history");
        t.cur_mut().visit(p("/d/x"));
        assert!(t.select(0));
        assert_eq!(t.cur().dir(), Path::new("/h/a"));
        assert!(t.cur().can_forward());
        // visiting drops the forward entries
        t.cur_mut().visit(p("/h/c"));
        assert!(!t.cur().can_forward());
        assert_eq!(t.cur_mut().back(), Some(p("/h/a").as_path()));
        assert_eq!(t.cur_mut().back(), Some(p("/h").as_path()));
        assert_eq!(t.cur_mut().back(), None);
        // visiting the same folder adds nothing
        t.cur_mut().visit(p("/h"));
        assert!(!t.cur().can_back());
    }

    #[test]
    fn closing() {
        let mut t = Tabs::new(p("/a"));
        assert!(!t.close(0), "the last tab stays");
        t.open(p("/b"));
        t.open(p("/c"));
        assert_eq!(t.active, 2);
        assert!(t.close(2));
        assert_eq!((t.active, t.cur().dir()), (1, Path::new("/b")));
        assert!(t.select(0));
        assert!(t.close(1));
        assert_eq!((t.active, t.cur().dir()), (0, Path::new("/a")));
        t.open(p("/b"));
        t.open(p("/c"));
        assert_eq!(t.active, 2);
        assert!(t.close(0), "closing a tab left of the active keeps the same one active");
        assert_eq!(t.cur().dir(), Path::new("/c"));
    }
}
