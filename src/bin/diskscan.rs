//! diskscan CLI.
//!
//!   diskscan [ROOT] [JSON_OUT]                  v1: per-top-level-folder table + JSON
//!   diskscan --audit [ROOT] [JSON_OUT]          v1: on-disk sizes, hard links, unseen space
//!   diskscan --tree DEPTH [ROOT] [--threads N]  v2: full tree with the parallel scanner

use std::env;
use std::error::Error;
use std::fmt::{self, Write as _};
use std::fs;
use std::io;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use diskscan::export::write_json;
use diskscan::scan::{self, Progress};
use diskscan::tree::{Kind as NodeKind, NodeId, ROOT, Tree};
use diskscan::volume::disk_space;
use diskscan::{
    FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SPARSE_FILE,
    audit, gb, human_bytes, json_string, thousands,
};

// ---------------------------------------------------------------- scanning

enum Kind {
    File { len: u64, attrs: u32 },
    Dir,
    ReparseDir,
}

fn classify(meta: &fs::Metadata) -> Kind {
    let attrs = meta.file_attributes();
    if attrs & FILE_ATTRIBUTE_DIRECTORY == 0 {
        Kind::File { len: meta.len(), attrs }
    } else if attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        Kind::ReparseDir
    } else {
        Kind::Dir
    }
}

/// Files whose listed size may differ from the space they take on disk.
#[derive(Default, Clone, Copy)]
struct Tally {
    files: u64,
    bytes: u64,
}

impl Tally {
    fn add(&mut self, len: u64) {
        self.files += 1;
        self.bytes += len;
    }
}

#[derive(Default)]
struct Totals {
    bytes: u64,
    files: u64,
    reparse_skipped: u64,
    errors: u64,
    error_samples: Vec<String>,
    sparse: Tally,
    compressed: Tally,
    reparse_files: Tally,
    /// The largest sparse / compressed / reparse files seen: (bytes, path, kind).
    flagged: Vec<(u64, String, &'static str)>,
}

const MAX_FLAGGED: usize = 10;

impl Totals {
    /// Count a file. `path` is only called for unusual files, so the common
    /// case doesn't allocate a PathBuf.
    fn add_file(&mut self, len: u64, attrs: u32, path: impl FnOnce() -> PathBuf) {
        self.files += 1;
        self.bytes += len;

        let kind = if attrs & FILE_ATTRIBUTE_SPARSE_FILE != 0 {
            self.sparse.add(len);
            "sparse"
        } else if attrs & FILE_ATTRIBUTE_COMPRESSED != 0 {
            self.compressed.add(len);
            "compressed"
        } else if attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            self.reparse_files.add(len);
            "reparse"
        } else {
            return;
        };
        self.flagged.push((len, path().display().to_string(), kind));
        if self.flagged.len() > MAX_FLAGGED {
            self.flagged.sort_by_key(|f| std::cmp::Reverse(f.0));
            self.flagged.truncate(MAX_FLAGGED);
        }
    }

    fn record_error(&mut self, path: &Path, err: &io::Error) {
        self.errors += 1;
        if self.error_samples.len() < 5 {
            self.error_samples.push(format!("{}: {}", path.display(), err));
        }
    }

    fn skipped(&self) -> u64 {
        self.errors + self.reparse_skipped
    }
}

fn scan_dir(top: &Path) -> Totals {
    let mut totals = Totals::default();
    let mut stack: Vec<PathBuf> = vec![top.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) => {
                totals.record_error(&dir, &err);
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    totals.record_error(&dir, &err);
                    continue;
                }
            };
            let meta = match entry.metadata() {
                Ok(meta) => meta,
                Err(err) => {
                    totals.record_error(&entry.path(), &err);
                    continue;
                }
            };
            match classify(&meta) {
                Kind::File { len, attrs } => totals.add_file(len, attrs, || entry.path()),
                Kind::Dir => stack.push(entry.path()),
                Kind::ReparseDir => totals.reparse_skipped += 1,
            }
        }
    }
    totals
}

/// One row of the report: a top-level folder and what was found under it.
struct FolderResult {
    name: String,
    totals: Totals,
    took: Duration,
}

// ---------------------------------------------------------------- output

