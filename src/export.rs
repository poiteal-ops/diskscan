//! JSON export, and the one function in diskscan allowed to write a file.

use std::fmt::Write as _;
use std::io;
use std::path::Path;

use crate::json_string;
use crate::tree::{Kind, NodeId, Tree};
use crate::volume::{disk_space, is_volume_root};

/// Write `json` to `path`. The only file write in diskscan: it refuses any
/// name that doesn't end in `.json`, so a slip can't overwrite something else.
#[allow(clippy::disallowed_methods)] // the one allowed std::fs::write
pub fn write_json(path: &Path, json: &str) -> io::Result<()> {
    let is_json = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"));
    if !is_json {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("refusing to write {}: the file name must end in .json", path.display()),
        ));
    }
    std::fs::write(path, json)
}

/// The folder `folder` in v1's `--audit` JSON format (what the "D: drive usage"
/// pie chart reads): its direct sub-folders, plus its loose files as
/// "(files at root)". Drive totals are included when `folder` is a drive root.
pub fn audit_json(tree: &Tree, folder: NodeId) -> String {
    let node = tree.node(folder);
    let path = tree.path(folder);

    struct Row {
        name: String,
        files: u64,
        listed: u64,
        on_disk: u64,
        dup: u64,
    }
    let mut loose = Row { name: "(files at root)".into(), files: 0, listed: 0, on_disk: 0, dup: 0 };
    let mut rows = Vec::new();
    for &c in &node.children {
        let n = tree.node(c);
        match n.kind {
            Kind::File | Kind::HardLink => {
                loose.files += n.files;
                loose.listed += n.listed;
                loose.on_disk += n.on_disk;
                loose.dup += n.link_dup;
            }
            Kind::Dir | Kind::Unreadable => rows.push(Row {
                name: tree.name(c).into_owned(),
                files: n.files,
                listed: n.listed,
                on_disk: n.on_disk,
                dup: n.link_dup,
            }),
            Kind::Link => {}
        }
    }
    rows.push(loose);
    rows.sort_by_key(|r| std::cmp::Reverse(r.on_disk));

    let mut json = String::new();
    let _ = writeln!(json, "{{");
    let _ = writeln!(json, "  \"root\": {},", json_string(&path.display().to_string()));
    let _ = writeln!(json, "  \"elapsed_secs\": {:.3},", tree.elapsed.as_secs_f64());
    if is_volume_root(&path)
        && let Ok((total, free)) = disk_space(&path)
    {
        let used = total - free;
        let _ = writeln!(json, "  \"drive_total_bytes\": {total},");
        let _ = writeln!(json, "  \"drive_free_bytes\": {free},");
        let _ = writeln!(json, "  \"drive_used_bytes\": {used},");
        let _ = writeln!(json, "  \"unseen_used_bytes\": {},", used.saturating_sub(node.on_disk));
    }
    let _ = writeln!(json, "  \"listed_bytes\": {},", node.listed);
    let _ = writeln!(json, "  \"on_disk_unique_bytes\": {},", node.on_disk);
    let _ = writeln!(json, "  \"hardlink_dup_bytes\": {},", node.link_dup);
    let _ = writeln!(json, "  \"folders\": [");
    for (i, r) in rows.iter().enumerate() {
        let comma = if i + 1 < rows.len() { "," } else { "" };
        let _ = writeln!(
            json,
            "    {{ \"name\": {}, \"files\": {}, \"listed_bytes\": {}, \"on_disk_unique_bytes\": {}, \"hardlink_dup_bytes\": {} }}{comma}",
            json_string(&r.name),
            r.files,
            r.listed,
            r.on_disk,
            r.dup
        );
    }
    let _ = writeln!(json, "  ]");
    let _ = writeln!(json, "}}");
    json
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_json_refuses_other_extensions() {
        let err = write_json(Path::new("notes.txt"), "{}").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(write_json(Path::new("noextension"), "{}").is_err());
    }

    #[test]
    fn audit_json_lists_folders_and_loose_files() {
        let t = crate::tree::tests::sample();
        let json = audit_json(&t, crate::tree::ROOT);
        assert!(json.contains("\"on_disk_unique_bytes\": 400,"), "{json}");
        assert!(json.contains("\"hardlink_dup_bytes\": 100,"), "{json}");
        assert!(json.contains(r#"{ "name": "a", "files": 2, "listed_bytes": 398, "on_disk_unique_bytes": 300, "hardlink_dup_bytes": 100 }"#), "{json}");
        assert!(json.contains(r#""name": "(files at root)", "files": 1"#), "{json}");
        assert!(json.contains(r#""name": "locked""#), "{json}");
        assert!(!json.contains(r#""name": "j""#), "links are not folders of their own: {json}");
    }
}
