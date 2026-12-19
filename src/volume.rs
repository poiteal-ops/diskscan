//! Drives and their space: the picker's list, and the "used" figure the scan is
//! compared against.

use std::io;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};

use crate::wide_nul;

// GetDriveTypeW results (WinBase.h). windows-sys files them under a feature we
// don't otherwise need, so they're spelled out here.
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_REMOTE: u32 = 4;
const DRIVE_CDROM: u32 = 5;
const DRIVE_RAMDISK: u32 = 6;

/// Returns (total bytes, free bytes) for the volume that holds `path`.
pub fn disk_space(path: &Path) -> io::Result<(u64, u64)> {
    let wide = wide_nul(path.as_os_str());
    let (mut available, mut total, mut free) = (0u64, 0u64, 0u64);
    // SAFETY: `wide` is NUL-terminated and lives until after the call; the
    // three out-pointers point at valid, writable u64s on our stack.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, &mut total, &mut free) };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok((total, free))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveKind {
    Fixed,
    Removable,
    Network,
    CdRom,
    RamDisk,
    Other,
}

impl DriveKind {
    pub fn label(self) -> &'static str {
        match self {
            DriveKind::Fixed => "Local disk",
            DriveKind::Removable => "Removable",
            DriveKind::Network => "Network",
            DriveKind::CdRom => "CD/DVD",
            DriveKind::RamDisk => "RAM disk",
            DriveKind::Other => "Drive",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Drive {
    /// `C:\`
    pub root: PathBuf,
    /// The volume label, empty if none or unreadable.
    pub label: String,
    pub kind: DriveKind,
    /// (total, free) in bytes; `None` for an empty card reader or DVD drive.
    pub space: Option<(u64, u64)>,
}

/// Every drive letter in use, A: to Z:.
pub fn list_drives() -> Vec<Drive> {
    // SAFETY: no arguments; returns a bitmask, bit 0 = A:.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|bit| mask & (1 << bit) != 0)
        .map(|bit| {
            let root = PathBuf::from(format!("{}:\\", char::from(b'A' + bit)));
            let wide = wide_nul(root.as_os_str());
            // SAFETY: `wide` is a NUL-terminated root path like "C:\".
            let kind = match unsafe { GetDriveTypeW(wide.as_ptr()) } {
                DRIVE_FIXED => DriveKind::Fixed,
                DRIVE_REMOVABLE => DriveKind::Removable,
                DRIVE_REMOTE => DriveKind::Network,
                DRIVE_CDROM => DriveKind::CdRom,
                DRIVE_RAMDISK => DriveKind::RamDisk,
                _ => DriveKind::Other,
            };
            let space = disk_space(&root).ok();
            let label = if space.is_some() { volume_label(&wide) } else { String::new() };
            Drive { root, label, kind, space }
        })
        .collect()
}

fn volume_label(wide_root: &[u16]) -> String {
    let mut name = [0u16; 261];
    // SAFETY: `wide_root` is NUL-terminated; `name` is writable and its length
    // is passed; every other out-pointer is documented as optional (null).
    let ok = unsafe {
        GetVolumeInformationW(
            wide_root.as_ptr(),
            name.as_mut_ptr(),
            name.len() as u32,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    };
    if ok == 0 {
        return String::new();
    }
    let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    String::from_utf16_lossy(&name[..len])
}

/// True for a volume root such as `D:\` (the scan's totals can then be compared
/// with the drive's used space).
pub fn is_volume_root(path: &Path) -> bool {
    path.parent().is_none() && path.has_root()
}