fn to_json(
    root: &Path,
    results: &[FolderResult],
    loose: &Totals,
    drive: Option<(u64, u64)>,
    scanned_at_unix: u64,
    elapsed: Duration,
) -> Result<String, fmt::Error> {
    let mut out = String::new();
    writeln!(out, "{{")?;
    writeln!(out, "  \"root\": {},", json_string(&root.display().to_string()))?;
    writeln!(out, "  \"scanned_at_unix\": {scanned_at_unix},")?;
    writeln!(out, "  \"elapsed_secs\": {:.3},", elapsed.as_secs_f64())?;
    match drive {
        Some((total, free)) => {
            writeln!(out, "  \"drive_total_bytes\": {total},")?;
            writeln!(out, "  \"drive_free_bytes\": {free},")?;
            writeln!(out, "  \"drive_used_bytes\": {},", total - free)?;
        }
        None => {
            writeln!(out, "  \"drive_total_bytes\": null,")?;
            writeln!(out, "  \"drive_free_bytes\": null,")?;
            writeln!(out, "  \"drive_used_bytes\": null,")?;
        }
    }
    writeln!(
        out,
        "  \"root_files\": {{ \"bytes\": {}, \"files\": {} }},",
        loose.bytes, loose.files
    )?;
    writeln!(out, "  \"folders\": [")?;
    for (i, r) in results.iter().enumerate() {
        let comma = if i + 1 < results.len() { "," } else { "" };
        writeln!(
            out,
            "    {{ \"name\": {}, \"bytes\": {}, \"files\": {}, \"skipped_errors\": {}, \"skipped_reparse\": {} }}{comma}",
            json_string(&r.name),
            r.totals.bytes,
            r.totals.files,
            r.totals.errors,
            r.totals.reparse_skipped
        )?;
    }
    writeln!(out, "  ]")?;
    writeln!(out, "}}")?;
    Ok(out)
}

fn print_report(root: &Path, results: &[FolderResult], loose: &Totals, drive: Option<(u64, u64)>) {
    println!("{:<28} {:>9} {:>11} {:>8} {:>7}", "Folder", "GB", "Files", "Skipped", "Secs");
    println!("{}", "-".repeat(67));
    for r in results {
        println!(
            "{:<28} {:>9.2} {:>11} {:>8} {:>7.2}",
            r.name,
            gb(r.totals.bytes),
            r.totals.files,
            r.totals.skipped(),
            r.took.as_secs_f64()
        );
    }
    println!(
        "{:<28} {:>9.2} {:>11} {:>8}",
        "(files at root)",
        gb(loose.bytes),
        loose.files,
        loose.skipped()
    );

    let scanned_bytes: u64 = results.iter().map(|r| r.totals.bytes).sum::<u64>() + loose.bytes;
    let scanned_files: u64 = results.iter().map(|r| r.totals.files).sum::<u64>() + loose.files;
    println!("{}", "-".repeat(67));
    println!("{:<28} {:>9.2} {:>11}", "Scanned total", gb(scanned_bytes), scanned_files);

    match drive {
        Some((total, free)) => {
            let used = total - free;
            println!(
                "\nDrive {}: size {:.2} GB, used {:.2} GB, free {:.2} GB",
                root.display(),
                gb(total),
                gb(used),
                gb(free)
            );
            println!("Scanned minus used: {:+.2} GB", gb(scanned_bytes) - gb(used));
        }
        None => println!("\nDrive space: unavailable"),
    }

    let skipped: Vec<&String> = results
        .iter()
        .flat_map(|r| r.totals.error_samples.iter())
        .chain(loose.error_samples.iter())
        .collect();
    if !skipped.is_empty() {
        println!("\nSkipped (first few per folder):");
        for s in skipped {
            println!("  {s}");
        }
    }

    // Files whose listed size can exceed their size on disk.
    let all = || results.iter().map(|r| &r.totals).chain(std::iter::once(loose));
    let sum = |pick: fn(&Totals) -> Tally| {
        all().fold(Tally::default(), |acc, t| {
            let x = pick(t);
            Tally { files: acc.files + x.files, bytes: acc.bytes + x.bytes }
        })
    };
    println!("\nListed size of files that may take less space on disk:");
    for (label, tally) in [
        ("sparse", sum(|t| t.sparse)),
        ("compressed", sum(|t| t.compressed)),
        ("reparse-point files", sum(|t| t.reparse_files)),
    ] {
        println!("  {:<20} {:>9.2} GB in {} files", label, gb(tally.bytes), tally.files);
    }
    let mut flagged: Vec<&(u64, String, &str)> = all().flat_map(|t| t.flagged.iter()).collect();
    flagged.sort_by_key(|f| std::cmp::Reverse(f.0));
    for (len, path, kind) in flagged.into_iter().take(MAX_FLAGGED) {
        println!("    {:>9.2} GB  {:<10} {}", gb(*len), kind, path);
    }
}

// ---------------------------------------------------------------- main

