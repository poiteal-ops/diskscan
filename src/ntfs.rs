//! Directory listing through `GetFileInformationByHandleEx(FileIdBothDirectoryInfo)`
//! instead of `std::fs::read_dir`. Each entry then also carries
//!   * its allocation size (space actually taken on disk, cluster-rounded), and
//!   * its NTFS file ID, which every hard link to the same file shares.
//!
//! Only directories are opened, exactly as `read_dir` does; files never are.
//! The directory handle asks for `FILE_LIST_DIRECTORY` only: it can't read,
//! write or delete anything.

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::MetadataExt;
use std::path::Path;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileIdBothDirectoryInfo,
    GetFileInformationByHandleEx, OPEN_EXISTING,
};

use crate::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT};

const ERROR_INVALID_FUNCTION: i32 = 1;
const ERROR_NO_MORE_FILES: i32 = 18;
const ERROR_NOT_SUPPORTED: i32 = 50;
const ERROR_INVALID_PARAMETER: i32 = 87;

/// Bytes of scratch space for one listing call; reuse it across directories.
pub const LIST_BUFFER_WORDS: usize = 8 * 1024; // 64 KiB as u64s

/// Owns a directory handle and closes it when dropped (RAII).
struct DirHandle(HANDLE);

impl Drop for DirHandle {
    fn drop(&mut self) {
        // SAFETY: self.0 came from a successful CreateFileW and is closed only here.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// NUL-terminated UTF-16 path with the `\\?\` prefix, so paths longer than 260
/// characters (deep node_modules trees) still open.
fn wide_path(path: &Path) -> Vec<u16> {
    let slash = u16::from(b'/');
    let backslash = u16::from(b'\\');
    let s: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .map(|c| if c == slash { backslash } else { c })
        .collect();
    let drive_absolute = s.len() >= 3 && s[1] == u16::from(b':') && s[2] == backslash;
    let unc = s.len() >= 2 && s[0] == backslash && s[1] == backslash;
    let already_verbatim = s.len() >= 4 && s[..4] == [backslash, backslash, u16::from(b'?'), backslash];
    let mut out = Vec::with_capacity(s.len() + 9);
    if drive_absolute {
        out.extend(r"\\?\".encode_utf16());
        out.extend(s);
    } else if unc && !already_verbatim {
        // \\server\share\x  ->  \\?\UNC\server\share\x
        out.extend(r"\\?\UNC".encode_utf16());
        out.extend(&s[1..]);
    } else {
        out.extend(s);
    }
    out.push(0);
    out
}

#[allow(clippy::disallowed_methods)] // the one CreateFileW: directory listing access only
fn open_dir(path: &Path) -> io::Result<DirHandle> {
    let wide = wide_path(path);
    // SAFETY: `wide` is NUL-terminated and outlives the call; null security
    // attributes and a null template handle are documented as allowed.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_LIST_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        Err(io::Error::last_os_error())
    } else {
        Ok(DirHandle(handle))
    }
}

// ---------------------------------------------------------------- directory listing

/// One directory entry as the file system reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawEntry {
    pub name: OsString,
    pub attrs: u32,
    /// Listed size (end of file), what Explorer shows as "Size".
    pub size: u64,
    /// Space taken on disk, what Explorer shows as "Size on disk".
    pub allocated: u64,
    /// NTFS file ID; equal for every hard link to one file. 0 if unknown.
    pub file_id: u64,
}

impl RawEntry {
    pub fn is_dir(&self) -> bool {
        self.attrs & FILE_ATTRIBUTE_DIRECTORY != 0
    }

    /// A junction, symbolic link or other reparse point.
    pub fn is_reparse(&self) -> bool {
        self.attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
}

fn u32_at(b: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(offset..offset + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(offset..offset + 8)?.try_into().ok()?))
}

fn malformed() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "malformed directory record")
}

/// Parse a chain of FILE_ID_BOTH_DIR_INFO records. Field offsets (x64 and x86 alike):
///   0 NextEntryOffset, 40 EndOfFile, 48 AllocationSize, 56 FileAttributes,
///   60 FileNameLength (bytes), 96 FileId, 104 FileName (UTF-16, not NUL-terminated).
/// Every read is checked: a malformed record is an error, never a panic or an
/// out-of-bounds read (a panic would stall a scan worker).
pub fn parse_records(bytes: &[u8], out: &mut Vec<RawEntry>) -> io::Result<()> {
    let mut offset = 0usize;
    loop {
        let rec = bytes.get(offset..).ok_or_else(malformed)?;
        let next = u32_at(rec, 0).ok_or_else(malformed)? as usize;
        let name_len = u32_at(rec, 60).ok_or_else(malformed)? as usize;
        let name_bytes = rec.get(104..104 + name_len).ok_or_else(malformed)?;
        let units: Vec<u16> = name_bytes
            .as_chunks::<2>().0.iter()
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        let name = OsString::from_wide(&units);
        if name != "." && name != ".." {
            out.push(RawEntry {
                name,
                size: u64_at(rec, 40).ok_or_else(malformed)?,
                allocated: u64_at(rec, 48).ok_or_else(malformed)?,
                attrs: u32_at(rec, 56).ok_or_else(malformed)?,
                file_id: u64_at(rec, 96).ok_or_else(malformed)?,
            });
        }
        if next == 0 {
            return Ok(());
        }
        offset = offset.checked_add(next).ok_or_else(malformed)?;
    }
}

