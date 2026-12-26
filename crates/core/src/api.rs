//! One JSON entry point (`App::call`) shared by the desktop app and the
//! browser server, so both front-ends speak exactly the same protocol.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use serde::Serialize;
use serde_json::{json, Value};

use crate::category::KEYS;
use crate::clean::{self, Mode, ScriptGroup};
use crate::dupes::Stamp;
use crate::exclude::Exclusions;
use crate::history::History;
use crate::rules::{self, Action, Item, Level, Recommendation, VIRTUAL};
use crate::scan::{self, Progress};
use crate::sysinfo::{self, SysInfo};
use crate::tree::Tree;

const TOP_TILES: usize = 48;
const INNER_TILES: usize = 18;

#[derive(Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
enum Phase {
    #[default]
    Idle,
    Scanning,
    Ready,
    Cleaning,
}

#[derive(Default)]
pub(crate) struct State {
    phase: Phase,
    pub(crate) tree: Option<Tree>,
    sys: SysInfo,
    pub(crate) recs: Vec<Recommendation>,
    pub(crate) items: HashMap<u32, (usize, Level)>,
    pub(crate) contains: HashMap<u32, [u64; 2]>,
    started: Option<Instant>,
    scan_ms: u64,
    error: Option<String>,
    /// The last scan was cancelled, so it left no result of its own.
    cancelled: bool,
    /// Result of the last duplicate search on this tree.
    dupes: Vec<crate::dupes::Group>,
    dupes_ran: bool,
    /// Result of the last search against another disk, and that disk's name.
    /// The kept file of every group is on that disk, not in the tree.
    across: Vec<crate::dupes::Group>,
    across_disk: Option<String>,
    /// Smallest "large old file" in bytes, as the user chose; 0 = the default.
    big_min: u64,
    exclusions: Exclusions,
    /// What would be offered if it were not excluded.
    held: Vec<Recommendation>,
    /// The excluded files and folders that are in the tree.
    excluded: HashSet<u32>,
}

/// What must still be true when a duplicate is removed.
#[derive(Clone)]
struct DupeGuard {
    keep: PathBuf,
    keep_stamp: Stamp,
    stamp: Stamp,
}

impl State {
    fn big_min(&self) -> u64 {
        if self.big_min == 0 { rules::BIG_OLD_MIN } else { self.big_min }
    }

    /// A fresh state for a new scan. What the user chose stays.
    fn reset(&mut self) {
        *self = State { big_min: self.big_min, exclusions: self.exclusions.clone(), ..State::default() };
    }

    fn refresh(&mut self) {
        if let Some(tree) = &self.tree {
            let list = self.exclusions.load();
            // Nothing is offered while the app cannot tell what must stay.
            let unreadable = list.is_err();
            let list = list.unwrap_or_default();
            self.recs = rules::recommend(tree, &self.sys, self.big_min(), &list);
            rules::add_duplicates(tree, &mut self.recs, &self.dupes);
            rules::add_across(tree, &mut self.recs, &self.across);
            self.held = rules::hold_back(tree, &mut self.recs, |p| unreadable || list.covers(p));
            self.excluded = list.entries.iter().filter_map(|e| tree.lookup_abs(Path::new(&e.path))).collect();
            self.items = rules::item_index(&self.recs);
            self.contains = rules::containers(tree, &self.recs);
        }
    }

    /// On the exclusion list, or inside something that is.
    pub(crate) fn is_excluded(&self, tree: &Tree, id: u32) -> bool {
        self.excluded.contains(&id) || tree.ancestors(id).any(|a| self.excluded.contains(&a))
    }

    fn item(&self, id: u32) -> Option<&Item> {
        let &(r, _) = self.items.get(&id)?;
        self.recs[r].items.iter().find(|it| it.id == id)
    }

    /// `None` for anything that is not a duplicate. For a duplicate: what to
    /// check right before removing it, or `Err` when removing it together
    /// with `batch` could leave no copy at all.
    fn dupe_guard(&self, id: u32, batch: &[u32]) -> Option<Result<DupeGuard, ()>> {
        let &(r, _) = self.items.get(&id)?;
        if self.recs[r].id == rules::ACROSS {
            // The kept file is on another disk: nothing in `batch` can be it.
            let found = self.across.iter().find_map(|g| g.copies.iter().find(|m| m.id == id).map(|m| (g, m)));
            return Some(found.map(|(g, m)| DupeGuard { keep: g.keep.path.clone(), keep_stamp: g.keep.stamp, stamp: m.stamp }).ok_or(()));
        }
        if self.recs[r].id != rules::DUPLICATES {
            return None;
        }
        let tree = self.tree.as_ref()?;
        let found = self.dupes.iter().find_map(|g| g.copies.iter().find(|m| m.id == id).map(|m| (g, m)));
        Some(match found {
            Some((g, m)) if !batch.iter().any(|&b| tree.is_under(g.keep.id, b)) => {
                Ok(DupeGuard { keep: g.keep.path.clone(), keep_stamp: g.keep.stamp, stamp: m.stamp })
            }
            _ => Err(()),
        })
    }
}

/// A duplicate search in the background.
#[derive(Default)]
struct DupeJob {
    /// Comparing with another disk, rather than within the scanned one.
    across: bool,
    running: bool,
    cancelled: bool,
    prog: Arc<crate::dupes::Progress>,
}

#[derive(Default, Clone, Serialize)]
struct CleanStatus {
    running: bool,
    finished: bool,
    mode: &'static str,
    total: usize,
    done: usize,
    /// Bytes given back to the disk.
    freed: u64,
    /// Bytes moved to the Trash (freed only once it is emptied).
    moved: u64,
    current: String,
    errors: Vec<String>,
    /// The history could not be written, so this run is not (all) in it.
    unrecorded: bool,
}

/// What a scan covers.
#[derive(Clone, PartialEq, Debug)]
enum Target {
    /// The system disk: home plus the system folders.
    Whole,
    /// Another disk: its mount point and name (always one from `volumes::list`).
    Volume(PathBuf, String),
    /// One folder, given when the program was started.
    Folder(PathBuf),
}

impl Target {
    fn kind(&self) -> &'static str {
        match self {
            Target::Whole => "whole",
            Target::Volume(..) => "volume",
            Target::Folder(_) => "folder",
        }
    }

    fn volume_name(&self) -> Option<&str> {
        match self {
            Target::Volume(_, name) => Some(name),
            _ => None,
        }
    }

    /// Another disk that is not connected any more.
    fn gone(&self) -> bool {
        matches!(self, Target::Volume(p, _) if crate::volumes::find(&p.to_string_lossy()).is_none())
    }

    fn path(&self) -> Option<&Path> {
        match self {
            Target::Whole => None,
            Target::Volume(p, _) | Target::Folder(p) => Some(p),
        }
    }
}

pub struct App {
    target: Arc<Mutex<Target>>,
    home: PathBuf,
    state: Arc<Mutex<State>>,
    prog: Arc<Progress>,
    clean: Arc<Mutex<CleanStatus>>,
    dupe: Arc<Mutex<DupeJob>>,
    /// Goes up with every scan, so a search that outlives its tree is dropped.
    generation: Arc<AtomicU64>,
    mem: Mutex<crate::memory::Memory>,
    apps: crate::apps::Apps,
    ai: crate::ai::Ai,
    exclusions: Exclusions,
    history: History,
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn arg_u32(args: &Value, key: &str) -> Option<u32> {
    args.get(key).and_then(Value::as_u64).map(|v| v as u32)
}

fn arg_ids(args: &Value) -> Vec<u32> {
    args.get("items")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_u64).map(|v| v as u32).collect())
        .unwrap_or_default()
}

#[cfg(not(windows))]
pub(crate) fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Why something is still on the disk after a command that reported no error.
pub(crate) fn still_there(thai: bool) -> &'static str {
    if thai {
        "ยังลบไม่หมด บางไฟล์อาจถูกใช้งานอยู่"
    } else {
        "not all of it could be removed. Some files may be in use"
    }
}

/// Why something the user excluded was left alone.
pub(crate) fn excluded_why(thai: bool) -> &'static str {
    if thai {
        "ไม่ได้ลบ เพราะอยู่ในรายการยกเว้น"
    } else {
        "not removed: it is on the exclusion list"
    }
}

/// Why something that disappeared before its turn is not counted as removed.
fn already_gone(thai: bool) -> &'static str {
    if thai {
        "ไม่พบแล้ว อาจถูกลบหรือย้ายไปก่อนหน้านี้"
    } else {
        "it was already gone"
    }
}

/// Add what was just moved to the Trash to the map, item by item, so it can be
/// deleted from there. macOS lets the Trash be read only with Full Disk Access;
/// without it, what was `moved` (bytes, files) is added to the Trash as a whole.
fn show_in_trash(state: &Mutex<State>, trash: &Path, moved: (u64, u64)) {
    let known: Option<(u32, std::collections::HashSet<String>)> = lock(state).tree.as_ref().and_then(|tree| {
        let id = tree.lookup_abs(trash)?;
        Some((id, tree.node(id).children.iter().map(|&c| tree.node(c).name.to_string()).collect()))
    });
    let Some((id, known)) = known else { return };
    let Ok(dir) = std::fs::read_dir(trash) else {
        if let Some(tree) = lock(state).tree.as_mut() {
            let (size, files) = (tree.node(id).size, tree.node(id).files);
            tree.set_size(id, size + moved.0, files + moved.1);
        }
        return;
    };
    let new: Vec<_> = dir
        .flatten()
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .filter(|(name, _)| name != ".DS_Store" && !known.contains(name))
        .map(|(name, path)| (name, path.is_file(), scan::measure_newest(&path)))
        .collect();
    if let Some(tree) = lock(state).tree.as_mut() {
        for (name, is_file, (size, files, newest)) in new {
            tree.add(id, &name, is_file, size, files, newest);
        }
    }
}

