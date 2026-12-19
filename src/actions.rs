//! Show in File Explorer: the only place diskscan starts a program or makes a
//! shell call (`clippy.toml` forbids these calls everywhere else).
//!
//! Paths go to the shell as one UTF-16 argument, never through a command line
//! or a shell string, so a name with spaces, commas or quotes can't be misread
//! and nothing can be injected.

use std::io;
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};

use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
use windows_sys::Win32::UI::Shell::{SHOpenFolderAndSelectItems, SHParseDisplayName, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::wide_nul;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reveal {
    /// Open the folder itself in a File Explorer window.
    OpenFolder,
    /// Open the item's parent folder with the item selected.
    SelectItem,
}

/// Show `path` in File Explorer, on a short-lived thread so the UI never
/// waits for the shell. Poll the handle (`is_finished`, then `join`) for errors.
pub fn show_in_explorer(path: PathBuf, how: Reveal) -> JoinHandle<io::Result<()>> {
    thread::spawn(move || {
        let _com = ComApartment::enter()?;
        match how {
            Reveal::OpenFolder => open_folder(&path),
            Reveal::SelectItem => select_item(&path),
        }
    })
}

/// COM initialised for this thread until dropped (the shell calls need it).
struct ComApartment;

impl ComApartment {
    fn enter() -> io::Result<ComApartment> {
        // SAFETY: reserved pointer must be null; a fresh thread has no apartment yet.
        let hr = unsafe { CoInitializeEx(std::ptr::null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32) };
        if hr < 0 { Err(io::Error::from_raw_os_error(hr)) } else { Ok(ComApartment) }
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        // SAFETY: balances the successful CoInitializeEx in `enter`.
        unsafe { CoUninitialize() };
    }
}

#[allow(clippy::disallowed_methods)] // the one ShellExecuteW
fn open_folder(path: &Path) -> io::Result<()> {
    // Re-check just before acting: the scan is a snapshot, and the "explore"
    // verb on anything but a folder must never get the chance to run a file.
    if !path.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "this folder no longer exists"));
    }
    let verb = wide_nul("explore".as_ref());
    let file = wide_nul(path.as_os_str());
    // SAFETY: both strings are NUL-terminated and outlive the call; null
    // parameters/directory and a null owner window are allowed.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecuteW returns a value greater than 32 on success.
    if result as isize > 32 {
        Ok(())
    } else {
        Err(io::Error::other(format!("File Explorer could not open the folder (code {})", result as isize)))
    }
}

#[allow(clippy::disallowed_methods)] // the one SHOpenFolderAndSelectItems
fn select_item(path: &Path) -> io::Result<()> {
    if !path.exists() && path.symlink_metadata().is_err() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "this item no longer exists"));
    }
    let name = wide_nul(path.as_os_str());
    let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
    // SAFETY: `name` is NUL-terminated; `pidl` is a valid out-pointer; the bind
    // context and attribute pointers are optional (null).
    let hr = unsafe { SHParseDisplayName(name.as_ptr(), std::ptr::null_mut(), &mut pidl, 0, std::ptr::null_mut()) };
    if hr < 0 {
        return Err(io::Error::from_raw_os_error(hr));
    }
    // With no child items, the shell opens the item's parent and selects it.
    // SAFETY: `pidl` is the valid ID list SHParseDisplayName just returned.
    let hr = unsafe { SHOpenFolderAndSelectItems(pidl, 0, std::ptr::null(), 0) };
    // SAFETY: the shell allocated `pidl` with the COM allocator; freed once.
    unsafe { CoTaskMemFree(pidl.cast()) };
    if hr < 0 { Err(io::Error::from_raw_os_error(hr)) } else { Ok(()) }
}
