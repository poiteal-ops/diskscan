//! Parallel scanner: a shared work queue of folders feeding N worker threads.
//!
//! ```text
//!            jobs (folder id + path)                listings
//!  builder ──────────────────────────▶ queue ──▶ worker 1..N ──mpsc──▶ builder
//!  (this thread: owns the Tree, turns each listing into nodes and new jobs)
//! ```
//!
//! Any idle worker takes the next folder, so one huge folder no longer leaves
//! the other threads idle (v1 gave each top-level folder its own thread). Only
//! the builder touches the `Tree`, so the tree itself needs no locking.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use std::io;

use crate::ntfs::{self, LIST_BUFFER_WORDS, RawEntry};
use crate::tree::{NodeId, ROOT, Tree};

/// Live counters for a progress display, shared with the UI thread.
/// Atomics, so the UI reads them every frame without taking a lock.
#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub folders: AtomicU64,
    pub bytes: AtomicU64,
    cancel: AtomicBool,
    current: Mutex<PathBuf>,
}

impl Progress {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// The folder most recently listed.
    pub fn current_folder(&self) -> PathBuf {
        self.current.lock().map(|p| p.clone()).unwrap_or_default()
    }
}

/// A good default: one worker per logical CPU, between 2 and 16.
pub fn default_threads() -> usize {
    thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 16)
}

struct Job {
    node: NodeId,
    path: PathBuf,
}

struct Listing {
    node: NodeId,
    path: PathBuf,
    result: io::Result<Vec<RawEntry>>,
}

/// The work queue: a `Mutex` around the jobs, and a `Condvar` that idle
/// workers sleep on until a job arrives or the queue closes.
struct Queue {
    state: Mutex<QueueState>,
    ready: Condvar,
}

struct QueueState {
    /// Used as a stack (last in, first out): depth-first order keeps the queue
    /// short and lists neighbouring folders close together in time.
    jobs: Vec<Job>,
    closed: bool,
}

impl Queue {
    fn new() -> Self {
        Queue { state: Mutex::new(QueueState { jobs: Vec::new(), closed: false }), ready: Condvar::new() }
    }

    fn push_all(&self, jobs: Vec<Job>) {
        let n = jobs.len();
        if n == 0 {
            return;
        }
        self.state.lock().unwrap().jobs.extend(jobs);
        if n == 1 {
            self.ready.notify_one();
        } else {
            self.ready.notify_all();
        }
    }

    /// Block until there's a job, or return `None` once the queue is closed.
    fn pop(&self) -> Option<Job> {
        let mut state = self.state.lock().unwrap();
        loop {
            if state.closed {
                return None;
            }
            if let Some(job) = state.jobs.pop() {
                return Some(job);
            }
            // Releases the lock while asleep, retakes it on wake-up.
            state = self.ready.wait(state).unwrap();
        }
    }

    fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        state.jobs.clear();
        drop(state);
        self.ready.notify_all();
    }
}

fn worker(queue: &Queue, tx: Sender<Listing>) {
    let mut buf = vec![0u64; LIST_BUFFER_WORDS]; // reused for every folder
    while let Some(job) = queue.pop() {
        let result = ntfs::list_dir(&job.path, &mut buf);
        if tx.send(Listing { node: job.node, path: job.path, result }).is_err() {
            return; // the builder has gone (cancelled)
        }
    }
}

/// Scan the folder `root` with `threads` workers. Returns `None` if
/// [`Progress::cancel`] was called.
pub fn scan(root: &Path, progress: &Progress, threads: usize) -> Option<Tree> {
    let start = Instant::now();
    let mut tree = Tree::new(root);
    let queue = Queue::new();
    let (tx, rx) = mpsc::channel::<Listing>();
    queue.push_all(vec![Job { node: ROOT, path: root.to_path_buf() }]);
    // Folders sent to the queue whose listing hasn't come back yet.
    let mut pending: usize = 1;

    // `thread::scope` lets the workers borrow `queue` from this stack frame:
    // the scope doesn't return until every worker thread has finished.
    thread::scope(|s| {
        for _ in 0..threads.max(1) {
            let tx = tx.clone();
            let queue = &queue;
            s.spawn(move || worker(queue, tx));
        }
        drop(tx); // only workers hold senders now

        while pending > 0 && !progress.is_cancelled() {
            let listing = match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(listing) => listing,
                Err(RecvTimeoutError::Timeout) => continue, // re-check cancel
                Err(RecvTimeoutError::Disconnected) => break, // every worker died
            };
            pending -= 1;
            let entries = match listing.result {
                Ok(entries) => entries,
                Err(_) => {
                    tree.mark_unreadable(listing.node);
                    continue;
                }
            };
            let (mut files, mut bytes) = (0u64, 0u64);
            let mut jobs = Vec::new();
            for e in entries {
                let sub_dir = (e.is_dir() && !e.is_reparse()).then(|| listing.path.join(&e.name));
                if !e.is_dir() {
                    files += 1;
                    bytes += e.allocated;
                }
                let id = tree.add_child(listing.node, e);
                if let Some(path) = sub_dir {
                    jobs.push(Job { node: id, path });
                }
            }
            pending += jobs.len();
            queue.push_all(jobs);

            progress.files.fetch_add(files, Ordering::Relaxed);
            progress.bytes.fetch_add(bytes, Ordering::Relaxed);
            progress.folders.fetch_add(1, Ordering::Relaxed);
            if let Ok(mut current) = progress.current.lock() {
                *current = listing.path;
            }
        }
        queue.close(); // wakes sleeping workers so they exit
    });

    if progress.is_cancelled() {
        return None;
    }
    tree.finish();
    tree.elapsed = start.elapsed();
    tree.scanned_at = crate::local_clock();
    tree.nodes.shrink_to_fit(); // no more nodes arrive: drop the Vec's spare room
    Some(tree)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Kind;

    #[test]
    fn scans_this_crates_source_folder() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let progress = Progress::default();
        let tree = scan(&root, &progress, 3).expect("not cancelled");
        let names: Vec<_> = tree.node(ROOT).children.iter().map(|&c| tree.name(c).into_owned()).collect();
        assert!(names.contains(&"lib.rs".to_string()), "{names:?}");
        assert!(names.contains(&"bin".to_string()), "{names:?}");
        let bin = tree.node(ROOT).children.iter().copied().find(|&c| tree.name(c) == "bin").unwrap();
        assert_eq!(tree.node(bin).kind, Kind::Dir);
        assert!(tree.node(bin).files >= 2);
        assert_eq!(tree.node(ROOT).files, progress.files.load(Ordering::Relaxed));
    }

    #[test]
    fn a_missing_root_is_unreadable_not_fatal() {
        let tree = scan(Path::new(r"Z:\does\not\exist\diskscan"), &Progress::default(), 2).unwrap();
        assert_eq!(tree.node(ROOT).kind, Kind::Unreadable);
        assert_eq!(tree.node(ROOT).unreadable, 1);
    }

    #[test]
    fn cancel_returns_none() {
        let progress = Progress::default();
        progress.cancel();
        assert!(scan(Path::new(env!("CARGO_MANIFEST_DIR")), &progress, 2).is_none());
    }
}