/// Start this same program again with administrator rights (UAC), then quit.
#[cfg(windows)]
fn relaunch_admin() -> Result<Value, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let params = std::env::args()
        .skip(1)
        .map(|a| if a.contains(' ') { format!("\"{a}\"") } else { a })
        .collect::<Vec<_>>()
        .join(" ");
    let verb = wide("runas".as_ref());
    let (exe_w, params_w) = (wide(exe.as_os_str()), wide(params.as_ref()));
    const SW_SHOWNORMAL: i32 = 1;
    let r = unsafe {
        ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), exe_w.as_ptr(), params_w.as_ptr(), std::ptr::null(), SW_SHOWNORMAL)
    };
    // Values above 32 mean the new process started; otherwise UAC was declined or it failed.
    if r as isize <= 32 {
        return Err("cancelled".into());
    }
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(400));
        std::process::exit(0);
    });
    Ok(json!({ "relaunched": true }))
}

#[cfg(not(windows))]
fn relaunch_admin() -> Result<Value, String> {
    Err("only on Windows".into())
}

/// PowerShell single-quoted string.
#[cfg(windows)]
pub(crate) fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Delete paths as administrator, after Windows asks (UAC) once.
#[cfg(windows)]
pub(crate) fn admin_remove(paths: &[PathBuf], _thai: bool) -> Result<(), String> {
    let list = paths.iter().map(|p| ps_quote(&p.to_string_lossy())).collect::<Vec<_>>().join(",");
    elevated(&format!("Remove-Item -LiteralPath {list} -Recurse -Force -ErrorAction SilentlyContinue"))
}

/// Run a program as administrator (UAC prompt).
#[cfg(windows)]
fn admin_command(argv: &[String], _thai: bool) -> Result<(), String> {
    let args = argv.iter().map(|a| ps_quote(a)).collect::<Vec<_>>().join(" ");
    elevated(&format!("& {args}; exit $LASTEXITCODE"))
}

/// Run PowerShell code in an elevated, hidden PowerShell and wait for it.
#[cfg(windows)]
fn elevated(inner: &str) -> Result<(), String> {
    // Encode the inner command so no quoting survives two shells.
    let encoded = {
        let utf16: Vec<u8> = inner.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        base64(&utf16)
    };
    // -PassThru + exit: report the elevated command's own exit code.
    let outer = format!(
        "$p = Start-Process powershell -Verb RunAs -Wait -PassThru -WindowStyle Hidden -ArgumentList '-NoProfile','-EncodedCommand','{encoded}'; exit $p.ExitCode"
    );
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &outer])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if msg.contains("canceled") || msg.contains("cancelled") { "cancelled".into() } else { msg })
    }
}

#[cfg(windows)]
fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Delete paths as root, after macOS asks for the admin password once.
#[cfg(not(windows))]
fn admin_remove(paths: &[PathBuf], thai: bool) -> Result<(), String> {
    let list = paths.iter().map(|p| sh_quote(&p.to_string_lossy())).collect::<Vec<_>>().join(" ");
    as_root(&format!("/bin/rm -rf -- {list}"), thai)
}

#[cfg(not(windows))]
fn admin_command(argv: &[String], thai: bool) -> Result<(), String> {
    as_root(&argv.iter().map(|a| sh_quote(a)).collect::<Vec<_>>().join(" "), thai)
}

/// Run a shell command as root through the macOS password dialog.
#[cfg(not(windows))]
pub(crate) fn as_root(cmd: &str, thai: bool) -> Result<(), String> {
    let prompt = if thai {
        "Puri Cleaner ต้องการลบไฟล์ของระบบที่คุณเลือก"
    } else {
        "Puri Cleaner wants to delete the system files you selected."
    };
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!(
        "do shell script \"{}\" with administrator privileges with prompt \"{}\"",
        esc(&cmd),
        esc(prompt)
    );
    let out = Command::new("/usr/bin/osascript").arg("-e").arg(script).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if msg.contains("-128") { "cancelled".into() } else { msg })
    }
}

impl App {
    pub fn new(single: Option<PathBuf>) -> Self {
        Self::with_data(single, crate::exclude::data_dir())
    }

    /// `data`: the folder for what is kept between runs.
    fn with_data(single: Option<PathBuf>, data: Option<PathBuf>) -> Self {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .unwrap_or_else(scan::system_root);
        let (exclusions, history) = (Exclusions::new(data.clone()), History::new(data));
        App {
            apps: crate::apps::Apps::new(home.clone(), exclusions.clone(), history.clone()),
            target: Arc::new(Mutex::new(single.map_or(Target::Whole, Target::Folder))),
            home,
            state: Arc::new(Mutex::new(State { exclusions: exclusions.clone(), ..State::default() })),
            prog: Arc::new(Progress::default()),
            clean: Arc::new(Mutex::new(CleanStatus::default())),
            dupe: Arc::new(Mutex::new(DupeJob::default())),
            generation: Arc::new(AtomicU64::new(0)),
            mem: Mutex::new(crate::memory::Memory::default()),
            ai: crate::ai::Ai::default(),
            exclusions,
            history,
        }
    }

    pub fn call(&self, cmd: &str, args: &Value) -> Result<Value, String> {
        match cmd {
            "scan" => {
                if let Some(target) = args.get("target").and_then(Value::as_str) {
                    self.retarget(target, args.get("volume").and_then(Value::as_str))?;
                }
                self.start_scan()
            }
            "volumes" => Ok(self.volumes()),
            "cancel" => {
                self.prog.cancel.store(true, Relaxed);
                Ok(json!({}))
            }
            "status" => Ok(self.status()),
            "overview" => self.overview(),
            "node" => self.node(arg_u32(args, "id").unwrap_or(0)),
            "recommendations" => Ok(json!(lock(&self.state).recs)),
            "big_min" => self.big_min(args.get("mb").and_then(Value::as_u64)),
            "exclusions" => Ok(self.exclusions()),
            "exclude" => self.exclude(arg_u32(args, "id").ok_or("missing id")?),
            "unexclude" => {
                let path = args.get("path").and_then(Value::as_str).ok_or("missing path")?;
                self.change_exclusions(|ex| ex.remove(path))
            }
            "exclusions_reset" => self.change_exclusions(Exclusions::start_over),
            "history" => Ok(self.history.list()),
            "history_run" => self.history.run(args.get("id").and_then(Value::as_str).ok_or("missing id")?),
            "history_clear" => self.history.clear().map(|()| json!({})),
            "dupes_start" => self.start_dupes(args.get("volume").and_then(Value::as_str)),
            "dupes_status" => Ok(self.dupes_status()),
            "dupes_stop" => {
                lock(&self.dupe).prog.cancel.store(true, Relaxed);
                Ok(json!({}))
            }
            "script" => self.script(&arg_ids(args), args.get("lang").and_then(Value::as_str) != Some("en")),
            "clean" => {
                let mode = match args.get("mode").and_then(Value::as_str) {
                    Some("delete") => Mode::Delete,
                    _ => Mode::Trash,
                };
                let thai = args.get("lang").and_then(Value::as_str) != Some("en");
                self.start_clean(arg_ids(args), mode, thai)
            }
            "reveal" => self.reveal(arg_u32(args, "id").ok_or("missing id")?),
            "relaunch_admin" => relaunch_admin(),
            "memory" => Ok(json!(lock(&self.mem).snapshot())),
            "apps" | "uninstall" | "uninstall_stop" => self.apps.call(cmd, args),
            "ai_status" => Ok(crate::ai::status()),
            "ai_send" => {
                let req: crate::ai::Request = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
                let tools = crate::ai_tools::Tools {
                    state: self.state.clone(),
                    home: self.home.clone(),
                    whole_mac: self.whole(),
                    thai: args.get("lang").and_then(Value::as_str) != Some("en"),
                };
                self.ai.send(req, tools)
            }
            "ai_poll" => self.ai.poll(args.get("turn").and_then(Value::as_u64).ok_or("missing turn")?),
            "ai_stop" => self.ai.stop(args.get("turn").and_then(Value::as_u64).ok_or("missing turn")?),
            "quit_app" => self.quit_app(args.get("key").and_then(Value::as_str).ok_or("missing key")?),
            "open_fda" => {
                #[cfg(target_os = "macos")]
                let _ = Command::new("open")
                    .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles")
                    .spawn();
                Ok(json!({}))
            }
            _ => Err(format!("unknown command: {cmd}")),
        }
    }

    /// Ask an app to quit, then wait a few seconds to see how much RAM came back.
    /// An app that asks "save changes?" is still open afterwards; that is fine.
    fn quit_app(&self, key: &str) -> Result<Value, String> {
        let before = {
            let mut m = lock(&self.mem);
            let before = m.memory_of(key);
            m.quit(key)?;
            before
        };
        let t0 = Instant::now();
        let mut left = before;
        while t0.elapsed() < std::time::Duration::from_secs(6) {
            std::thread::sleep(std::time::Duration::from_millis(300));
            left = lock(&self.mem).memory_of(key);
            if left == 0 {
                break;
            }
        }
        Ok(json!({ "closed": left == 0, "freed": before.saturating_sub(left) }))
    }

    fn whole(&self) -> bool {
        *lock(&self.target) == Target::Whole
    }

    /// (total, free) of the disk the scan is about.
    fn usage(&self, tree: &Tree) -> (u64, u64) {
        crate::disk::usage(if self.whole() { &self.home } else { &tree.root })
    }

