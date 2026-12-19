//! `--audit` mode: reconcile the scanned total with the volume's used space.
//!
//! v1's report, unchanged in behaviour; the listing itself now lives in
//! [`crate::ntfs`] and is shared with the parallel scanner.

use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Instant;

use crate::export::write_json;
use crate::ntfs::{LIST_BUFFER_WORDS, RawEntry, list_dir};
use crate::volume::disk_space;
use crate::{gb, json_string};

#[derive(Default)]
struct AuditTotals {
    files: u64,
    logical: u64,
    allocated: u64,
    errors: u64,
    reparse_dirs: u64,
    /// (file_id, size, allocated) for every file, to find hard links afterwards.
    ids: Vec<(u64, u64, u64)>,
}

impl AuditTotals {
    fn add_file(&mut self, e: &RawEntry) {
        self.files += 1;
        self.logical += e.size;
        self.allocated += e.allocated;
        self.ids.push((e.file_id, e.size, e.allocated));
    }
}

fn audit_dir(top: PathBuf) -> AuditTotals {
    let mut totals = AuditTotals::default();
    let mut buf = vec![0u64; LIST_BUFFER_WORDS]; // reused for every directory
    let mut stack = vec![top];
    while let Some(dir) = stack.pop() {
        let entries = match list_dir(&dir, &mut buf) {
            Ok(entries) => entries,
            Err(_) => {
                totals.errors += 1;
                continue;
            }
        };
        for e in entries {
            if !e.is_dir() {
                totals.add_file(&e);
            } else if e.is_reparse() {
                totals.reparse_dirs += 1;
            } else {
                stack.push(dir.join(&e.name));
            }
        }
    }
    totals
}

struct FolderAudit {
    name: String,
    totals: AuditTotals,
    dup_links: u64,
    dup_logical: u64,
    dup_allocated: u64,
}

