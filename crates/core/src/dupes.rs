//! Find files with exactly the same content among the user's own files.
//!
//! Only files the tree keeps as nodes are compared (4 MiB and up). Files of
//! the same length are told apart first by three short samples, then by a
//! SHA-256 of the whole file. Two names for one file (hard links) are not
//! copies, and files that only exist in the cloud are never read.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::SystemTime;

use rayon::prelude::*;
use sha2::{Digest, Sha256};

use crate::tree::Tree;

const SAMPLE: u64 = 64 * 1024;
const CHUNK: usize = 1024 * 1024;
/// Reading in parallel helps on an SSD and does little harm elsewhere.
const THREADS: usize = 4;

/// What a file looked like when it was read. If this changed, what we know
/// about its content is out of date.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Stamp {
    pub len: u64,
    pub modified: Option<SystemTime>,
}

impl Stamp {
    /// `None` when the path is not a regular file any more.
    pub fn of(path: &Path) -> Option<Stamp> {
        let m = path.symlink_metadata().ok()?;
        m.is_file().then(|| Stamp { len: m.len(), modified: m.modified().ok() })
    }
}

#[derive(Clone, Debug)]
pub struct Member {
    pub id: u32,
    pub path: PathBuf,
    pub stamp: Stamp,
}

/// Files with the same content: one is kept, the others can go.
#[derive(Clone, Debug)]
pub struct Group {
    pub keep: Member,
    pub copies: Vec<Member>,
}

#[derive(Default)]
pub struct Progress {
    /// 1 = comparing sizes and samples, 2 = reading whole files.
    pub stage: AtomicU64,
    pub files: AtomicU64,
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
}

/// The id of a file on another disk: it is not in the tree.
pub const OUTSIDE: u32 = u32::MAX;

struct Cand {
    id: u32,
    path: PathBuf,
    stamp: Stamp,
}

/// `(device, file number)`: the same for every name of one file.
#[cfg(unix)]
fn identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = path.symlink_metadata().ok()?;
    Some((m.dev(), m.ino()))
}

#[cfg(windows)]
fn identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION};
    let f = File::open(path).ok()?;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(f.as_raw_handle() as _, &mut info) } == 0 {
        return None;
    }
    Some((info.dwVolumeSerialNumber as u64, (info.nFileIndexHigh as u64) << 32 | info.nFileIndexLow as u64))
}

/// The content is not on this disk (iCloud, OneDrive, ...): reading it
/// would download it.
#[cfg(target_os = "macos")]
fn in_the_cloud(m: &std::fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    m.st_flags() & SF_DATALESS != 0
}

#[cfg(windows)]
fn in_the_cloud(m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS
    m.file_attributes() & (0x1000 | 0x4_0000 | 0x40_0000) != 0
}

#[cfg(not(any(target_os = "macos", windows)))]
fn in_the_cloud(_m: &std::fs::Metadata) -> bool {
    false
}

/// Bytes that would come back if this file were deleted. On APFS a copy made
/// with Finder's Duplicate (or `cp -c`) shares its blocks with the original,
/// and deleting it frees nothing. `None` when the file system cannot tell.
#[cfg(target_os = "macos")]
pub fn private_size(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    #[repr(C)]
    struct AttrList {
        bitmapcount: u16,
        reserved: u16,
        commonattr: u32,
        volattr: u32,
        dirattr: u32,
        fileattr: u32,
        forkattr: u32,
    }
    const ATTR_CMN_RETURNED_ATTRS: u32 = 0x8000_0000;
    const ATTR_CMNEXT_PRIVATESIZE: u32 = 0x0000_0008;
    const FSOPT_NOFOLLOW: u32 = 0x1;
    const FSOPT_ATTR_CMN_EXTENDED: u32 = 0x20;
    // u32 length, the five "returned" bitmaps, then the value.
    #[repr(C, packed(4))]
    struct Out {
        len: u32,
        returned: [u32; 5],
        private: i64,
    }
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut al = AttrList {
        bitmapcount: 5,
        reserved: 0,
        commonattr: ATTR_CMN_RETURNED_ATTRS,
        volattr: 0,
        dirattr: 0,
        fileattr: 0,
        forkattr: ATTR_CMNEXT_PRIVATESIZE,
    };
    let mut out = Out { len: 0, returned: [0; 5], private: 0 };
    let r = unsafe {
        libc::getattrlist(
            c.as_ptr(),
            &mut al as *mut AttrList as *mut libc::c_void,
            &mut out as *mut Out as *mut libc::c_void,
            std::mem::size_of::<Out>(),
            FSOPT_NOFOLLOW | FSOPT_ATTR_CMN_EXTENDED,
        )
    };
    let returned = out.returned;
    (r == 0 && returned[4] & ATTR_CMNEXT_PRIVATESIZE != 0).then(|| { out.private }.max(0) as u64)
}