    fn volumes(&self) -> Value {
        let target = lock(&self.target).clone();
        json!({
            "target": target.kind(),
            "current": target.path().map(|p| p.display().to_string()),
            "volumes": crate::volumes::list().iter().map(|v| json!({
                "id": v.path.display().to_string(), "name": v.name, "total": v.total, "free": v.free,
            })).collect::<Vec<_>>(),
        })
    }

    /// Point the next scan at the whole computer or at another disk. The
    /// disk must be one this side lists itself: a path is never taken from
    /// the caller as it is. The previous result is dropped, because its
    /// item ids mean nothing in the next tree.
    fn retarget(&self, target: &str, volume: Option<&str>) -> Result<(), String> {
        let next = match target {
            "whole" => Target::Whole,
            "volume" => {
                let v = crate::volumes::find(volume.ok_or("missing volume")?).ok_or("volume_gone")?;
                Target::Volume(v.path, v.name)
            }
            _ => return Err(format!("unknown target: {target}")),
        };
        let mut st = lock(&self.state);
        if matches!(st.phase, Phase::Scanning | Phase::Cleaning) {
            return Err("busy".into());
        }
        *lock(&self.target) = next;
        st.reset();
        self.new_generation();
        Ok(())
    }

    /// What is in memory is about to describe something else: stop and
    /// forget a duplicate search on it.
    fn new_generation(&self) {
        self.generation.fetch_add(1, Relaxed);
        let mut job = lock(&self.dupe);
        job.prog.cancel.store(true, Relaxed);
        job.cancelled = false;
    }

    /// The size from which an old file counts as large; `mb` changes it.
    fn big_min(&self, mb: Option<u64>) -> Result<Value, String> {
        let mut st = lock(&self.state);
        if let Some(mb) = mb {
            if !rules::BIG_OLD_LEVELS.contains(&mb) {
                return Err("unknown size".into());
            }
            // While cleaning, the list being worked through must not change.
            if matches!(st.phase, Phase::Scanning | Phase::Cleaning) || lock(&self.dupe).running {
                return Err("busy".into());
            }
            st.big_min = mb * 1_000_000;
            st.refresh();
        }
        Ok(json!({ "mb": st.big_min() / 1_000_000, "levels": rules::BIG_OLD_LEVELS }))
    }

    /// The exclusion list, latest first, with the size of what the scan saw of it.
    fn exclusions(&self) -> Value {
        let st = lock(&self.state);
        let list = self.exclusions.load();
        let size = |path: &str| st.tree.as_ref().and_then(|t| t.lookup_abs(Path::new(path)).map(|id| t.node(id).size));
        json!({
            "unreadable": list.is_err(),
            "paths": list.unwrap_or_default().entries.iter().rev().map(|e| json!({
                "path": e.path, "name": self.short(&e.path), "added": e.added, "size": size(&e.path),
            })).collect::<Vec<_>>(),
        })
    }

    /// Never offer this file or folder again, nor anything in it or around it.
    fn exclude(&self, id: u32) -> Result<Value, String> {
        let path = {
            let st = lock(&self.state);
            let tree = st.tree.as_ref().ok_or("not scanned yet")?;
            if id >= VIRTUAL {
                st.item(id).ok_or("unknown item")?.path.clone()
            } else if id > 0 && (id as usize) < tree.nodes.len() && !tree.node(id).is_removed() {
                tree.path(id).to_string_lossy().into_owned()
            } else {
                return Err("unknown item".into());
            }
        };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        self.change_exclusions(|ex| ex.add(&path, now))
    }

    fn change_exclusions(&self, change: impl FnOnce(&Exclusions) -> Result<(), String>) -> Result<Value, String> {
        {
            let mut st = lock(&self.state);
            // While cleaning, the list being worked through must not change.
            if matches!(st.phase, Phase::Scanning | Phase::Cleaning) {
                return Err("busy".into());
            }
            change(&self.exclusions)?;
            st.refresh();
        }
        Ok(self.exclusions())
    }

    /// Look for identical files among the user's own files of the last scan.
    ///
    /// With `volume`, the files are compared with that disk instead: it is
    /// only read, and must be one this side lists itself.
    fn start_dupes(&self, volume: Option<&str>) -> Result<Value, String> {
        let other = match volume {
            Some(v) => {
                let v = crate::volumes::find(v).ok_or("volume_gone")?;
                if lock(&self.target).path() == Some(&v.path) {
                    return Err("same disk".into());
                }
                Some(v)
            }
            None => None,
        };
        let st = lock(&self.state);
        if st.phase != Phase::Ready {
            return Err("busy".into());
        }
        let tree = st.tree.as_ref().ok_or("not scanned yet")?;
        let mut job = lock(&self.dupe);
        if job.running {
            return Ok(json!({ "started": false }));
        }
        let files: Vec<(u32, PathBuf)> =
            rules::duplicate_candidates(tree, st.recs.iter().chain(&st.held)).into_iter().map(|id| (id, tree.path(id))).collect();
        let prog = Arc::new(crate::dupes::Progress::default());
        *job = DupeJob { across: other.is_some(), running: true, cancelled: false, prog: prog.clone() };
        let generation = self.generation.load(Relaxed);
        let (state, dupe, current) = (self.state.clone(), self.dupe.clone(), self.generation.clone());
        std::thread::spawn(move || {
            let sets = match &other {
                None => crate::dupes::find(files, &prog),
                Some(v) => {
                    let lens = files.iter().filter_map(|(_, p)| p.symlink_metadata().ok()).map(|m| m.len()).collect();
                    crate::dupes::walk(&v.path, &lens, &prog).and_then(|there| {
                        let mut all = files;
                        all.extend(there.into_iter().map(|p| (crate::dupes::OUTSIDE, p)));
                        prog.files.store(0, Relaxed);
                        crate::dupes::find_across(all, &prog)
                    })
                }
            };
            let mut st = lock(&state);
            let mut job = lock(&dupe);
            if !Arc::ptr_eq(&job.prog, &prog) {
                return;
            }
            job.running = false;
            // A scan that started meanwhile owns the state now.
            let same_tree = current.load(Relaxed) == generation && st.phase != Phase::Scanning;
            match (sets, st.tree.as_ref()) {
                (Some(sets), Some(tree)) if same_tree => {
                    match other {
                        Some(v) => {
                            st.across = crate::dupes::choose_across(tree, sets);
                            st.across_disk = Some(v.name);
                        }
                        None => {
                            st.dupes = crate::dupes::choose(tree, sets);
                            st.dupes_ran = true;
                        }
                    }
                    st.refresh();
                }
                (None, _) if same_tree => job.cancelled = true,
                _ => {}
            }
        });
        Ok(json!({ "started": true }))
    }

    fn dupes_status(&self) -> Value {
        let (ran, copies, size, across) = {
            let st = lock(&self.state);
            let rec = st.recs.iter().find(|r| r.id == rules::DUPLICATES);
            let there = st.recs.iter().find(|r| r.id == rules::ACROSS);
            let across = st.across_disk.as_ref().map(|disk| {
                json!({ "disk": disk, "copies": there.map_or(0, |r| r.items.len()), "size": there.map_or(0, |r| r.size) })
            });
            (st.dupes_ran, rec.map_or(0, |r| r.items.len()), rec.map_or(0, |r| r.size), across)
        };
        let job = lock(&self.dupe);
        json!({
            "running": job.running,
            "mode": if job.across { "across" } else { "within" },
            "across": across,
            "cancelled": job.cancelled,
            "ran": ran,
            "stage": job.prog.stage.load(Relaxed),
            "files": job.prog.files.load(Relaxed),
            "done": job.prog.done.load(Relaxed),
            "total": job.prog.total.load(Relaxed),
            "copies": copies,
            "size": size,
        })
    }

    fn start_scan(&self) -> Result<Value, String> {
        {
            let mut st = lock(&self.state);
            if matches!(st.phase, Phase::Scanning | Phase::Cleaning) {
                return Ok(json!({ "started": false }));
            }
            let target = lock(&self.target).clone();
            if target.gone() {
                // Ejected since the last scan: what is on screen describes
                // a disk that is not there any more.
                st.reset();
                return Err("volume_gone".into());
            }
            st.phase = Phase::Scanning;
            st.started = Some(Instant::now());
            st.error = None;
            st.cancelled = false;
        }
        self.new_generation();
        self.prog.reset();
        let target = lock(&self.target).clone();
        let (state, prog, home) = (self.state.clone(), self.prog.clone(), self.home.clone());
        std::thread::spawn(move || {
            let t0 = Instant::now();
            // Simulator and app details come from other tools; fetch them
            // while the disk walk runs.
            let whole_mac = target == Target::Whole;
            let sys_job = std::thread::spawn(move || sysinfo::gather(whole_mac));
            let is_volume = matches!(target, Target::Volume(..));
            let mut result = scan::scan(target.path(), is_volume, &home, &prog);
            if is_volume {
                // Ejected while it was being read, or the system would not
                // let us in at all: an empty or half-read map is not a result.
                let denied = result.as_ref().is_ok_and(|t| t.node(0).flags & crate::tree::flag::UNREADABLE != 0);
                let why = if target.gone() { Some("volume_gone") } else if denied { Some("volume_unreadable") } else { None };
                if let Some(why) = why {
                    result = Err(std::io::Error::other(why));
                    lock(&state).tree = None;
                }
            }
            // Time the disk walk only, not the wait for DISM / simctl.
            let ms = t0.elapsed().as_millis() as u64;
            if prog.cancel.load(Relaxed) {
                // A half-read map is not a result: folders in it look small
                // and long untouched, so they would be offered for removal.
                // An earlier result of the same target stays.
                let mut st = lock(&state);
                st.cancelled = true;
                st.phase = if st.tree.is_some() { Phase::Ready } else { Phase::Idle };
                return;
            }
            *lock(&prog.current) = "@sysinfo".into();
            let sys = sys_job.join().unwrap_or_default();
            let mut st = lock(&state);
            match result {
                Ok(tree) => {
                    st.tree = Some(tree);
                    st.sys = sys;
                    st.dupes.clear();
                    st.dupes_ran = false;
                    st.across.clear();
                    st.across_disk = None;
                    st.refresh();
                    st.scan_ms = ms;
                }
                Err(e) => st.error = Some(e.to_string()),
            }
            st.phase = if st.tree.is_some() { Phase::Ready } else { Phase::Idle };
        });
        Ok(json!({ "started": true }))
    }