pub fn audit(root: &Path, json_path: &Path) -> io::Result<()> {
    let start = Instant::now();

    // The root itself: loose files become folder 0, sub-folders get a thread each.
    let mut buf = vec![0u64; LIST_BUFFER_WORDS];
    let mut root_files = AuditTotals::default();
    let mut handles = Vec::new();
    for e in list_dir(root, &mut buf)? {
        if !e.is_dir() {
            root_files.add_file(&e);
        } else if e.is_reparse() {
            root_files.reparse_dirs += 1;
        } else {
            let name = e.name.to_string_lossy().into_owned();
            let path = root.join(&e.name);
            handles.push((name, thread::spawn(move || audit_dir(path))));
        }
    }

    let mut folders = vec![FolderAudit {
        name: "(files at root)".to_string(),
        totals: root_files,
        dup_links: 0,
        dup_logical: 0,
        dup_allocated: 0,
    }];
    for (name, handle) in handles {
        let totals = handle.join().expect("audit thread panicked");
        folders.push(FolderAudit { name, totals, dup_links: 0, dup_logical: 0, dup_allocated: 0 });
    }
    let elapsed = start.elapsed();

    // Hard links: identical file IDs. Gather (id, size, allocated, folder index),
    // sort by id, and charge every copy after the first to the folder it's in.
    // ID 0 means "unknown" (file systems without file IDs): never a hard link.
    let mut all: Vec<(u64, u64, u64, usize)> = folders
        .iter_mut()
        .enumerate()
        .flat_map(|(i, f)| std::mem::take(&mut f.totals.ids).into_iter().map(move |(id, s, a)| (id, s, a, i)))
        .filter(|&(id, ..)| id != 0)
        .collect();
    all.sort_unstable_by_key(|&(id, ..)| id);
    for group in all.chunk_by(|a, b| a.0 == b.0) {
        for &(_, size, allocated, i) in &group[1..] {
            folders[i].dup_links += 1;
            folders[i].dup_logical += size;
            folders[i].dup_allocated += allocated;
        }
    }

    let sum = |pick: fn(&FolderAudit) -> u64| folders.iter().map(pick).sum::<u64>();
    let files = sum(|f| f.totals.files);
    let logical = sum(|f| f.totals.logical);
    let allocated = sum(|f| f.totals.allocated);
    let dup_links = sum(|f| f.dup_links);
    let dup_logical = sum(|f| f.dup_logical);
    let dup_allocated = sum(|f| f.dup_allocated);
    let errors = sum(|f| f.totals.errors);

    folders.sort_by(|a, b| b.dup_allocated.cmp(&a.dup_allocated).then(b.totals.logical.cmp(&a.totals.logical)));
    println!("{:<28} {:>9} {:>9} {:>10} {:>9}", "Folder", "Listed", "On disk", "Hard-link", "Extra");
    println!("{:<28} {:>9} {:>9} {:>10} {:>9}", "", "GB", "GB", "dup GB", "links");
    println!("{}", "-".repeat(69));
    for f in folders.iter().filter(|f| f.totals.logical >= 1 << 30 || f.dup_links > 0) {
        println!(
            "{:<28} {:>9.2} {:>9.2} {:>10.2} {:>9}",
            f.name,
            gb(f.totals.logical),
            gb(f.totals.allocated),
            gb(f.dup_allocated),
            f.dup_links
        );
    }
    println!("(folders under 1 GB with no hard links omitted)");
    println!("{}", "-".repeat(69));

    let unique_on_disk = allocated - dup_allocated;
    println!("Files (names) scanned:            {files}  ({errors} unreadable folders)");
    println!("Listed size, every name counted:  {:>9.2} GB", gb(logical));
    println!("On disk, every name counted:      {:>9.2} GB", gb(allocated));
    println!(
        "Hard-link duplicates:             {:>9.2} GB listed / {:.2} GB on disk, {dup_links} extra names",
        gb(dup_logical),
        gb(dup_allocated)
    );
    println!("On disk, each file once:          {:>9.2} GB", gb(unique_on_disk));
    let drive = disk_space(root);
    match &drive {
        Ok((total, free)) => {
            let used = total - free;
            println!("Windows reports used:             {:>9.2} GB", gb(used));
            println!(
                "Used but not visible to us:       {:>9.2} GB  (NTFS metadata, System Volume Information, WindowsApps, denied folders)",
                gb(used) - gb(unique_on_disk)
            );
        }
        Err(err) => println!("Windows reports used:             unavailable ({err})"),
    }

    // JSON for the chart. `on_disk_unique_bytes` counts each file once, so the
    // folders + unseen + free add up to the drive size.
    let mut json = String::new();
    let _ = writeln!(json, "{{");
    let _ = writeln!(json, "  \"root\": {},", json_string(&root.display().to_string()));
    let _ = writeln!(json, "  \"elapsed_secs\": {:.3},", elapsed.as_secs_f64());
    if let Ok((total, free)) = drive {
        let used = total - free;
        let _ = writeln!(json, "  \"drive_total_bytes\": {total},");
        let _ = writeln!(json, "  \"drive_free_bytes\": {free},");
        let _ = writeln!(json, "  \"drive_used_bytes\": {used},");
        let _ = writeln!(json, "  \"unseen_used_bytes\": {},", used.saturating_sub(unique_on_disk));
    }
    let _ = writeln!(json, "  \"listed_bytes\": {logical},");
    let _ = writeln!(json, "  \"on_disk_unique_bytes\": {unique_on_disk},");
    let _ = writeln!(json, "  \"hardlink_dup_bytes\": {dup_allocated},");
    let _ = writeln!(json, "  \"folders\": [");
    folders.sort_by(|a, b| {
        let ka = a.totals.allocated - a.dup_allocated;
        let kb = b.totals.allocated - b.dup_allocated;
        kb.cmp(&ka)
    });
    for (i, f) in folders.iter().enumerate() {
        let comma = if i + 1 < folders.len() { "," } else { "" };
        let _ = writeln!(
            json,
            "    {{ \"name\": {}, \"files\": {}, \"listed_bytes\": {}, \"on_disk_unique_bytes\": {}, \"hardlink_dup_bytes\": {} }}{comma}",
            json_string(&f.name),
            f.totals.files,
            f.totals.logical,
            f.totals.allocated - f.dup_allocated,
            f.dup_allocated
        );
    }
    let _ = writeln!(json, "  ]");
    let _ = writeln!(json, "}}");
    write_json(json_path, &json)?;
    println!("Wrote {}", json_path.display());
    println!("Elapsed: {elapsed:.2?}");
    Ok(())
}