#[cfg(not(target_os = "macos"))]
pub fn private_size(_path: &Path) -> Option<u64> {
    None
}

/// Head, middle and tail: enough to tell most different files apart
/// without reading them whole.
fn sample(path: &Path, len: u64) -> Option<[u8; 32]> {
    let mut f = File::open(path).ok()?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; SAMPLE as usize];
    for at in [0, (len / 2).saturating_sub(SAMPLE / 2), len.saturating_sub(SAMPLE)] {
        f.seek(SeekFrom::Start(at)).ok()?;
        let want = SAMPLE.min(len - at) as usize;
        f.read_exact(&mut buf[..want]).ok()?;
        h.update(&buf[..want]);
    }
    Some(h.finalize().into())
}

fn digest(path: &Path, prog: &Progress) -> Option<[u8; 32]> {
    let mut f = File::open(path).ok()?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    loop {
        if prog.cancel.load(Relaxed) {
            return None;
        }
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        prog.done.fetch_add(n as u64, Relaxed);
    }
    Some(h.finalize().into())
}

/// Split every bucket by `key`, dropping files that could not be read and
/// buckets left with a single file.
fn split<K, F>(buckets: Vec<Vec<Cand>>, pool: &rayon::ThreadPool, key: F) -> Vec<Vec<Cand>>
where
    K: std::hash::Hash + Eq + Send,
    F: Fn(&Cand) -> Option<K> + Sync,
{
    let mut out = Vec::new();
    for bucket in buckets {
        let keyed: Vec<(Option<K>, Cand)> = pool.install(|| bucket.into_par_iter().map(|c| (key(&c), c)).collect());
        let mut by: HashMap<K, Vec<Cand>> = HashMap::new();
        for (k, c) in keyed {
            if let Some(k) = k {
                by.entry(k).or_default().push(c);
            }
        }
        out.extend(by.into_values().filter(|v| v.len() > 1));
    }
    out
}

/// Sets of files (two or more in each) whose content is identical.
/// `None` when it was cancelled.
pub fn find(files: Vec<(u32, PathBuf)>, prog: &Progress) -> Option<Vec<Vec<Member>>> {
    find_in(files, false, prog)
}

/// Like `find`, with files of another disk (id `OUTSIDE`) among `files`.
/// Only sets with a file on each side are read and returned: what the other
/// disk holds twice is not this search's business.
pub fn find_across(files: Vec<(u32, PathBuf)>, prog: &Progress) -> Option<Vec<Vec<Member>>> {
    find_in(files, true, prog)
}

/// In a search across disks: is there a file on each side?
fn both_sides(b: &[Cand]) -> bool {
    b.iter().any(|c| c.id == OUTSIDE) && b.iter().any(|c| c.id != OUTSIDE)
}