    fn status(&self) -> Value {
        let st = lock(&self.state);
        let target = lock(&self.target).clone();
        json!({
            "target": { "kind": target.kind(), "id": target.path().map(|p| p.display().to_string()), "name": target.volume_name() },
            "phase": st.phase,
            "error": st.error,
            "cancelled": st.cancelled,
            "files": self.prog.files.load(Relaxed),
            "dirs": self.prog.dirs.load(Relaxed),
            "bytes": self.prog.bytes.load(Relaxed),
            "errors": self.prog.errors.load(Relaxed),
            "current": self.short(&lock(&self.prog.current)),
            "waiting": self.prog.waiting_on().iter().map(|p| self.short(p)).collect::<Vec<_>>(),
            "elapsed_ms": st.started.map(|t| t.elapsed().as_millis() as u64).unwrap_or(0),
            "clean": *lock(&self.clean),
        })
    }

    fn short(&self, p: &str) -> String {
        match Path::new(p).strip_prefix(&self.home) {
            Ok(r) => format!("~/{}", r.display()),
            Err(_) => p.to_string(),
        }
    }

    fn overview(&self) -> Result<Value, String> {
        let st = lock(&self.state);
        let tree = st.tree.as_ref().ok_or("not scanned yet")?;
        let (total, free) = self.usage(tree);
        let target = lock(&self.target).clone();
        let root = tree.node(0);
        let mut cats = serde_json::Map::new();
        for (i, k) in KEYS.iter().enumerate() {
            cats.insert(k.to_string(), json!(root.cats[i]));
        }
        Ok(json!({
            "root": tree.display(0),
            "whole_mac": target == Target::Whole,
            "target": target.kind(),
            "volume_name": target.volume_name(),
            "os": std::env::consts::OS,
            "disk_total": total,
            "disk_free": free,
            "scanned": root.size,
            "home_size": tree.node(tree.home_id).size,
            "files": root.files,
            "unreadable": tree.unreadable,
            // Folders anywhere (system ones too) that could not be read.
            "unreadable_all": tree.nodes.iter().filter(|n| n.flags & crate::tree::flag::UNREADABLE != 0).count(),
            "elevated": crate::sysinfo::is_elevated(),
            "scan_ms": st.scan_ms,
            "cats": cats,
        }))
    }

    /// Name shown on a tile: scanned roots in whole-Mac mode get their path.
    fn tile_name(&self, tree: &Tree, id: u32) -> String {
        let n = tree.node(id);
        if self.whole() && n.parent == 0 {
            tree.display(id)
        } else {
            n.name.to_string()
        }
    }

    fn tile(&self, st: &State, tree: &Tree, id: u32, depth: u8) -> Value {
        let n = tree.node(id);
        let rec = st.items.get(&id);
        json!({
            "id": id,
            "name": self.tile_name(tree, id),
            "kind": if n.is_file() { "file" } else { "dir" },
            "size": n.size,
            "files": n.files,
            "cat": KEYS[tree.dominant(id) as usize],
            "status": rec.map(|r| r.1),
            "rec": rec.map(|r| st.recs[r.0].id),
            "contains": st.contains.get(&id),
            "excluded": st.is_excluded(tree, id),
            "children": if depth > 0 && !n.is_file() { self.tiles(st, tree, id, depth - 1, INNER_TILES) } else { vec![] },
        })
    }

    fn tiles(&self, st: &State, tree: &Tree, id: u32, depth: u8, limit: usize) -> Vec<Value> {
        let n = tree.node(id);
        let mut kids: Vec<u32> = n
            .children
            .iter()
            .copied()
            .filter(|&c| !tree.node(c).is_removed() && tree.node(c).size > 0)
            .collect();
        kids.sort_by_key(|&c| std::cmp::Reverse(tree.node(c).size));
        let mut out: Vec<Value> = kids.iter().take(limit).map(|&c| self.tile(st, tree, c, depth)).collect();
        if n.own > 0 {
            out.push(json!({ "kind": "files", "size": n.own, "count": n.own_count, "cat": KEYS[n.cat as usize] }));
        }
        if kids.len() > limit {
            let rest = &kids[limit..];
            let size: u64 = rest.iter().map(|&c| tree.node(c).size).sum();
            out.push(json!({ "kind": "more", "size": size, "count": rest.len(), "cat": KEYS[n.cat as usize] }));
        }
        out.sort_by_key(|v| std::cmp::Reverse(v["size"].as_u64()));
        out
    }

    fn node(&self, id: u32) -> Result<Value, String> {
        let st = lock(&self.state);
        let tree = st.tree.as_ref().ok_or("not scanned yet")?;
        if id as usize >= tree.nodes.len() || tree.node(id).is_removed() {
            return Err("this folder is gone".into());
        }
        let mut crumbs: Vec<Value> = tree
            .ancestors(id)
            .map(|a| json!({ "id": a, "name": self.tile_name(tree, a) }))
            .collect();
        crumbs.reverse();
        crumbs.push(json!({ "id": id, "name": self.tile_name(tree, id) }));
        let n = tree.node(id);
        let rec = st.items.get(&id);
        let mut children = self.tiles(&st, tree, id, 1, TOP_TILES);
        if id == 0 && (self.whole() || tree.volume) {
            // Whatever the disk uses beyond what we could scan: macOS itself,
            // other volumes in the container, snapshots, unreadable folders
            // (on another disk: its trash, its index, the file system itself).
            let (total, free) = self.usage(tree);
            let rest = total.saturating_sub(free).saturating_sub(n.size);
            if rest > 0 {
                children.push(json!({ "kind": "system", "size": rest, "cat": "sys" }));
                children.sort_by_key(|v| std::cmp::Reverse(v["size"].as_u64()));
            }
        }
        Ok(json!({
            "id": id,
            "name": self.tile_name(tree, id),
            "path": tree.display(id),
            "kind": if n.is_file() { "file" } else { "dir" },
            "size": n.size,
            "files": n.files,
            "newest": n.newest,
            "cat": KEYS[tree.dominant(id) as usize],
            "status": rec.map(|r| r.1),
            "rec": rec.map(|r| st.recs[r.0].id),
            "excluded": st.is_excluded(tree, id),
            "whole_mac": self.whole(),
            "crumbs": crumbs,
            "children": children,
        }))
    }

