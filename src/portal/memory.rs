//! The folder each app last chose in, so its next dialog opens there (when the app does not name a folder itself).
//! `$XDG_STATE_HOME/minice/file-chooser.json`: `{"folders": [[app_id, path], ...]}`, most recent first, at most
//! `MAX` apps. Paths are `rawpath`-encoded. A missing or broken file is an empty memory; a failed write is dropped
//! (the dialog still works, it just opens at home next time).
use super::rawpath;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const MAX: usize = 200;

#[derive(Default, Serialize, Deserialize)]
struct File {
    folders: Vec<(String, String)>,
}

pub struct Memory {
    path: PathBuf,
    lock: Mutex<()>,
}

impl Memory {
    pub fn at(path: PathBuf) -> Memory {
        Memory { path, lock: Mutex::new(()) }
    }

    /// The user's memory file.
    pub fn for_user() -> Memory {
        let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| crate::ops::trash::home_dir().join(".local/state"));
        Memory::at(state.join("minice/file-chooser.json"))
    }

    fn read(&self) -> File {
        std::fs::read(&self.path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn folder(&self, app_id: &str) -> Option<PathBuf> {
        let _g = self.lock.lock().ok()?;
        self.read().folders.into_iter().find(|(a, _)| a == app_id).map(|(_, p)| rawpath::decode(&p))
    }

    pub fn remember(&self, app_id: &str, folder: &Path) {
        let Ok(_g) = self.lock.lock() else { return };
        let mut f = self.read();
        f.folders.retain(|(a, _)| a != app_id);
        f.folders.insert(0, (app_id.to_string(), rawpath::encode(folder)));
        f.folders.truncate(MAX);
        let Ok(text) = serde_json::to_vec(&f) else { return };
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // write a sibling and rename: a crash never leaves half a file
        let tmp = self.path.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::testutil::tempdir;

    #[test]
    fn per_app_most_recent_first_and_capped() {
        let d = tempdir("chooser-memory");
        let m = Memory::at(d.join("state/minice/file-chooser.json"));
        assert_eq!(m.folder("a"), None);
        m.remember("a", Path::new("/x"));
        m.remember("b", Path::new("/y"));
        m.remember("a", Path::new("/z"));
        assert_eq!((m.folder("a"), m.folder("b")), (Some(PathBuf::from("/z")), Some(PathBuf::from("/y"))));
        for i in 0..MAX + 5 {
            m.remember(&format!("app{i}"), Path::new("/w"));
        }
        assert_eq!(m.folder("a"), None, "the oldest apps are dropped");
        assert_eq!(m.folder(&format!("app{}", MAX + 4)), Some(PathBuf::from("/w")));
        std::fs::write(d.join("state/minice/file-chooser.json"), "{broken").unwrap();
        assert_eq!(m.folder("app3"), None, "a broken file is an empty memory");
        m.remember("c", Path::new("/c"));
        assert_eq!(m.folder("c"), Some(PathBuf::from("/c")));
    }
}