/// The files under `root` whose length is one of `lens`. Hidden folders,
/// trash folders and the inside of packages are left out, and no link is
/// followed. `None` when it was cancelled.
pub fn walk(root: &Path, lens: &HashSet<u64>, prog: &Progress) -> Option<Vec<PathBuf>> {
    use crate::listing::Kind;
    // A file's length is asked for one file at a time, which is slow in a
    // folder of a hundred thousand thumbnails. What the folder listing gives
    // for free is the space a file takes: far below the smallest length
    // looked for, it cannot be one of them.
    let least = lens.iter().min().copied().unwrap_or(0) / 4;
    prog.stage.store(1, Relaxed);
    let mut out = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = crate::listing::list(&dir) else { continue };
        for e in entries {
            if prog.cancel.load(Relaxed) {
                return None;
            }
            let name = &*e.name;
            match e.kind {
                Kind::Dir => {
                    let ext = name.rsplit_once('.').map(|(_, x)| x.to_ascii_lowercase()).unwrap_or_default();
                    let skip = name.starts_with('.')
                        || name.starts_with('$')
                        || name == "System Volume Information"
                        || name == "node_modules"
                        || crate::rules::PACKAGE_EXT.contains(&ext.as_str());
                    if !skip {
                        dirs.push(dir.join(name));
                    }
                }
                Kind::File if !name.starts_with('.') => {
                    prog.files.fetch_add(1, Relaxed);
                    if e.alloc >= least {
                        let path = dir.join(name);
                        if path.symlink_metadata().is_ok_and(|m| lens.contains(&m.len())) {
                            out.push(path);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    Some(out)
}

fn find_in(files: Vec<(u32, PathBuf)>, across: bool, prog: &Progress) -> Option<Vec<Vec<Member>>> {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(THREADS).build().ok()?;
    prog.stage.store(1, Relaxed);

    // One candidate per real file, by length.
    let mut seen = HashSet::new();
    let mut by_len: HashMap<u64, Vec<Cand>> = HashMap::new();
    for (id, path) in files {
        let Ok(m) = path.symlink_metadata() else { continue };
        if !m.is_file() || m.len() == 0 || in_the_cloud(&m) {
            continue;
        }
        let Some(file) = identity(&path) else { continue };
        if !seen.insert(file) {
            continue;
        }
        let stamp = Stamp { len: m.len(), modified: m.modified().ok() };
        by_len.entry(stamp.len).or_default().push(Cand { id, path, stamp });
        prog.files.fetch_add(1, Relaxed);
    }
    let worth = |b: &Vec<Cand>| !across || both_sides(b);
    let buckets: Vec<Vec<Cand>> = by_len.into_values().filter(|v| v.len() > 1 && worth(v)).collect();
    let mut buckets = split(buckets, &pool, |c| if prog.cancel.load(Relaxed) { None } else { sample(&c.path, c.stamp.len) });
    buckets.retain(worth);
    if prog.cancel.load(Relaxed) {
        return None;
    }

    prog.total.store(buckets.iter().flatten().map(|c| c.stamp.len).sum(), Relaxed);
    prog.stage.store(2, Relaxed);
    let mut buckets = split(buckets, &pool, |c| {
        let d = digest(&c.path, prog)?;
        // Written to while it was being read: what we hashed is not the file.
        (Stamp::of(&c.path) == Some(c.stamp)).then_some(d)
    });
    buckets.retain(worth);
    if prog.cancel.load(Relaxed) {
        return None;
    }
    Some(
        buckets
            .into_iter()
            .map(|b| b.into_iter().map(|c| Member { id: c.id, path: c.path, stamp: c.stamp }).collect())
            .collect(),
    )
}

/// A name a copy usually gets: "report copy.pdf", "report (1).pdf", "report 2.pdf".
fn copy_name(name: &str) -> bool {
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s).trim_end().to_lowercase();
    let no_digits = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    let numbered = no_digits.len() < stem.len();
    stem.ends_with(" copy")
        || stem.ends_with("- copy")
        || stem.ends_with("สำเนา")
        || (numbered && (no_digits.ends_with(" copy ") || no_digits.ends_with(' ')))
        || (stem.ends_with(')') && stem.rsplit_once('(').is_some_and(|(_, n)| n.trim_end_matches(')').parse::<u32>().is_ok()))
}

/// Pick the file to keep in each set: not one that looks like a copy, not
/// one in Downloads, then the oldest. Copies whose deletion would free
/// nothing (APFS clones) are not offered.
/// For sets found across disks: the file on the other disk stays, and every
/// identical file in the tree is a copy of it.
pub fn choose_across(tree: &Tree, sets: Vec<Vec<Member>>) -> Vec<Group> {
    let mut out = Vec::new();
    for set in sets {
        let (mut outside, copies): (Vec<Member>, Vec<Member>) = set.into_iter().partition(|m| m.id == OUTSIDE);
        outside.sort_by(|a, b| a.path.cmp(&b.path));
        let Some(keep) = outside.into_iter().next() else { continue };
        let copies: Vec<Member> =
            copies.into_iter().filter(|m| private_size(&m.path).is_none_or(|p| p >= m.stamp.len / 2)).collect();
        if !copies.is_empty() {
            out.push(Group { keep, copies });
        }
    }
    out.sort_by_key(|g| std::cmp::Reverse(g.copies.iter().map(|m| tree.node(m.id).size).sum::<u64>()));
    out
}

pub fn choose(tree: &Tree, sets: Vec<Vec<Member>>) -> Vec<Group> {
    let downloads = tree.lookup("Downloads");
    let mut out = Vec::new();
    for mut set in sets {
        set.sort_by_cached_key(|m| {
            let n = tree.node(m.id);
            (
                copy_name(&n.name),
                downloads.is_some_and(|d| tree.is_under(m.id, d)),
                m.stamp.modified,
                m.path.clone(),
            )
        });
        let mut it = set.into_iter();
        let Some(keep) = it.next() else { continue };
        let copies: Vec<Member> = it
            .filter(|m| private_size(&m.path).is_none_or(|p| p >= m.stamp.len / 2))
            .collect();
        if !copies.is_empty() {
            out.push(Group { keep, copies });
        }
    }
    // The set that gives back the most first.
    out.sort_by_key(|g| std::cmp::Reverse(g.copies.iter().map(|m| tree.node(m.id).size).sum::<u64>()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::fixtures::*;

    fn run(tree: &Tree) -> Vec<Group> {
        let files = crate::rules::user_files(tree).into_iter().map(|id| (id, tree.path(id))).collect();
        choose(tree, find(files, &Progress::default()).unwrap())
    }

    fn rels(tree: &Tree, g: &Group) -> (String, Vec<String>) {
        let mut c: Vec<String> = g.copies.iter().map(|m| tree.rel(m.id)).collect();
        c.sort();
        (tree.rel(g.keep.id), c)
    }

    #[test]
    fn only_files_with_the_same_content_are_grouped() {
        let root = temp("dupes");
        big(&root.join("Movies/talk.mov"), 1, 30);
        big(&root.join("Downloads/talk.mov"), 1, 5);
        big(&root.join("Desktop/talk copy.mov"), 1, 40);
        // Same length, different content.
        big(&root.join("Movies/other.mov"), 2, 30);
        // Same head, middle and tail; one byte differs in between.
        let mut near = vec![1u8; 5 * 1024 * 1024];
        near[1024 * 1024] = 9;
        std::fs::write(root.join("Movies/near.mov"), near).unwrap();
        // Copies in places the app never offers files from.
        big(&root.join(".Trash/talk.mov"), 1, 1);
        big(&root.join("Library/Caches/talk.mov"), 1, 1);
        big(&root.join("Pictures/Lib.photoslibrary/originals/talk.mov"), 1, 1);
        big(&root.join("Dev/site/node_modules/pkg/talk.mov"), 1, 1);
        std::fs::write(root.join("Dev/site/package.json"), "{}").unwrap();
        let tree = scan(&root);
        let groups = run(&tree);
        assert_eq!(groups.len(), 1);
        // Kept: not the one named "copy", not the one in Downloads.
        assert_eq!(
            rels(&tree, &groups[0]),
            ("Movies/talk.mov".into(), vec!["Desktop/talk copy.mov".into(), "Downloads/talk.mov".into()])
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn across_disks_only_sets_with_a_file_on_each_side_count() {
        let root = temp("across-here");
        let disk = temp("across-there");
        big(&root.join("Movies/talk.mov"), 1, 30);
        big(&root.join("Movies/talk again.mov"), 1, 30);
        // Twice here, not on the other disk.
        big(&root.join("Movies/local.mov"), 2, 30);
        big(&root.join("Desktop/local.mov"), 2, 30);
        big(&disk.join("Talks/talk.mov"), 1, 30);
        // Twice on the other disk, not here.
        big(&disk.join("Talks/a.mov"), 3, 30);
        big(&disk.join("Talks/b.mov"), 3, 30);
        // Places on the other disk that are not looked into.
        big(&disk.join(".Trashes/501/local.mov"), 2, 30);
        big(&disk.join("$RECYCLE.BIN/local.mov"), 2, 30);
        big(&disk.join("Photos.photoslibrary/originals/local.mov"), 2, 30);
        let tree = scan(&root);
        let prog = Progress::default();
        let mut files: Vec<(u32, PathBuf)> = crate::rules::user_files(&tree).into_iter().map(|id| (id, tree.path(id))).collect();
        let lens = files.iter().map(|(_, p)| p.metadata().unwrap().len()).collect();
        let there = walk(&disk, &lens, &prog).unwrap();
        assert_eq!(there.len(), 3, "{there:?}");
        files.extend(there.into_iter().map(|p| (OUTSIDE, p)));
        let groups = choose_across(&tree, find_across(files, &prog).unwrap());
        assert_eq!(groups.len(), 1);
        assert!(groups[0].keep.id == OUTSIDE && groups[0].keep.path.ends_with("talk.mov"));
        let mut copies: Vec<String> = groups[0].copies.iter().map(|m| tree.rel(m.id)).collect();
        copies.sort();
        assert_eq!(copies, ["Movies/talk again.mov", "Movies/talk.mov"]);

        prog.cancel.store(true, Relaxed);
        assert!(walk(&disk, &lens, &prog).is_none(), "stops when asked to");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&disk);
    }

    #[test]
    fn two_names_for_one_file_are_not_copies() {
        let root = temp("dupes-link");
        big(&root.join("a/one.bin"), 3, 10);
        std::fs::create_dir_all(root.join("b")).unwrap();
        std::fs::hard_link(root.join("a/one.bin"), root.join("b/one.bin")).unwrap();
        let tree = scan(&root);
        assert!(run(&tree).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A Finder "Duplicate" shares its blocks: deleting it frees nothing.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_apfs_clone_is_not_offered() {
        let root = temp("dupes-clone");
        big(&root.join("a/one.bin"), 4, 10);
        std::fs::create_dir_all(root.join("b")).unwrap();
        let ok = std::process::Command::new("/bin/cp")
            .arg("-c")
            .args([root.join("a/one.bin"), root.join("b/one copy.bin")])
            .status()
            .is_ok_and(|s| s.success());
        // Only where the temp folder is on APFS and the clone really shares.
        if ok && private_size(&root.join("b/one copy.bin")) == Some(0) {
            let tree = scan(&root);
            assert!(run(&tree).is_empty());
            // A real copy next to it is still found.
            big(&root.join("c/one.bin"), 4, 10);
            assert!(private_size(&root.join("c/one.bin")).is_some_and(|p| p >= 5 * 1024 * 1024));
            let tree = scan(&root);
            let groups = run(&tree);
            assert_eq!(groups.len(), 1);
            assert_eq!(groups[0].copies.len(), 1);
            assert_eq!(tree.rel(groups[0].copies[0].id), "c/one.bin");
        } else {
            eprintln!("clone test skipped: no clones here");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_changed_since_it_was_read_no_longer_matches_its_stamp() {
        let root = temp("dupes-stamp");
        let p = root.join("a/one.bin");
        big(&p, 5, 10);
        let stamp = Stamp::of(&p).unwrap();
        assert_eq!(Stamp::of(&p), Some(stamp));
        std::fs::write(&p, vec![6u8; 5 * 1024 * 1024]).unwrap();
        assert_ne!(Stamp::of(&p), Some(stamp));
        std::fs::remove_file(&p).unwrap();
        assert_eq!(Stamp::of(&p), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn names_that_look_like_copies() {
        for n in ["a copy.mov", "a copy 2.mov", "a (1).pdf", "a 2.jpg", "a - Copy.docx", "รายงาน สำเนา.pdf"] {
            assert!(copy_name(n), "{n}");
        }
        for n in ["a.mov", "IMG_2024.jpg", "report-v2.pdf", "copy.mov", "2024.pdf"] {
            assert!(!copy_name(n), "{n}");
        }
    }
}