    fn reveal(&self, id: u32) -> Result<Value, String> {
        let path = {
            let st = lock(&self.state);
            let tree = st.tree.as_ref().ok_or("not scanned yet")?;
            if id >= VIRTUAL {
                PathBuf::from(&st.item(id).ok_or("unknown item")?.path)
            } else if (id as usize) < tree.nodes.len() {
                tree.path(id)
            } else {
                return Err("unknown item".into());
            }
        };
        let target = if path.exists() { path } else { path.parent().map(Path::to_path_buf).unwrap_or(path) };
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // explorer wants exactly: /select,"C:\path"
            Command::new("explorer")
                .raw_arg(format!("/select,\"{}\"", target.display()))
                .spawn()
                .map_err(|e| e.to_string())?;
        }
        #[cfg(not(windows))]
        Command::new("open").arg("-R").arg(&target).spawn().map_err(|e| e.to_string())?;
        Ok(json!({}))
    }

    /// The PowerShell line that removes one item.
    #[cfg(windows)]
    fn shell_line(&self, tree: &Tree, it: &Item) -> String {
        let path = |id| self.quoted(&tree.path(id));
        match &it.action {
            Action::Command { argv } => argv.iter().map(|a| if a.contains(' ') { ps_quote(a) } else { a.clone() }).collect::<Vec<_>>().join(" "),
            Action::EmptyRecycleBin => "Clear-RecycleBin -Force".into(),
            Action::AdminCommand { argv } => format!("{}   # Run as administrator", argv.join(" ")),
            Action::Admin => format!("Remove-Item -LiteralPath {} -Recurse -Force   # Run as administrator", path(it.id)),
            Action::Remove | Action::Erase | Action::Finder => format!("Remove-Item -LiteralPath {} -Recurse -Force", path(it.id)),
        }
    }

    /// The shell line that removes one item.
    #[cfg(not(windows))]
    fn shell_line(&self, tree: &Tree, it: &Item) -> String {
        let quote = |p: &Path| self.quoted(p);
        match &it.action {
            Action::Command { argv } => argv.iter().map(|a| if a.contains(' ') { sh_quote(a) } else { a.clone() }).collect::<Vec<_>>().join(" "),
            Action::Admin => format!("sudo rm -rf -- {}", quote(&tree.path(it.id))),
            Action::EmptyRecycleBin => "# (Windows only)".into(),
            Action::AdminCommand { argv } => format!("sudo {}", argv.iter().map(|a| sh_quote(a)).collect::<Vec<_>>().join(" ")),
            Action::Remove | Action::Erase | Action::Finder => format!("rm -rf -- {}", quote(&tree.path(it.id))),
        }
    }

    /// A path as the script's shell reads it, with the home folder as a variable.
    #[cfg(windows)]
    fn quoted(&self, p: &Path) -> String {
        let p = p.to_string_lossy().into_owned();
        let home = self.home.to_string_lossy().into_owned();
        match p.strip_prefix(&home) {
            Some(rest) => format!("\"$env:USERPROFILE{}\"", rest.replace('`', "``").replace('$', "`$").replace('"', "`\"")),
            None => ps_quote(&p),
        }
    }

    #[cfg(not(windows))]
    fn quoted(&self, p: &Path) -> String {
        let s = p.to_string_lossy();
        match s.strip_prefix(&*self.home.to_string_lossy()) {
            Some(rest) => format!("\"$HOME\"{}", sh_quote(rest)),
            None => sh_quote(&s),
        }
    }

    /// The script may run long after the search, so the line itself checks
    /// that the file to keep is still there with the same content.
    fn dupe_line(&self, keep: &Path, copy: &Path) -> String {
        let (k, c) = (self.quoted(keep), self.quoted(copy));
        if cfg!(windows) {
            format!("if ((Test-Path -LiteralPath {k}) -and (Get-FileHash -LiteralPath {k}).Hash -eq (Get-FileHash -LiteralPath {c}).Hash) {{ Remove-Item -LiteralPath {c} -Force }}")
        } else {
            format!("cmp -s -- {k} {c} && rm -f -- {c}")
        }
    }

    fn script(&self, ids: &[u32], thai: bool) -> Result<Value, String> {
        let st = lock(&self.state);
        let tree = st.tree.as_ref().ok_or("not scanned yet")?;
        let list = self.exclusions.load()?;
        let mut groups: Vec<ScriptGroup> = Vec::new();
        for r in &st.recs {
            let items: Vec<(String, u64)> = r
                .items
                .iter()
                .filter(|it| ids.contains(&it.id) && !list.covers(&rules::item_path(tree, it)))
                .filter_map(|it| match st.dupe_guard(it.id, ids) {
                    None => Some((self.shell_line(tree, it), it.size)),
                    Some(Ok(g)) => Some((self.dupe_line(&g.keep, &tree.path(it.id)), it.size)),
                    // Its twin is in the script too: one of them has to stay.
                    Some(Err(())) => None,
                })
                .collect();
            if items.is_empty() {
                continue;
            }
            groups.push(ScriptGroup {
                title: if thai { r.title_th } else { r.title_en },
                command: r.command,
                size: items.iter().map(|i| i.1).sum(),
                items,
            });
        }
        Ok(json!({ "script": clean::script(&groups, thai) }))
    }

    fn start_clean(&self, ids: Vec<u32>, mode: Mode, thai: bool) -> Result<Value, String> {
        struct Job {
            id: u32,
            path: PathBuf,
            size: u64,
            files: u64,
            action: Action,
            dupe: Option<Result<DupeGuard, ()>>,
            label: Option<String>,
            rule: &'static str,
            title: [&'static str; 2],
        }
        let jobs: Vec<Job> = {
            let mut st = lock(&self.state);
            if st.phase != Phase::Ready {
                return Err("busy".into());
            }
            self.exclusions.load()?;
            let tree = st.tree.as_ref().ok_or("not scanned yet")?;
            let mut jobs = Vec::new();
            for &id in &ids {
                // Only things this app itself recommended can be removed.
                let Some(it) = st.item(id) else { continue };
                let rec = &st.recs[st.items[&id].0];
                let path = rules::item_path(tree, it);
                if id < VIRTUAL {
                    // Never a scanned root (home, /Library, ...) or anything above one.
                    let n = tree.node(id);
                    if id == 0 || n.parent == 0 || path == self.home || !path.starts_with(&tree.root) {
                        continue;
                    }
                }
                let files = if id < VIRTUAL { tree.node(id).files } else { 0 };
                jobs.push(Job { id, path, size: it.size, files, action: it.action.clone(), dupe: st.dupe_guard(id, &ids), label: it.label.clone(), rule: rec.id, title: [rec.title_th, rec.title_en] });
            }
            if jobs.is_empty() {
                return Err("nothing to clean".into());
            }
            st.phase = Phase::Cleaning;
            jobs
        };
        *lock(&self.clean) = CleanStatus {
            running: true,
            mode: if mode == Mode::Trash { "trash" } else { "delete" },
            total: jobs.len(),
            ..Default::default()
        };
        let (state, status, home, whole_mac) = (self.state.clone(), self.clean.clone(), self.home.clone(), self.whole());
        let target = lock(&self.target).clone();
        let (exclusions, history) = (self.exclusions.clone(), self.history.clone());
        std::thread::spawn(move || {
            let mut run = history.start("clean", lock(&status).mode, target.volume_name());
            let mut removed = Vec::new();
            let mut partial = Vec::new();
            let mut moved = (0u64, 0u64);
            // Read again before each removal: the list may have changed since
            // these items were offered, in another window of this app.
            let stays = |j: &Job| exclusions.load().map_or(true, |list| list.covers(&j.path));
            let gone = |j: &Job| {
                j.id < VIRTUAL && j.path.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            };
            let leave = |j: &Job, why: &str, run: &mut crate::history::Run| {
                run.failed(&j.path.to_string_lossy(), why, 0);
                let mut cs = lock(&status);
                cs.errors.push(format!("{}: {why}", j.path.display()));
                cs.done += 1;
            };

            // System-owned items: one password prompt for all of them.
            let mut admin: Vec<&Job> = jobs.iter().filter(|j| j.action == Action::Admin).collect();
            admin.retain(|j| {
                let why = if stays(j) {
                    excluded_why(thai)
                } else if gone(j) {
                    removed.push(j.id);
                    already_gone(thai)
                } else {
                    return true;
                };
                leave(j, why, &mut run);
                false
            });
            if !admin.is_empty() {
                lock(&status).current = admin[0].path.display().to_string();
                let paths: Vec<PathBuf> = admin.iter().map(|j| j.path.clone()).collect();
                let result = admin_remove(&paths, thai);
                for j in &admin {
                    if j.path.symlink_metadata().is_err() {
                        removed.push(j.id);
                        run.removed(j.rule, Some(j.title), &j.path.to_string_lossy(), j.label.as_deref(), j.size, "gone");
                        lock(&status).freed += j.size;
                    } else {
                        // The command can succeed and still skip files in use.
                        let why = result.as_ref().err().map_or(still_there(thai), String::as_str);
                        let (left, left_files) = scan::measure(&j.path);
                        if left < j.size {
                            partial.push((j.id, left, left_files));
                        }
                        run.failed(&j.path.to_string_lossy(), why, j.size.saturating_sub(left));
                        let mut cs = lock(&status);
                        cs.freed += j.size.saturating_sub(left);
                        cs.errors.push(format!("{}: {why}", j.path.display()));
                    }
                    lock(&status).done += 1;
                }
            }

            for j in jobs.iter().filter(|j| j.action != Action::Admin) {
                lock(&status).current = j.path.display().to_string();
                // A duplicate goes only while the file it duplicates is
                // still there and neither has changed since they were read.
                let why = match &j.dupe {
                    _ if stays(j) => Some(excluded_why(thai)),
                    _ if gone(j) => {
                        removed.push(j.id);
                        Some(already_gone(thai))
                    }
                    None => None,
                    Some(Err(())) => Some(if thai {
                        "ไม่ได้ลบ เพราะไฟล์ที่เหมือนกันถูกเลือกให้ลบด้วย จะไม่เหลือสำเนาเลย"
                    } else {
                        "not removed: the identical file was selected too, and no copy would be left"
                    }),
                    Some(Ok(g)) if Stamp::of(&g.keep).is_none() => Some(if thai {
                        "ไม่ได้ลบ เพราะไม่พบไฟล์ที่เก็บไว้ ดิสก์ของไฟล์นั้นอาจถูกถอดออก"
                    } else {
                        "not removed: the kept file was not found. Its disk may have been disconnected"
                    }),
                    Some(Ok(g)) if Stamp::of(&g.keep) != Some(g.keep_stamp) || Stamp::of(&j.path) != Some(g.stamp) => {
                        Some(if thai {
                            "ไม่ได้ลบ เพราะไฟล์นี้หรือไฟล์ที่เหมือนกันเปลี่ยนไปหลังการค้นหา ให้ค้นหาไฟล์ซ้ำใหม่"
                        } else {
                            "not removed: this file or its twin changed after the search. Search for duplicates again"
                        })
                    }
                    Some(Ok(_)) => None,
                };
                if let Some(why) = why {
                    leave(j, why, &mut run);
                    continue;
                }
                let result = match &j.action {
                    Action::Command { argv } => Command::new(&argv[0])
                        .args(&argv[1..])
                        .output()
                        .map_err(|e| e.to_string())
                        .and_then(|o| {
                            if o.status.success() {
                                Ok(())
                            } else {
                                Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
                            }
                        }),
                    Action::Finder => clean::trash_with_finder(&j.path),
                    Action::EmptyRecycleBin => crate::disk::empty_recycle_bin(),
                    // A tool can report success and still leave files behind; check.
                    Action::AdminCommand { argv } => admin_command(argv, thai).and_then(|()| {
                        if j.id < VIRTUAL && j.path.symlink_metadata().is_ok() {
                            Err("still there after the command".into())
                        } else {
                            Ok(())
                        }
                    }),
                    Action::Erase => clean::remove(&j.path, Mode::Delete),
                    _ => clean::remove(&j.path, mode),
                };
                let to_trash = matches!(j.action, Action::Finder) || (j.action == Action::Remove && mode == Mode::Trash);
                match result {
                    Ok(()) => {
                        removed.push(j.id);
                        let to = if to_trash { "trash" } else { "gone" };
                        run.removed(j.rule, Some(j.title), &j.path.to_string_lossy(), j.label.as_deref(), j.size, to);
                        if to_trash {
                            moved.0 += j.size;
                            moved.1 += j.files;
                            lock(&status).moved += j.size;
                        } else {
                            lock(&status).freed += j.size;
                        }
                    }
                    Err(e) => {
                        let mut went = 0;
                        if j.id < VIRTUAL {
                            // Something may still have been deleted; measure what is left.
                            let (left, left_files) = scan::measure(&j.path);
                            if !to_trash {
                                went = j.size.saturating_sub(left);
                                lock(&status).freed += went;
                            }
                            if j.path.symlink_metadata().is_err() {
                                removed.push(j.id);
                            } else {
                                partial.push((j.id, left, left_files));
                            }
                        }
                        run.failed(&j.path.to_string_lossy(), &e, went);
                        lock(&status).errors.push(format!("{}: {e}", j.path.display()));
                    }
                }
                lock(&status).done += 1;
            }

            let recorded = run.end();
            let sys = sysinfo::gather(whole_mac);
            let mut st = lock(&state);
            st.sys = sys;
            if let Some(tree) = st.tree.as_mut() {
                for id in removed.into_iter().filter(|&id| id < VIRTUAL) {
                    tree.remove(id);
                }
                for (id, left, files) in partial {
                    tree.set_size(id, left, files);
                }
            }
            if moved.0 > 0 {
                drop(st); // measuring takes a while, and the UI keeps asking for the status
                show_in_trash(&state, &home.join(".Trash"), moved);
                st = lock(&state);
            }
            st.refresh();
            st.phase = Phase::Ready;
            let mut cs = lock(&status);
            cs.unrecorded = !recorded;
            cs.running = false;
            cs.finished = true;
            cs.current.clear();
        });
        Ok(json!({ "started": true }))
    }
}