/// List one directory. `buf` is scratch space reused across calls; u64 elements
/// give the 8-byte alignment the records need. Use [`LIST_BUFFER_WORDS`] words.
///
/// File systems that don't support `FileIdBothDirectoryInfo` (some network
/// shares, some USB sticks) fall back to `std::fs::read_dir`: sizes then come
/// from the listed size and file IDs are unknown (0).
pub fn list_dir(path: &Path, buf: &mut [u64]) -> io::Result<Vec<RawEntry>> {
    match list_dir_ntfs(path, buf) {
        Err(err)
            if matches!(
                err.raw_os_error(),
                Some(ERROR_INVALID_FUNCTION | ERROR_NOT_SUPPORTED | ERROR_INVALID_PARAMETER)
            ) =>
        {
            list_dir_std(path)
        }
        other => other,
    }
}

fn list_dir_ntfs(path: &Path, buf: &mut [u64]) -> io::Result<Vec<RawEntry>> {
    let dir = open_dir(path)?;
    let byte_len = buf.len() * 8;
    let mut entries = Vec::new();
    loop {
        // SAFETY: `buf` is valid, writable and `byte_len` bytes long.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                dir.0,
                FileIdBothDirectoryInfo,
                buf.as_mut_ptr().cast(),
                byte_len as u32,
            )
        };
        if ok == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_NO_MORE_FILES) {
                break;
            }
            return Err(err);
        }
        // SAFETY: u8 has alignment 1 and every byte of an initialised u64 is a valid u8.
        let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), byte_len) };
        parse_records(bytes, &mut entries)?;
    }
    Ok(entries)
    // `dir` is dropped here, which closes the handle, on every return path.
}

fn list_dir_std(path: &Path) -> io::Result<Vec<RawEntry>> {
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        // DirEntry::metadata doesn't follow links, and on Windows comes from the
        // directory listing itself: the file isn't opened.
        let meta = entry.metadata()?;
        entries.push(RawEntry {
            name: entry.file_name(),
            attrs: meta.file_attributes(),
            size: meta.len(),
            allocated: meta.len(),
            file_id: 0,
        });
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build one FILE_ID_BOTH_DIR_INFO record, padded to 8 bytes.
    fn record(name: &str, size: u64, allocated: u64, attrs: u32, id: u64, last: bool) -> Vec<u8> {
        let name16: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let len = (104 + name16.len()).div_ceil(8) * 8;
        let mut r = vec![0u8; len];
        let next = if last { 0 } else { len as u32 };
        r[0..4].copy_from_slice(&next.to_le_bytes());
        r[40..48].copy_from_slice(&size.to_le_bytes());
        r[48..56].copy_from_slice(&allocated.to_le_bytes());
        r[56..60].copy_from_slice(&attrs.to_le_bytes());
        r[60..64].copy_from_slice(&(name16.len() as u32).to_le_bytes());
        r[96..104].copy_from_slice(&id.to_le_bytes());
        r[104..104 + name16.len()].copy_from_slice(&name16);
        r
    }

    #[test]
    fn parse_records_reads_fields_and_skips_dot_entries() {
        let mut buf = record(".", 0, 0, 0x10, 1, false);
        buf.extend(record("..", 0, 0, 0x10, 2, false));
        buf.extend(record("model.safetensors", 5000, 8192, 0x20, 77, false));
        buf.extend(record("sub dir, ünïcode", 0, 0, 0x10, 78, true));
        buf.extend([0xAB; 64]); // garbage after the last record is ignored

        let mut out = Vec::new();
        parse_records(&buf, &mut out).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].name, "model.safetensors");
        assert_eq!((out[0].size, out[0].allocated, out[0].file_id), (5000, 8192, 77));
        assert!(!out[0].is_dir());
        assert_eq!(out[1].name, "sub dir, ünïcode");
        assert!(out[1].is_dir() && !out[1].is_reparse());
    }

    #[test]
    fn parse_records_rejects_truncated_records() {
        let mut buf = record("file.txt", 1, 4096, 0x20, 5, true);
        buf.truncate(110); // name cut off
        assert!(parse_records(&buf, &mut Vec::new()).is_err());

        let mut bad_next = record("a", 1, 1, 0x20, 1, false);
        bad_next[0..4].copy_from_slice(&10_000u32.to_le_bytes()); // points past the end
        assert!(parse_records(&bad_next, &mut Vec::new()).is_err());
    }

    #[test]
    fn wide_path_adds_verbatim_prefixes() {
        let w = |p: &str| String::from_utf16(&wide_path(Path::new(p))[..]).unwrap();
        assert_eq!(w(r"D:\a/b"), "\\\\?\\D:\\a\\b\0");
        assert_eq!(w(r"\\srv\share\x"), "\\\\?\\UNC\\srv\\share\\x\0");
        assert_eq!(w(r"\\?\D:\x"), "\\\\?\\D:\\x\0");
        assert_eq!(w("relative"), "relative\0");
    }
}
