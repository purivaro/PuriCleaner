//! What the user asked never to be offered or removed: a list of paths, kept
//! in a file so that it holds after a new scan and after the app is reopened.
//!
//! The file is read each time the list is needed. It is small, and the
//! browser version and the desktop app may both be open. A list that exists
//! but cannot be read is an error, never an empty list: otherwise the very
//! things it protects would be offered again without a word.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Answer to any request that would remove something while the list cannot be read.
pub const UNREADABLE: &str = "exclusions_unreadable";

/// As in tauri.conf.json: the name of the app's data folder.
pub const APP_ID: &str = "com.purivaro.puricleaner";

const FILE: &str = "exclusions.json";
const VERSION: u32 = 1;

/// Where the app keeps what it must remember. Tests get no folder unless they
/// name one, so they never touch the user's own files.
pub fn data_dir() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    if let Some(dir) = std::env::var_os("PURI_DATA_DIR") {
        return Some(dir.into());
    }
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(|d| Path::new(&d).join(APP_ID))
    } else {
        std::env::var_os("HOME").map(|h| Path::new(&h).join("Library/Application Support").join(APP_ID))
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub path: String,
    /// Unix seconds.
    pub added: i64,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    version: u32,
    paths: Vec<Entry>,
}

/// The list as it was when it was read.
#[derive(Default)]
pub struct List {
    pub entries: Vec<Entry>,
}

/// For comparing by whole path components: "/a/b" holds "/a/b/c", not "/a/bc".
/// Neither system tells upper from lower case in file names by default.
fn key(path: &str) -> String {
    let p = if cfg!(windows) { path.replace('\\', "/") } else { path.to_string() };
    format!("{}/", p.trim_end_matches('/').to_lowercase())
}

/// Only when the system is sure: a path it will not let us look at is still there.
fn gone(path: &str) -> bool {
    fs::symlink_metadata(path).is_err_and(|e| matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory))
}

impl List {
    /// `path` is on the list, or inside something that is.
    pub fn holds(&self, path: &Path) -> bool {
        let p = key(&path.to_string_lossy());
        self.entries.iter().any(|e| p.starts_with(&key(&e.path)))
    }

    /// `path` must not be removed: the list holds it, or removing it would
    /// take something on the list along.
    pub fn covers(&self, path: &Path) -> bool {
        let p = key(&path.to_string_lossy());
        self.entries.iter().any(|e| {
            let k = key(&e.path);
            p.starts_with(&k) || (k.starts_with(&p) && !gone(&e.path))
        })
    }
}

/// The list on disk. Without a folder it is empty and cannot be added to.
#[derive(Clone, Default)]
pub struct Exclusions {
    dir: Option<PathBuf>,
}

impl Exclusions {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Exclusions { dir }
    }

    pub fn load(&self) -> Result<List, String> {
        let Some(dir) = &self.dir else { return Ok(List::default()) };
        let text = match fs::read_to_string(dir.join(FILE)) {
            Ok(t) => t,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(List::default()),
            Err(_) => return Err(UNREADABLE.into()),
        };
        match serde_json::from_str::<Stored>(&text) {
            Ok(s) if s.version == VERSION => Ok(List { entries: s.paths }),
            _ => Err(UNREADABLE.into()),
        }
    }

    pub fn add(&self, path: &str, now: i64) -> Result<(), String> {
        let mut list = self.load()?;
        if list.holds(Path::new(path)) {
            return Ok(());
        }
        list.entries.push(Entry { path: path.into(), added: now });
        self.save(list)
    }

    pub fn remove(&self, path: &str) -> Result<(), String> {
        let mut list = self.load()?;
        list.entries.retain(|e| e.path != path);
        self.save(list)
    }

    /// Give up on a list that cannot be read. The file is kept beside the new one.
    pub fn start_over(&self) -> Result<(), String> {
        let dir = self.dir.as_ref().ok_or("no data folder")?;
        fs::rename(dir.join(FILE), dir.join(format!("{FILE}.bak"))).map_err(|e| e.to_string())
    }

    /// Written beside the old file and then put in its place, so a full disk
    /// or a crash leaves the old list and not half of the new one.
    fn save(&self, list: List) -> Result<(), String> {
        let dir = self.dir.as_ref().ok_or("no data folder")?;
        let text = serde_json::to_string_pretty(&Stored { version: VERSION, paths: list.entries }).map_err(|e| e.to_string())?;
        let tmp = dir.join(format!("{FILE}.{}.tmp", std::process::id()));
        let write = || {
            fs::create_dir_all(dir)?;
            let mut f = fs::File::create(&tmp)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
            drop(f);
            fs::rename(&tmp, dir.join(FILE))
        };
        write().map_err(|e| {
            let _ = fs::remove_file(&tmp);
            e.to_string()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::fixtures::temp;

    fn list(paths: &[&Path]) -> List {
        List { entries: paths.iter().map(|p| Entry { path: p.display().to_string(), added: 0 }).collect() }
    }

    #[test]
    fn covers_what_is_in_an_excluded_folder_and_what_holds_it() {
        let root = temp("exclude");
        let kept = root.join("Dev/site/node_modules");
        fs::create_dir_all(&kept).unwrap();
        let l = list(&[&kept]);
        for p in ["Dev/site/node_modules", "Dev/site/node_modules/lib/a.js", "Dev/site", "Dev", "dev/SITE/Node_Modules"] {
            assert!(l.covers(&root.join(p)), "{p}");
        }
        for p in ["Dev/site/node_modules2", "Dev/site/node", "Dev/other", "Dev/site/dist"] {
            assert!(!l.covers(&root.join(p)), "{p}");
        }
        // Holding it is not the same as being held by it.
        assert!(l.holds(&kept.join("lib")) && !l.holds(&root.join("Dev/site")));

        // Once it is gone there is nothing left in the parent to protect.
        fs::remove_dir_all(&kept).unwrap();
        assert!(!l.covers(&root.join("Dev/site")));
        assert!(l.covers(&kept), "but it is still on the list, should it come back");
        assert!(!List::default().covers(&root));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_list_that_cannot_be_read_is_not_an_empty_one() {
        let dir = temp("exclude-broken");
        let ex = Exclusions::new(Some(dir.join("data")));
        assert!(ex.load().unwrap().entries.is_empty(), "nothing was ever excluded");
        ex.add("/a/b", 7).unwrap();
        ex.add("/a/b/c", 8).unwrap();
        assert_eq!(ex.load().unwrap().entries.len(), 1, "what is inside is already covered");
        assert_eq!(fs::read_dir(dir.join("data")).unwrap().count(), 1, "no temporary file stays behind");

        let file = dir.join("data").join(FILE);
        for broken in ["", "{", "[]", r#"{"version":1}"#, r#"{"version":2,"paths":[]}"#] {
            fs::write(&file, broken).unwrap();
            assert_eq!(ex.load().err().as_deref(), Some(UNREADABLE), "{broken:?}");
            assert!(ex.add("/x", 0).is_err() && ex.remove("/x").is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), broken, "it is not written over");
        }
        ex.start_over().unwrap();
        assert!(ex.load().unwrap().entries.is_empty());
        assert!(dir.join("data").join(format!("{FILE}.bak")).exists(), "the old file is kept");

        ex.add("/a/b", 7).unwrap();
        ex.remove("/a/b").unwrap();
        assert!(ex.load().unwrap().entries.is_empty());
        assert!(Exclusions::default().add("/a", 0).is_err(), "a list that cannot be kept says so");
        let _ = fs::remove_dir_all(&dir);
    }
}
