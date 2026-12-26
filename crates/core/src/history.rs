//! What was removed, when, and where it went. Kept on this computer only.
//!
//! One file per run, one JSON object per line: what the run was, then each
//! thing it removed as it goes, then the totals. A run that was cut short
//! (the app was closed, the power went) has no last line, and what it did
//! remove is still there to read.

use std::fs::{self, File};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

/// Older runs are dropped.
const KEEP: usize = 200;

#[derive(Clone, Default)]
pub struct History {
    dir: Option<PathBuf>,
}

/// A run being recorded.
pub struct Run {
    path: Option<PathBuf>,
    file: Option<File>,
    /// Bytes safely in the file.
    written: u64,
    /// Lines that are not. The disk may be full now and have room once
    /// something was removed, so they are tried again with the next line.
    pending: Vec<u8>,
    empty: bool,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// "<milliseconds>-<process id>", the name of the run's file.
fn valid_id(id: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    id.split_once('-').is_some_and(|(a, b)| digits(a) && digits(b))
}

fn started(id: &str) -> u64 {
    id.split('-').next().and_then(|s| s.parse().ok()).unwrap_or(0)
}

impl History {
    /// `dir`: the app's data folder.
    pub fn new(dir: Option<PathBuf>) -> Self {
        History { dir: dir.map(|d| d.join("history")) }
    }

    /// `kind`: clean, uninstall or leftovers. `mode`: trash or delete.
    /// `name`: the disk or the app it was about. Nothing is written before the
    /// first thing was removed or refused to go: a run without one is no history.
    pub fn start(&self, kind: &str, mode: &str, name: Option<&str>) -> Run {
        for id in self.ids().into_iter().skip(KEEP - 1) {
            let _ = fs::remove_file(self.file(&id));
        }
        let ms = now_ms();
        let path = self.dir.is_some().then(|| self.file(&format!("{ms}-{}", std::process::id())));
        let head = json!({ "version": 1, "kind": kind, "mode": mode, "name": name });
        Run { path, file: None, written: 0, pending: format!("{head}\n").into_bytes(), empty: true }
    }

    fn file(&self, id: &str) -> PathBuf {
        self.dir.as_deref().unwrap_or("".as_ref()).join(format!("{id}.jsonl"))
    }

    /// Newest first.
    fn ids(&self) -> Vec<String> {
        let Some(Ok(dir)) = self.dir.as_ref().map(fs::read_dir) else { return Vec::new() };
        let mut ids: Vec<String> = dir
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.strip_suffix(".jsonl").map(String::from))
            .filter(|id| valid_id(id))
            .collect();
        ids.sort_by_key(|id| std::cmp::Reverse(started(id)));
        ids
    }

    fn lines(&self, id: &str) -> Vec<Value> {
        let text = fs::read(self.file(id)).unwrap_or_default();
        String::from_utf8_lossy(&text).lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
    }

    /// Every run with its totals by group, newest first.
    pub fn list(&self) -> Value {
        self.ids().iter().filter_map(|id| summary(id, &self.lines(id))).collect()
    }

    /// Everything one run removed, and what it could not.
    pub fn run(&self, id: &str) -> Result<Value, String> {
        if !valid_id(id) || !self.file(id).exists() {
            return Err("unknown run".into());
        }
        let (errors, items): (Vec<Value>, Vec<Value>) =
            self.lines(id).into_iter().filter(|l| l["path"].is_string()).partition(|l| l["error"].is_string());
        Ok(json!({ "items": items, "errors": errors }))
    }

    pub fn clear(&self) -> Result<(), String> {
        self.ids().iter().try_for_each(|id| fs::remove_file(self.file(id)).map_err(|e| e.to_string()))
    }
}

fn summary(id: &str, lines: &[Value]) -> Option<Value> {
    let head = lines.first().filter(|l| l["kind"].is_string())?;
    let mut groups: Vec<Value> = Vec::new();
    let (mut freed, mut moved, mut count, mut errors) = (0, 0, 0, 0);
    for l in lines.iter().filter(|l| l["path"].is_string()) {
        let size = l["size"].as_u64().unwrap_or(0);
        if l["to"] == "trash" {
            moved += size;
        } else {
            freed += size;
        }
        if l["error"].is_string() {
            errors += 1;
            continue;
        }
        count += 1;
        match groups.iter_mut().find(|g| g["rule"] == l["rule"]) {
            Some(g) => {
                g["count"] = json!(g["count"].as_u64().unwrap_or(0) + 1);
                g["size"] = json!(g["size"].as_u64().unwrap_or(0) + size);
            }
            None => groups.push(json!({ "rule": l["rule"], "th": l["th"], "en": l["en"], "count": 1, "size": size })),
        }
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g["size"].as_u64()));
    Some(json!({
        "id": id, "started": started(id), "kind": head["kind"], "mode": head["mode"], "name": head["name"],
        "finished": lines.last().is_some_and(|l| l["finished"] == true),
        "freed": freed, "moved": moved, "count": count, "errors": errors, "groups": groups,
    }))
}

impl Run {
    /// Something is gone (`to`: "gone") or in the Trash (`to`: "trash").
    /// `title` names its group in Thai and English, where the group has a name.
    pub fn removed(&mut self, rule: &str, title: Option<[&str; 2]>, path: &str, label: Option<&str>, size: u64, to: &str) {
        let [th, en] = title.map_or([None, None], |t| t.map(Some));
        self.line(json!({ "rule": rule, "th": th, "en": en, "path": path, "label": label, "size": size, "to": to }));
    }

