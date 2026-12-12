//! Other disks that can be scanned besides the system disk: external and
//! secondary internal volumes that are local and writable. On Windows only
//! fixed drives for now: a removable drive may have no Recycle Bin, and
//! "move to the Recycle Bin" there could delete for good.
//!
//! Left out on purpose: the system volume itself (that is the whole-computer
//! scan), network shares (slow, and not this computer's space), read-only
//! volumes such as mounted installer images, volumes the system hides from
//! Finder, and Time Machine backup disks (their contents must not be cleaned).

use std::path::PathBuf;

use serde::Serialize;

#[derive(Clone, Serialize, Debug)]
pub struct Volume {
    /// Mount point (`/Volumes/Name`) or drive root (`D:\`). Also its id.
    pub path: PathBuf,
    pub name: String,
    pub total: u64,
    pub free: u64,
}

/// The listed volume mounted at exactly `path`, if any. A scan target must
/// come out of this function: paths from the UI are never used as they are.
pub fn find(path: &str) -> Option<Volume> {
    list().into_iter().find(|v| v.path.to_str() == Some(path))
}

#[cfg(target_os = "macos")]
const MNT_RDONLY: u32 = 0x0000_0001;
#[cfg(target_os = "macos")]
const MNT_LOCAL: u32 = 0x0000_1000;
#[cfg(target_os = "macos")]
const MNT_DONTBROWSE: u32 = 0x0010_0000;

/// Whether a mount is offered, from its mount point and flags alone.
#[cfg(target_os = "macos")]
fn offered(mount: &str, flags: u32) -> bool {
    let Some(name) = mount.strip_prefix("/Volumes/") else { return false };
    !name.is_empty() && !name.contains('/') && flags & MNT_LOCAL != 0 && flags & (MNT_RDONLY | MNT_DONTBROWSE) == 0
}

#[cfg(target_os = "macos")]
pub fn list() -> Vec<Volume> {
    let mut out = Vec::new();
    unsafe {
        let n = libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT);
        if n <= 0 {
            return out;
        }
        let mut buf: Vec<libc::statfs> = vec![std::mem::zeroed(); n as usize + 8];
        let size = (buf.len() * std::mem::size_of::<libc::statfs>()) as libc::c_int;
        let n = libc::getfsstat(buf.as_mut_ptr(), size, libc::MNT_NOWAIT);
        for st in buf.iter().take(n.max(0) as usize) {
            let mount = std::ffi::CStr::from_ptr(st.f_mntonname.as_ptr()).to_string_lossy().into_owned();
            if !offered(&mount, st.f_flags) {
                continue;
            }
            let path = PathBuf::from(&mount);
            // A Time Machine disk: old (HFS+) and current (APFS) layouts.
            if path.join("Backups.backupdb").exists() || path.join(".com.apple.TMCheckpoint").exists() {
                continue;
            }
            let bs = st.f_bsize as u64;
            out.push(Volume {
                name: mount["/Volumes/".len()..].to_string(),
                path,
                total: st.f_blocks as u64 * bs,
                free: st.f_bavail as u64 * bs,
            });
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

#[cfg(windows)]
pub fn list() -> Vec<Volume> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
    const DRIVE_FIXED: u32 = 3;
    const FILE_READ_ONLY_VOLUME: u32 = 0x0008_0000;
    let system = crate::scan::system_root();
    let mut out = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let path = PathBuf::from(format!("{letter}:\\"));
        if path.to_string_lossy().eq_ignore_ascii_case(&system.to_string_lossy()) {
            continue;
        }
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
        if kind != DRIVE_FIXED {
            continue;
        }
        let mut label = [0u16; 261];
        let mut flags = 0u32;
        // Fails for an empty card reader or a locked BitLocker drive: nothing to scan.
        let ok = unsafe {
            GetVolumeInformationW(
                wide.as_ptr(),
                label.as_mut_ptr(),
                label.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut flags,
                std::ptr::null_mut(),
                0,
            )
        };
        if ok == 0 || flags & FILE_READ_ONLY_VOLUME != 0 {
            continue;
        }
        let (total, free) = crate::disk::usage(&path);
        if total == 0 {
            continue;
        }
        let len = label.iter().position(|&c| c == 0).unwrap_or(0);
        let label = String::from_utf16_lossy(&label[..len]);
        let name = if label.is_empty() { format!("{letter}:") } else { format!("{label} ({letter}:)") };
        out.push(Volume { path, name, total, free });
    }
    out
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn list() -> Vec<Volume> {
    Vec::new()
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn only_local_writable_browsable_volumes_are_offered() {
        assert!(offered("/Volumes/WD Puri", MNT_LOCAL));
        assert!(!offered("/", MNT_LOCAL), "the system volume is the whole-computer scan");
        assert!(!offered("/System/Volumes/Data", MNT_LOCAL));
        assert!(!offered("/Volumes/Share", 0), "network share");
        assert!(!offered("/Volumes/Installer", MNT_LOCAL | MNT_RDONLY), "read-only image");
        assert!(!offered("/Volumes/Recovery", MNT_LOCAL | MNT_DONTBROWSE), "hidden from Finder");
        assert!(!offered("/Library/Developer/CoreSimulator/Volumes/iOS_22", MNT_LOCAL));
        assert!(!offered("/Volumes/a/b", MNT_LOCAL));
    }

    #[test]
    fn a_path_that_is_not_a_listed_volume_is_not_found() {
        assert!(find("/").is_none());
        assert!(find("/Users").is_none());
        assert!(find("/Volumes").is_none());
        assert!(find("/Volumes/../Users").is_none());
    }
}
