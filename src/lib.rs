//! diskscan library, shared by the CLI (`diskscan`) and the desktop app (`diskscan-gui`).
//!
//! Safety rules, enforced by `clippy.toml` (`disallowed-methods`) and kept in mind here:
//!   * nothing is ever deleted, renamed or written, except a JSON export through
//!     [`export::write_json`];
//!   * file contents are never opened: sizes come from directory listings ([`ntfs`]);
//!   * junctions and symbolic links to folders are never followed;
//!   * the only program ever launched is File Explorer, from [`actions`].

pub mod actions;
pub mod audit;
pub mod export;
pub mod filetype;
pub mod ntfs;
pub mod scan;
pub mod tree;
pub mod treemap;
pub mod types;
pub mod volume;

use std::ffi::OsStr;
use std::fmt::Write as _;
use std::os::windows::ffi::OsStrExt;

pub const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
pub const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
pub const FILE_ATTRIBUTE_SPARSE_FILE: u32 = 0x200;
pub const FILE_ATTRIBUTE_COMPRESSED: u32 = 0x800;

/// Bytes to GiB, which v1's reports (and Windows Explorer) label "GB".
pub fn gb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0 * 1024.0)
}

/// A short human-readable size with binary units, labelled the way Explorer does:
/// `0 B`, `512 B`, `1.5 KB`, `764.8 GB`.
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value >= 1000.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// An integer with thousands separators: `761706` → `761,706`.
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Quote and escape a string for JSON (RFC 8259).
pub fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A NUL-terminated UTF-16 string, the form Win32 `...W` functions take.
pub fn wide_nul(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// The local wall-clock time as `HH:MM`, for "scanned 13:40".
pub fn local_clock() -> String {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: SYSTEMTIME is plain data (all-zero is valid) and GetLocalTime
    // only writes into the struct we pass.
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!("{:02}:{:02}", t.wHour, t.wMinute)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_string_escapes_quotes_backslashes_and_controls() {
        assert_eq!(json_string("plain"), "\"plain\"");
        assert_eq!(json_string(r"D:\work"), r#""D:\\work""#);
        assert_eq!(json_string("say \"hi\""), r#""say \"hi\"""#);
        assert_eq!(json_string("a\nb\tc\r"), r#""a\nb\tc\r""#);
        assert_eq!(json_string("\u{1}"), r#""\u0001""#);
        assert_eq!(json_string("é ☃"), "\"é ☃\"");
    }

    #[test]
    fn human_bytes_picks_units() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(1023), "1023 B");
        assert_eq!(human_bytes(1536), "1.5 KB");
        assert_eq!(human_bytes(150 * 1024 * 1024), "150.0 MB");
        assert_eq!(human_bytes(821_190_000_000), "764.8 GB");
        assert_eq!(human_bytes(1020 * 1024 * 1024 * 1024), "1020 GB");
    }

    #[test]
    fn thousands_groups_digits() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000), "1,000");
        assert_eq!(thousands(761_706), "761,706");
        assert_eq!(thousands(1_234_567_890), "1,234,567,890");
    }
}