    /// Something could not be removed; `size` is what went of it all the same.
    pub fn failed(&mut self, path: &str, why: &str, size: u64) {
        self.line(json!({ "path": path, "error": why, "size": size }));
    }

    /// Whether all of the run is on record.
    pub fn end(mut self) -> bool {
        if self.empty {
            return true;
        }
        self.line(json!({ "finished": true }));
        self.path.is_none() || self.pending.is_empty()
    }

    fn line(&mut self, v: Value) {
        self.empty = false;
        self.pending.extend(format!("{v}\n").into_bytes());
        // Writing over what a failed attempt left, if anything.
        if self.write().is_ok() {
            self.written += self.pending.len() as u64;
            self.pending.clear();
        }
    }

    fn write(&mut self) -> io::Result<()> {
        let Some(path) = &self.path else { return Ok(()) };
        let file = match &mut self.file {
            Some(f) => f,
            None => {
                fs::create_dir_all(path.parent().unwrap_or(path))?;
                self.file.insert(File::options().write(true).create_new(true).open(path)?)
            }
        };
        file.seek(SeekFrom::Start(self.written))?;
        file.write_all(&self.pending)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::fixtures::temp;

    #[test]
    fn a_run_reads_back_as_it_went() {
        let dir = temp("history");
        let h = History::new(Some(dir.clone()));
        assert!(h.start("uninstall", "trash", Some("App")).end());
        assert_eq!(h.list(), json!([]), "nothing happened, so there is nothing to tell");
        let mut run = h.start("clean", "trash", Some("Archive"));
        run.removed("logs", Some(["บันทึก", "Logs"]), "/a/1.log", None, 10, "trash");
        run.removed("logs", Some(["บันทึก", "Logs"]), "/a/2.log", None, 20, "trash");
        run.removed("npm", Some(["แคช", "Cache"]), "/a/npm", Some("npm"), 500, "gone");
        run.failed("/a/busy", "in use", 3);

        // Cut short here, it would still say what went.
        let cut = &h.list()[0];
        assert_eq!((&cut["finished"], &cut["freed"], &cut["moved"], &cut["count"]), (&json!(false), &json!(503), &json!(30), &json!(3)));
        assert!(run.end());
        let r = &h.list()[0];
        assert_eq!((&r["finished"], &r["kind"], &r["mode"], &r["name"], &r["errors"]), (&json!(true), &json!("clean"), &json!("trash"), &json!("Archive"), &json!(1)));
        assert_eq!(r["groups"][0], json!({ "rule": "npm", "th": "แคช", "en": "Cache", "count": 1, "size": 500 }));
        assert_eq!((&r["groups"][1]["count"], &r["groups"][1]["size"]), (&json!(2), &json!(30)));

        let all = h.run(r["id"].as_str().unwrap()).unwrap();
        assert_eq!((all["items"].as_array().unwrap().len(), all["errors"][0]["error"].as_str()), (3, Some("in use")));
        for id in ["", "1", "../exclusions", "1-2/../../x", "9-9"] {
            assert!(h.run(id).is_err(), "{id}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_line_costs_that_line_only_and_old_runs_go() {
        let dir = temp("history-old");
        let h = History::new(Some(dir.clone()));
        let folder = dir.join("history");
        fs::create_dir_all(&folder).unwrap();
        let head = r#"{"version":1,"kind":"clean","mode":"delete","name":null}"#;
        for ms in 1..=KEEP + 5 {
            fs::write(folder.join(format!("{ms}-1.jsonl")), format!("{head}\n{{\"path\":\"/a\",\"si\n{{\"path\":\"/b\",\"size\":7,\"to\":\"gone\"}}\n")).unwrap();
        }
        fs::write(folder.join("notes.jsonl"), "mine").unwrap();
        fs::write(folder.join("300-1.jsonl"), "").unwrap();
        assert_eq!((&h.list()[0]["freed"], &h.list()[0]["count"]), (&json!(7), &json!(1)));

        let mut run = h.start("clean", "delete", None);
        run.removed("logs", None, "/a", None, 1, "gone");
        assert!(run.end());
        let ids = h.ids();
        assert_eq!(ids.len(), KEEP);
        assert!(!ids.contains(&"5-1".to_string()) && ids.contains(&format!("{}-1", KEEP + 5)), "the oldest go first");
        h.clear().unwrap();
        assert_eq!(h.list(), json!([]));
        assert!(folder.join("notes.jsonl").exists(), "only its own files are removed");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn lines_that_could_not_be_written_are_written_later() {
        let dir = temp("history-late");
        // A file where the folder should be: nothing can be written yet.
        fs::write(dir.join("history"), "").unwrap();
        let h = History::new(Some(dir.clone()));
        let mut run = h.start("clean", "delete", None);
        run.removed("logs", None, "/a", None, 1, "gone");
        fs::remove_file(dir.join("history")).unwrap();
        run.removed("logs", None, "/b", None, 2, "gone");
        assert!(run.end());
        assert_eq!((&h.list()[0]["count"], &h.list()[0]["freed"]), (&json!(2), &json!(3)));

        fs::remove_dir_all(dir.join("history")).unwrap();
        fs::write(dir.join("history"), "").unwrap();
        let mut run = h.start("clean", "delete", None);
        run.failed("/a", "in use", 0);
        assert!(!run.end(), "and if it never works, that is told");
        let _ = fs::remove_dir_all(&dir);
    }
}