#[cfg(test)]
mod target_tests {
    use super::*;

    /// A scan target is only ever a disk this side lists itself.
    #[test]
    fn a_path_that_is_not_a_listed_disk_is_refused() {
        let app = App::new(None);
        for path in ["/", "/Users", "/Volumes", "/Volumes/../Users", "C:\\", "C:\\Users"] {
            let err = app.call("scan", &json!({ "target": "volume", "volume": path })).unwrap_err();
            assert_eq!(err, "volume_gone", "{path}");
        }
        assert!(app.call("scan", &json!({ "target": "folder", "volume": "/Users" })).is_err());
        assert!(app.whole(), "the target did not change");
        assert_eq!(app.call("status", &json!({})).unwrap()["phase"], "idle", "and nothing was scanned");
    }
}

#[cfg(test)]
mod dupe_tests {
    use super::*;
    use crate::rules::fixtures::*;

    fn wait(app: &App, what: &str) {
        for _ in 0..600 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            let done = match what {
                "dupes" => app.call("dupes_status", &json!({})).unwrap()["running"] == false,
                _ => app.call("status", &json!({})).unwrap()["phase"] == "ready",
            };
            if done {
                return;
            }
        }
        panic!("{what} did not finish");
    }

    /// Three identical old files and one different, scanned and searched.
    fn searched(tag: &str) -> (PathBuf, App) {
        let root = temp(tag);
        big(&root.join("Movies/talk.mov"), 1, 400);
        big(&root.join("Desktop/talk copy.mov"), 1, 400);
        big(&root.join("Downloads/talk.mov"), 1, 400);
        big(&root.join("Movies/other.mov"), 2, 400);
        let app = App::new(Some(root.clone()));
        assert!(app.call("dupes_start", &json!({})).is_err(), "nothing to search before a scan");
        app.call("scan", &json!({})).unwrap();
        wait(&app, "scan");
        assert_eq!(app.call("dupes_status", &json!({})).unwrap()["ran"], false);
        app.call("dupes_start", &json!({})).unwrap();
        wait(&app, "dupes");
        (root, app)
    }

    fn items(app: &App, rule: &str) -> Vec<Value> {
        let recs = app.call("recommendations", &json!({})).unwrap();
        recs.as_array().unwrap().iter().filter(|r| r["id"] == rule).flat_map(|r| r["items"].as_array().unwrap().clone()).collect()
    }

    #[test]
    fn the_size_of_a_large_file_can_be_chosen() {
        let (root, app) = searched("bigmin");
        assert_eq!(items(&app, "big-old").len(), 2, "at the size the tests start with");
        assert!(app.call("big_min", &json!({ "mb": 7 })).is_err(), "only the sizes on offer");

        // The test files are a few megabytes: none is over 50 MB.
        assert_eq!(app.call("big_min", &json!({ "mb": 50 })).unwrap()["mb"], 50);
        assert!(items(&app, "big-old").is_empty());
        assert_eq!(items(&app, "duplicates").len(), 2, "the duplicates found stay");

        // The choice outlives a new scan.
        app.call("scan", &json!({})).unwrap();
        wait(&app, "scan");
        assert_eq!(app.call("big_min", &json!({})).unwrap()["mb"], 50);
        assert!(items(&app, "big-old").is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// As a search against another disk would leave it: `there` holds the
    /// same content as the file in the tree that ends with `ends`.
    fn found_across(app: &App, there: &Path, ends: &str) {
        let mut st = lock(&app.state);
        let tree = st.tree.as_ref().unwrap();
        let id = rules::user_files(tree).into_iter().find(|&c| tree.path(c).ends_with(ends)).unwrap();
        let here = tree.path(id);
        let member = |id, path: &Path| crate::dupes::Member { id, path: path.to_path_buf(), stamp: Stamp::of(path).unwrap() };
        st.across = vec![crate::dupes::Group { keep: member(crate::dupes::OUTSIDE, there), copies: vec![member(id, &here)] }];
        st.across_disk = Some("Archive".into());
        st.refresh();
    }

    #[test]
    fn a_file_another_disk_holds_is_removed_only_while_that_file_is_there() {
        let (root, app) = searched("across");
        let disk = temp("across-disk");
        let there = disk.join("Talks/talk.mov");
        big(&there, 1, 400);
        found_across(&app, &there, "Movies/talk.mov");
        // Movies/talk.mov is the kept file of the copies in this tree, and
        // is itself a copy of the file on the other disk.
        let across = items(&app, "duplicates-across");
        assert_eq!(across.len(), 1);
        assert!(text(&across[0]["path"]).ends_with("Movies/talk.mov"));
        assert!(text(&across[0]["keep"]).ends_with("Talks/talk.mov"));
        assert_eq!(items(&app, "duplicates").len(), 2, "a copy is listed once");
        assert_eq!(app.call("dupes_status", &json!({})).unwrap()["across"]["copies"], 1);

        // Selected together with its own copies: those must stay, or the
        // other disk would hold the only one left without the user knowing.
        let kept = across[0]["id"].as_u64().unwrap();
        let mut ids: Vec<u64> = items(&app, "duplicates").iter().map(|it| it["id"].as_u64().unwrap()).collect();
        ids.push(kept);
        let errors = clean(&app, &ids);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(!root.join("Movies/talk.mov").exists(), "the other disk has it");
        assert!(root.join("Desktop/talk copy.mov").exists() && root.join("Downloads/talk.mov").exists());
        assert!(there.exists(), "the other disk is never written to");

        // The disk is gone: nothing that relies on it is removed.
        found_across(&app, &there, "Desktop/talk copy.mov");
        std::fs::remove_dir_all(&disk).unwrap();
        let id = items(&app, "duplicates-across")[0]["id"].as_u64().unwrap();
        let errors = clean(&app, &[id]);
        assert!(errors.len() == 1 && errors[0].contains("disconnected"), "{errors:?}");
        assert!(root.join("Desktop/talk copy.mov").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// With `/` on every system.
    fn text(v: &Value) -> String {
        v.as_str().unwrap().replace('\\', "/")
    }

    fn id_of(items: &[Value], ends: &str) -> u64 {
        items.iter().find(|it| text(&it["path"]).ends_with(ends)).unwrap_or_else(|| panic!("no {ends}"))["id"].as_u64().unwrap()
    }

    fn clean(app: &App, ids: &[u64]) -> Vec<String> {
        app.call("clean", &json!({ "items": ids, "mode": "delete", "lang": "en" })).unwrap();
        wait(app, "clean");
        let st = app.call("status", &json!({})).unwrap();
        st["clean"]["errors"].as_array().unwrap().iter().map(|e| e.as_str().unwrap().to_string()).collect()
    }

    /// `root` scanned by an app that remembers things in `data`.
    fn remembering(root: &Path, data: &Path) -> App {
        let app = App::with_data(Some(root.to_path_buf()), Some(data.to_path_buf()));
        app.call("scan", &json!({})).unwrap();
        wait(&app, "scan");
        app
    }

    fn names(app: &App, rule: &str) -> Vec<String> {
        let mut v: Vec<String> = items(app, rule).iter().map(|it| text(&it["path"]).rsplit("Movies/").next().unwrap().to_string()).collect();
        v.sort();
        v
    }

    #[test]
    fn what_the_user_excluded_is_never_offered_or_removed() {
        let (root, data) = (temp("exclude-api"), temp("exclude-api-data"));
        for (i, name) in ["a.mov", "b.mov", "trip/c.mov", "trip/d.mov"].iter().enumerate() {
            big(&root.join("Movies").join(name), i as u8, 400);
        }
        let app = remembering(&root, &data);
        let a = id_of(&items(&app, "big-old"), "Movies/a.mov");
        let c = id_of(&items(&app, "big-old"), "trip/c.mov");
        assert_eq!(names(&app, "big-old"), ["a.mov", "b.mov", "trip/c.mov", "trip/d.mov"]);
        let left = app.call("exclude", &json!({ "id": a })).unwrap();
        assert!(text(&left["paths"][0]["path"]).ends_with("Movies/a.mov") && left["paths"][0]["size"].as_u64().unwrap() > 0, "{left}");
        let trip = lock(&app.state).tree.as_ref().unwrap().lookup("Movies/trip").unwrap();
        app.call("exclude", &json!({ "id": trip })).unwrap();
        assert_eq!(names(&app, "big-old"), ["b.mov"]);
        let recs = app.call("recommendations", &json!({})).unwrap();
        assert_eq!(recs[0]["size"], recs[0]["items"][0]["size"], "nor counted");
        let node = app.call("node", &json!({ "id": trip })).unwrap();
        assert!(node["excluded"] == true && node["children"][0]["excluded"] == true, "{node}");

        // Asked for by id all the same: the caller is not trusted with this.
        assert!(app.call("clean", &json!({ "items": [a, c], "mode": "delete", "lang": "en" })).is_err());
        assert!(!app.call("script", &json!({ "items": [a, c] })).unwrap()["script"].as_str().unwrap().contains(".mov"));
        for id in [json!(0), json!(9_999_999), json!(VIRTUAL)] {
            assert!(app.call("exclude", &json!({ "id": id })).is_err(), "{id}");
        }

        // It holds after a new scan and after the app is reopened.
        app.call("scan", &json!({})).unwrap();
        wait(&app, "scan");
        assert_eq!(names(&app, "big-old"), ["b.mov"]);
        let app = remembering(&root, &data);
        assert_eq!(names(&app, "big-old"), ["b.mov"]);

        // Another window of the app adds to the list after this one offered b.
        let b = id_of(&items(&app, "big-old"), "Movies/b.mov");
        Exclusions::new(Some(data.clone())).add(&root.join("Movies/b.mov").to_string_lossy(), 0).unwrap();
        assert!(!app.call("script", &json!({ "items": [b] })).unwrap()["script"].as_str().unwrap().contains("b.mov"));
        let errors = clean(&app, &[b]);
        assert!(errors.len() == 1 && errors[0].contains("exclusion list"), "{errors:?}");
        assert!(root.join("Movies/b.mov").exists());

        // And back again.
        for e in app.call("exclusions", &json!({})).unwrap()["paths"].as_array().unwrap() {
            app.call("unexclude", &json!({ "path": e["path"] })).unwrap();
        }
        assert_eq!(names(&app, "big-old"), ["a.mov", "b.mov", "trip/c.mov", "trip/d.mov"]);
        let _ = (std::fs::remove_dir_all(&root), std::fs::remove_dir_all(&data));
    }

    #[test]
    fn a_folder_that_holds_something_excluded_is_not_offered() {
        let (root, data) = (temp("exclude-parent"), temp("exclude-parent-data"));
        for dir in ["Dev/one", "Dev/two"] {
            big(&root.join(dir).join("node_modules/lib/index.node"), 1, 100);
            std::fs::write(root.join(dir).join("package.json"), "{}").unwrap();
            age(&root.join(dir).join("package.json"), 100);
        }
        let app = remembering(&root, &data);
        assert_eq!(items(&app, "idle-deps").len(), 2);
        let inside = lock(&app.state).tree.as_ref().unwrap().lookup("Dev/one/node_modules/lib/index.node").unwrap();
        app.call("exclude", &json!({ "id": inside })).unwrap();
        let left = items(&app, "idle-deps");
        assert!(left.len() == 1 && text(&left[0]["path"]).ends_with("Dev/two/node_modules"), "{left:?}");
        let _ = (std::fs::remove_dir_all(&root), std::fs::remove_dir_all(&data));
    }

    #[test]
    fn nothing_is_offered_while_the_exclusions_cannot_be_read() {
        let (root, data) = (temp("exclude-bad"), temp("exclude-bad-data"));
        big(&root.join("Movies/a.mov"), 1, 400);
        big(&root.join("Movies/b.mov"), 2, 400);
        let app = remembering(&root, &data);
        let ids: Vec<u64> = items(&app, "big-old").iter().map(|it| it["id"].as_u64().unwrap()).collect();
        app.call("exclude", &json!({ "id": ids[0] })).unwrap();
        std::fs::write(data.join("exclusions.json"), "{\"version\":1,\"pa").unwrap();
        let args = json!({ "items": ids, "mode": "delete" });
        assert_eq!(app.call("clean", &args).unwrap_err(), crate::exclude::UNREADABLE);
        assert_eq!(app.call("script", &args).unwrap_err(), crate::exclude::UNREADABLE);
        assert_eq!(app.call("exclude", &json!({ "id": ids[1] })).unwrap_err(), crate::exclude::UNREADABLE);

        let app = remembering(&root, &data);
        assert_eq!(app.call("recommendations", &json!({})).unwrap(), json!([]));
        assert_eq!(app.call("exclusions", &json!({})).unwrap()["unreadable"], true);
        assert_eq!(app.call("exclusions_reset", &json!({})).unwrap()["unreadable"], false);
        assert_eq!(items(&app, "big-old").len(), 2);
        assert!(root.join("Movies/a.mov").exists() && root.join("Movies/b.mov").exists());
        let _ = (std::fs::remove_dir_all(&root), std::fs::remove_dir_all(&data));
    }

    /// What a search reads must not depend on the exclusions, or a file would
    /// be offered twice once they are lifted: alone, and as what another rule offers.
    #[test]
    fn a_search_made_with_exclusions_is_right_without_them() {
        let (root, data) = (temp("exclude-dupes"), temp("exclude-dupes-data"));
        big(&root.join("Movies/talk.mov"), 1, 400);
        big(&root.join("Desktop/talk copy.mov"), 1, 400);
        big(&root.join("Documents/talk copy.mov"), 1, 400);
        big(&root.join("Downloads/setup.dmg"), 1, 400);
        let app = remembering(&root, &data);
        app.call("exclude", &json!({ "id": items(&app, "installers")[0]["id"] })).unwrap();
        app.call("dupes_start", &json!({})).unwrap();
        wait(&app, "dupes");
        assert_eq!(items(&app, "duplicates").len(), 2);
        app.call("exclude", &json!({ "id": id_of(&items(&app, "duplicates"), "Desktop/talk copy.mov") })).unwrap();
        assert_eq!(items(&app, "duplicates").len(), 1, "an excluded copy is not offered either");
        for e in app.call("exclusions", &json!({})).unwrap()["paths"].as_array().unwrap() {
            app.call("unexclude", &json!({ "path": e["path"] })).unwrap();
        }
        let recs = app.call("recommendations", &json!({})).unwrap();
        let mut ids: Vec<u64> = recs.as_array().unwrap().iter().flat_map(|r| r["items"].as_array().unwrap()).map(|it| it["id"].as_u64().unwrap()).collect();
        let all = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!((ids.len(), all), (4, 4), "{recs}");
        let _ = (std::fs::remove_dir_all(&root), std::fs::remove_dir_all(&data));
    }

    #[test]
    fn a_clean_up_is_kept_in_the_history() {
        let (root, data) = (temp("history-api"), temp("history-api-data"));
        big(&root.join("Movies/a.mov"), 1, 400);
        big(&root.join("Movies/b.mov"), 2, 400);
        let app = remembering(&root, &data);
        assert_eq!(app.call("history", &json!({})).unwrap(), json!([]));
        let list = items(&app, "big-old");
        // One of them is gone before its turn comes.
        std::fs::remove_file(root.join("Movies/b.mov")).unwrap();
        let errors = clean(&app, &[id_of(&list, "a.mov"), id_of(&list, "b.mov")]);
        assert!(errors.len() == 1 && errors[0].contains("already gone"), "{errors:?}");
        let freed = app.call("status", &json!({})).unwrap()["clean"]["freed"].clone();
        assert_eq!(freed, list[0]["size"], "only what this clean-up removed itself");
        assert_eq!(items(&app, "big-old").len(), 0, "neither is offered again");

        let app = App::with_data(Some(root.clone()), Some(data.clone()));
        let runs = app.call("history", &json!({})).unwrap();
        assert_eq!(runs.as_array().unwrap().len(), 1, "{runs}");
        let r = &runs[0];
        assert_eq!((&r["finished"], &r["mode"], &r["count"], &r["errors"]), (&json!(true), &json!("delete"), &json!(1), &json!(1)));
        assert_eq!((&r["groups"][0]["rule"], &r["groups"][0]["size"]), (&json!("big-old"), &list[0]["size"]));
        assert_eq!((&r["freed"], &r["moved"]), (&freed, &json!(0)), "as the clean-up itself reported");
        let run = app.call("history_run", &json!({ "id": r["id"] })).unwrap();
        assert!(text(&run["items"][0]["path"]).ends_with("Movies/a.mov"), "{run}");
        app.call("history_clear", &json!({})).unwrap();
        assert_eq!(app.call("history", &json!({})).unwrap(), json!([]));
        let _ = (std::fs::remove_dir_all(&root), std::fs::remove_dir_all(&data));
    }

    #[test]
    fn copies_are_listed_with_the_file_that_stays() {
        let (root, app) = searched("api-dupes");
        let st = app.call("dupes_status", &json!({})).unwrap();
        assert_eq!((&st["ran"], &st["copies"]), (&json!(true), &json!(2)), "{st}");
        let dupes = items(&app, "duplicates");
        assert_eq!(dupes.len(), 2);
        for it in &dupes {
            assert!(text(&it["keep"]).ends_with("Movies/talk.mov"), "{it}");
            assert!(!text(&it["path"]).ends_with("Movies/talk.mov"));
        }
        // A copy is listed once: as a duplicate, not also as a large old file.
        let old = items(&app, "big-old");
        let mut names: Vec<String> = old.iter().map(|it| text(&it["path"]).rsplit('/').next().unwrap().to_string()).collect();
        names.sort();
        assert_eq!(names, ["other.mov", "talk.mov"]);

        // Removing both copies leaves the kept file, and the list empties.
        let ids: Vec<u64> = dupes.iter().map(|it| it["id"].as_u64().unwrap()).collect();
        assert!(clean(&app, &ids).is_empty());
        assert!(root.join("Movies/talk.mov").exists());
        assert!(!root.join("Desktop/talk copy.mov").exists() && !root.join("Downloads/talk.mov").exists());
        assert!(items(&app, "duplicates").is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_script_checks_the_kept_file_too() {
        let (root, app) = searched("api-dupes-script");
        let dupes = items(&app, "duplicates");
        // The script compares each copy with the kept file before removing it,
        // and leaves the copy out when the kept file is in the script too.
        let script = |ids: &[u64]| app.call("script", &json!({ "items": ids, "lang": "en" })).unwrap()["script"].as_str().unwrap().to_string();
        let copy = id_of(&dupes, "Desktop/talk copy.mov");
        let both = script(&[copy, id_of(&items(&app, "big-old"), "Movies/talk.mov")]);
        assert!(!both.contains("talk copy.mov") && both.contains("talk.mov"), "{both}");
        let line = script(&[copy]).lines().find(|l| l.contains("talk copy.mov")).unwrap().to_string();
        assert!(line.contains(if cfg!(windows) { "Get-FileHash" } else { "cmp -s -- " }) && line.contains("talk.mov"), "{line}");
        #[cfg(unix)]
        {
            // Run it for real: nothing goes while the files differ, the copy goes when they match.
            let run = |l: &str| std::process::Command::new("/bin/bash").arg("-c").arg(l.split("   # ").next().unwrap()).status().unwrap();
            let kept = root.join("Movies/talk.mov");
            let saved = std::fs::read(&kept).unwrap();
            std::fs::write(&kept, b"changed").unwrap();
            run(&line);
            assert!(root.join("Desktop/talk copy.mov").exists(), "the copy stays while the kept file differs");
            std::fs::remove_file(&kept).unwrap();
            run(&line);
            assert!(root.join("Desktop/talk copy.mov").exists(), "and while it is missing");
            std::fs::write(&kept, saved).unwrap();
            run(&line);
            assert!(!root.join("Desktop/talk copy.mov").exists(), "and goes once they match again");
            assert!(kept.exists());
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_copy_is_not_removed_together_with_the_file_it_duplicates() {
        let (root, app) = searched("api-dupes-both");
        let copy = id_of(&items(&app, "duplicates"), "Desktop/talk copy.mov");
        let keeper = id_of(&items(&app, "big-old"), "Movies/talk.mov");
        let errors = clean(&app, &[copy, keeper]);
        assert!(errors.len() == 1 && errors[0].contains("no copy would be left"), "{errors:?}");
        assert!(!root.join("Movies/talk.mov").exists(), "the file the user picked is gone");
        assert!(root.join("Desktop/talk copy.mov").exists(), "its copy stayed");
        // With the kept file gone the remaining copies are not duplicates of anything listed.
        assert!(items(&app, "duplicates").is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_copy_is_not_removed_after_either_file_changed() {
        let (root, app) = searched("api-dupes-changed");
        let dupes = items(&app, "duplicates");
        // The kept file is edited after the search: the copy is the only one with the old content.
        std::fs::write(root.join("Movies/talk.mov"), vec![7u8; 5 * 1024 * 1024]).unwrap();
        let errors = clean(&app, &[id_of(&dupes, "Desktop/talk copy.mov")]);
        assert!(errors.len() == 1 && errors[0].contains("changed after the search"), "{errors:?}");
        assert!(root.join("Desktop/talk copy.mov").exists());
        // The kept file is deleted outside the app.
        std::fs::remove_file(root.join("Movies/talk.mov")).unwrap();
        let errors = clean(&app, &[id_of(&dupes, "Downloads/talk.mov")]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(root.join("Downloads/talk.mov").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_new_scan_forgets_the_search() {
        let (root, app) = searched("api-dupes-rescan");
        assert_eq!(items(&app, "duplicates").len(), 2);
        app.call("scan", &json!({})).unwrap();
        wait(&app, "scan");
        assert!(items(&app, "duplicates").is_empty());
        assert_eq!(app.call("dupes_status", &json!({})).unwrap()["ran"], false);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A half-read map makes folders look small and untouched for years.
    #[test]
    fn a_cancelled_scan_is_not_shown_as_a_result() {
        let root = temp("cancel");
        for i in 0..3000 {
            std::fs::create_dir_all(root.join(format!("d{}/s{i}", i % 60))).unwrap();
        }
        big(&root.join("Movies/talk.mov"), 1, 400);
        let app = App::new(Some(root.clone()));
        let cancel = |app: &App| {
            app.call("scan", &json!({})).unwrap();
            app.call("cancel", &json!({})).unwrap();
            for _ in 0..600 {
                std::thread::sleep(std::time::Duration::from_millis(20));
                let phase = app.call("status", &json!({})).unwrap()["phase"].as_str().unwrap().to_string();
                if phase != "scanning" {
                    return phase;
                }
            }
            panic!("the scan did not stop");
        };
        assert_eq!(cancel(&app), "idle", "nothing was scanned before: there is nothing to show");
        assert!(app.call("overview", &json!({})).is_err());

        // With an earlier result, that one stays, whole.
        app.call("scan", &json!({})).unwrap();
        wait(&app, "scan");
        let before = app.call("overview", &json!({})).unwrap();
        assert_eq!(app.call("status", &json!({})).unwrap()["cancelled"], false);
        assert_eq!(cancel(&app), "ready");
        assert_eq!(app.call("status", &json!({})).unwrap()["cancelled"], true);
        let after = app.call("overview", &json!({})).unwrap();
        assert_eq!((&after["files"], &after["scanned"]), (&before["files"], &before["scanned"]));
        assert_eq!(items(&app, "big-old").len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// `home` is the scanned folder, as it is for a real scan of the computer.
    #[cfg(target_os = "macos")]
    fn at_home(root: &Path) -> App {
        let mut app = App::new(Some(root.to_path_buf()));
        app.home = root.to_path_buf();
        app.call("scan", &json!({})).unwrap();
        wait(&app, "scan");
        app
    }

    /// Moving something to the Trash that is already there frees nothing.
    #[cfg(target_os = "macos")]
    #[test]
    fn what_is_in_the_trash_is_deleted_whatever_the_mode() {
        let root = temp("trash-again");
        big(&root.join(".Trash/old.mov"), 1, 10);
        let app = at_home(&root);
        let it = &items(&app, "trash")[0];
        app.call("clean", &json!({ "items": [it["id"]], "mode": "trash", "lang": "en" })).unwrap();
        wait(&app, "clean");
        let st = app.call("status", &json!({})).unwrap();
        assert!(!root.join(".Trash/old.mov").exists(), "{}", st["clean"]);
        assert_eq!((&st["clean"]["moved"], &st["clean"]["freed"]), (&json!(0), &it["size"]));
        assert!(items(&app, "trash").is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Without Full Disk Access the Trash cannot be listed, but what was moved
    /// there still takes space and must not vanish from the map.
    #[cfg(target_os = "macos")]
    #[test]
    fn what_was_moved_to_a_trash_that_cannot_be_read_still_counts() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp("trash-closed");
        let trash = root.join(".Trash");
        big(&root.join("Movies/talk.mov"), 1, 10);
        std::fs::create_dir_all(&trash).unwrap();
        let close = |mode| std::fs::set_permissions(&trash, std::fs::Permissions::from_mode(mode)).unwrap();
        close(0o000);
        let app = at_home(&root);
        let before = app.call("overview", &json!({})).unwrap()["scanned"].as_u64().unwrap();
        show_in_trash(&app.state, &trash, (5_000_000, 2));
        assert_eq!(app.call("overview", &json!({})).unwrap()["scanned"].as_u64().unwrap(), before + 5_000_000);
        close(0o755);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The Trash is worth emptying most right after something was moved there.
    #[cfg(target_os = "macos")]
    #[test]
    fn what_was_just_moved_to_the_trash_is_offered_from_there() {
        let root = temp("trash-after");
        big(&root.join(".Trash/old.mov"), 1, 10);
        big(&root.join("Movies/talk.mov"), 2, 10);
        let app = at_home(&root);
        let before = app.call("overview", &json!({})).unwrap()["scanned"].as_u64().unwrap();
        // What a clean-up does, without going through the real Trash.
        big(&root.join(".Trash/new.mov"), 3, 10);
        big(&root.join(".Trash/folder/a.bin"), 4, 10);
        show_in_trash(&app.state, &root.join(".Trash"), (0, 0));
        lock(&app.state).refresh();
        let mut names: Vec<String> = items(&app, "trash").iter().map(|it| text(&it["path"]).rsplit('/').next().unwrap().to_string()).collect();
        names.sort();
        assert_eq!(names, ["folder", "new.mov", "old.mov"]);
        let added: u64 = items(&app, "trash").iter().filter(|it| !text(&it["path"]).ends_with("old.mov")).map(|it| it["size"].as_u64().unwrap()).sum();
        assert_eq!(app.call("overview", &json!({})).unwrap()["scanned"].as_u64().unwrap(), before + added);

        // The new entries can be deleted from the list like any other.
        let ids: Vec<u64> = items(&app, "trash").iter().map(|it| it["id"].as_u64().unwrap()).collect();
        assert!(clean(&app, &ids).is_empty());
        assert_eq!(std::fs::read_dir(root.join(".Trash")).unwrap().count(), 0);
        assert!(root.join("Movies/talk.mov").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