fn main() -> Result<(), Box<dyn Error>> {
    let mut args: Vec<std::ffi::OsString> = env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "--tree") {
        return tree_mode(&args[1..]);
    }
    let audit = args.first().is_some_and(|a| a == "--audit");
    if audit {
        args.remove(0);
    }
    let mut args = args.into_iter();
    let root = args.next().map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"D:\"));
    if audit {
        let json_path = args.next().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("diskscan-audit.json"));
        audit::audit(&root, &json_path)?;
        return Ok(());
    }
    let json_path = args.next().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("diskscan.json"));

    let scanned_at_unix = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let start = Instant::now();

    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut loose = Totals::default();
    for entry in fs::read_dir(&root)? {
        let entry = entry?;
        match classify(&entry.metadata()?) {
            Kind::File { len, attrs } => loose.add_file(len, attrs, || entry.path()),
            Kind::Dir => dirs.push(entry.path()),
            Kind::ReparseDir => loose.reparse_skipped += 1,
        }
    }

    // Spawn every thread first, then join. Each thread takes ownership of its
    // PathBuf (`move`), because a spawned thread may outlive `main`'s borrows.
    let handles: Vec<(String, thread::JoinHandle<(Totals, Duration)>)> = dirs
        .into_iter()
        .map(|dir| {
            let name = match dir.file_name() {
                Some(n) => n.to_string_lossy().into_owned(),
                None => dir.display().to_string(),
            };
            let handle = thread::spawn(move || {
                let t0 = Instant::now();
                let totals = scan_dir(&dir);
                (totals, t0.elapsed())
            });
            (name, handle)
        })
        .collect();

    let mut results: Vec<FolderResult> = handles
        .into_iter()
        .map(|(name, handle)| {
            let (totals, took) = handle.join().expect("scan thread panicked");
            FolderResult { name, totals, took }
        })
        .collect();
    let elapsed = start.elapsed();

    results.sort_by_key(|r| std::cmp::Reverse(r.totals.bytes));

    let drive = match disk_space(&root) {
        Ok(space) => Some(space),
        Err(err) => {
            eprintln!("warning: could not read drive space: {err}");
            None
        }
    };

    print_report(&root, &results, &loose, drive);

    let json = to_json(&root, &results, &loose, drive, scanned_at_unix, elapsed)?;
    write_json(&json_path, &json)?;
    println!("\nWrote {}", json_path.display());
    println!("Elapsed: {:.2?}", elapsed);
    Ok(())
}

// ---------------------------------------------------------------- --tree (v2 scanner)

const TREE_USAGE: &str = "usage: diskscan --tree DEPTH [ROOT] [--threads N]";

fn tree_mode(args: &[std::ffi::OsString]) -> Result<(), Box<dyn Error>> {
    let mut depth: Option<usize> = None;
    let mut root: Option<PathBuf> = None;
    let mut threads = scan::default_threads();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg == "--threads" {
            threads = it.next().and_then(|n| n.to_str()?.parse().ok()).ok_or(TREE_USAGE)?;
        } else if depth.is_none() {
            depth = Some(arg.to_str().and_then(|d| d.parse().ok()).ok_or(TREE_USAGE)?);
        } else if root.is_none() {
            root = Some(PathBuf::from(arg));
        } else {
            return Err(TREE_USAGE.into());
        }
    }
    let depth = depth.ok_or(TREE_USAGE)?;
    let root = root.unwrap_or_else(|| PathBuf::from(r"D:\"));

    let progress = Progress::default();
    let tree = scan::scan(&root, &progress, threads).ok_or("scan cancelled")?;
    print_tree(&tree, ROOT, depth, 0);

    let r = tree.node(ROOT);
    let folders = progress.folders.load(std::sync::atomic::Ordering::Relaxed);
    println!();
    println!(
        "Files: {}   folders listed: {}   unreadable folders: {}",
        thousands(r.files),
        thousands(folders),
        r.unreadable
    );
    println!(
        "On disk, each file once: {:.2} GB   hard-link copies: {:.2} GB   listed size: {:.2} GB",
        gb(r.on_disk),
        gb(r.link_dup),
        gb(r.listed)
    );
    println!(
        "Nodes: {}   tree memory (estimate): {:.0} MB   peak working set: {}",
        thousands(tree.nodes.len() as u64),
        tree.memory_estimate() as f64 / (1024.0 * 1024.0),
        peak_working_set().map_or("unavailable".to_string(), |b| format!("{:.0} MB", b as f64 / (1024.0 * 1024.0)))
    );
    println!("Threads: {threads}   elapsed: {:.2?}", tree.elapsed);
    Ok(())
}

/// Print a node, then its biggest children down to `max_depth` levels.
fn print_tree(tree: &Tree, id: NodeId, max_depth: usize, depth: usize) {
    const TOP: usize = 8;
    let node = tree.node(id);
    let indent = "  ".repeat(depth);
    let note = match node.kind {
        NodeKind::HardLink => "  (hard-link copy)",
        NodeKind::Unreadable => "  (could not be read)",
        NodeKind::Link => "  (link, not followed)",
        NodeKind::Dir | NodeKind::File => "",
    };
    let folder_mark = if node.is_dir() && id != ROOT { "\\" } else { "" };
    println!(
        "{indent}{:>10} {:>11} files  {}{folder_mark}{note}",
        human_bytes(node.on_disk),
        thousands(node.files),
        tree.name(id)
    );
    if depth >= max_depth {
        return;
    }
    for &c in node.children.iter().take(TOP) {
        print_tree(tree, c, max_depth, depth + 1);
    }
    if node.children.len() > TOP {
        println!("{indent}  ... {} more", node.children.len() - TOP);
    }
}

/// The process's peak working set (RAM in use at its highest), in bytes.
fn peak_working_set() -> Option<usize> {
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: the counters struct is plain data; we pass its true size, and
    // GetCurrentProcess returns a pseudo-handle that needs no closing.
    unsafe {
        let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        (GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) != 0).then_some(counters.PeakWorkingSetSize)
    }
}
