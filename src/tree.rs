//! The scanned tree, held in one `Vec<Node>` and addressed by index.
//!
//! An arena of indices instead of `Rc<RefCell<Node>>`: a node refers to its
//! parent and children by `NodeId` (a `u32`), so there are no reference cycles
//! and no runtime borrow checks, and the whole tree is freed in one go.
//!
//! Invariant: a child always has a larger index than its parent (a node is
//! created when its parent's listing is read). [`Tree::finish`] relies on it to
//! total every folder in one backwards pass.

use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::ntfs::RawEntry;

pub type NodeId = u32;
pub const NO_PARENT: NodeId = NodeId::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A folder that was listed.
    Dir,
    /// A file; the first name of a hard-linked file carries its bytes.
    File,
    /// A further name of a hard-linked file: 0 bytes on disk, since the first
    /// name already counts them (its size is kept in `link_dup`).
    HardLink,
    /// A folder that could not be listed (access denied, ...).
    Unreadable,
    /// A junction or symbolic link to a folder; never followed.
    Link,
}

#[derive(Debug)]
pub struct Node {
    /// The name in its folder; for the root, the full path that was scanned.
    pub name: Box<OsStr>,
    pub parent: NodeId,
    /// Sorted by `on_disk`, largest first, after [`Tree::finish`].
    pub children: Vec<NodeId>,
    pub kind: Kind,
    /// NTFS file ID (files only; 0 = unknown).
    pub file_id: u64,
    /// Space on disk, each file counted once. For a folder, the sum below it.
    pub on_disk: u64,
    /// Listed size, every name counted (what Explorer's "Size" adds up).
    pub listed: u64,
    /// Space on disk of hard-link copies, which `on_disk` leaves out.
    pub link_dup: u64,
    /// File names (hard-link copies included).
    pub files: u64,
    /// Folders below (or this one) that could not be read.
    pub unreadable: u32,
}

impl Node {
    fn new(name: Box<OsStr>, parent: NodeId, kind: Kind) -> Self {
        Node {
            name,
            parent,
            children: Vec::new(),
            kind,
            file_id: 0,
            on_disk: 0,
            listed: 0,
            link_dup: 0,
            files: 0,
            unreadable: 0,
        }
    }

    pub fn is_dir(&self) -> bool {
        self.kind == Kind::Dir
    }
}

pub struct Tree {
    pub nodes: Vec<Node>,
    /// File ID -> the node that carries that file's bytes.
    ids: HashMap<u64, NodeId>,
    /// How long the scan took.
    pub elapsed: Duration,
    /// Local time the scan finished, "HH:MM".
    pub scanned_at: String,
}

pub const ROOT: NodeId = 0;

impl Tree {
    pub fn new(root: &Path) -> Tree {
        Tree {
            nodes: vec![Node::new(root.as_os_str().into(), NO_PARENT, Kind::Dir)],
            ids: HashMap::new(),
            elapsed: Duration::ZERO,
            scanned_at: String::new(),
        }
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id as usize]
    }

    pub fn root_path(&self) -> &Path {
        Path::new(&self.nodes[ROOT as usize].name)
    }

    /// Add one entry of `parent`'s listing; returns the new node's id.
    pub fn add_child(&mut self, parent: NodeId, e: RawEntry) -> NodeId {
        let id = NodeId::try_from(self.nodes.len()).expect("more than 4 billion entries");
        let kind = match (e.is_dir(), e.is_reparse()) {
            (true, true) => Kind::Link,
            (true, false) => Kind::Dir,
            (false, _) => Kind::File,
        };
        let mut node = Node::new(e.name.into_boxed_os_str(), parent, kind);
        if kind == Kind::File {
            node.file_id = e.file_id;
            node.listed = e.size;
            node.files = 1;
            node.on_disk = e.allocated;
            if e.file_id != 0 {
                match self.ids.entry(e.file_id) {
                    Entry::Vacant(v) => {
                        v.insert(id);
                    }
                    Entry::Occupied(_) => {
                        node.kind = Kind::HardLink;
                        node.link_dup = e.allocated;
                        node.on_disk = 0;
                    }
                }
            }
        }
        self.nodes.push(node);
        self.nodes[parent as usize].children.push(id);
        id
    }

    pub fn mark_unreadable(&mut self, id: NodeId) {
        let node = &mut self.nodes[id as usize];
        node.kind = Kind::Unreadable;
        node.unreadable = 1;
    }

    /// Total every folder and sort every folder's children, largest first.
    pub fn finish(&mut self) {
        // Children have larger indices than their parents, so walking backwards
        // totals each folder after all of its sub-folders.
        for i in (0..self.nodes.len()).rev() {
            if self.nodes[i].kind != Kind::Dir {
                continue;
            }
            let (mut on_disk, mut listed, mut link_dup, mut files, mut unreadable) = (0, 0, 0, 0, 0);
            for &c in &self.nodes[i].children {
                let c = &self.nodes[c as usize];
                on_disk += c.on_disk;
                listed += c.listed;
                link_dup += c.link_dup;
                files += c.files;
                unreadable += c.unreadable;
            }
            let n = &mut self.nodes[i];
            (n.on_disk, n.listed, n.link_dup, n.files, n.unreadable) = (on_disk, listed, link_dup, files, unreadable);
        }
        for i in 0..self.nodes.len() {
            if self.nodes[i].children.len() < 2 {
                continue;
            }
            // Take the Vec out so we can read other nodes while sorting it.
            let mut kids = std::mem::take(&mut self.nodes[i].children);
            kids.sort_by(|&a, &b| {
                let (a, b) = (&self.nodes[a as usize], &self.nodes[b as usize]);
                b.on_disk.cmp(&a.on_disk).then_with(|| a.name.cmp(&b.name))
            });
            self.nodes[i].children = kids;
        }
    }

    /// The node's name for display (the full path for the root).
    pub fn name(&self, id: NodeId) -> Cow<'_, str> {
        self.node(id).name.to_string_lossy()
    }

    /// The node's full path, rebuilt by walking up to the root.
    pub fn path(&self, id: NodeId) -> PathBuf {
        let mut parts: Vec<&OsStr> = self.ancestors(id).map(|a| &*self.node(a).name).collect();
        parts.reverse();
        let mut path = PathBuf::new();
        for p in parts {
            path.push(p);
        }
        path
    }

    /// `id`, its parent, its grandparent, ... up to the root.
    pub fn ancestors(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(Some(id), |&n| {
            let p = self.node(n).parent;
            (p != NO_PARENT).then_some(p)
        })
    }

    /// The child of `folder` that is `id` or contains it, if `id` is below `folder`.
    pub fn child_toward(&self, folder: NodeId, id: NodeId) -> Option<NodeId> {
        self.ancestors(id).find(|&a| self.node(a).parent == folder)
    }

    /// Replace the folder `at` with a fresh scan of it (`sub`, rooted at the
    /// same path). The old nodes stay in the arena, unreachable, so every
    /// `NodeId` held elsewhere stays valid.
    pub fn graft(&mut self, at: NodeId, sub: Tree) {
        // 1. Forget the file IDs of the old subtree.
        let mut stack: Vec<NodeId> = self.node(at).children.clone();
        while let Some(n) = stack.pop() {
            let node = &self.nodes[n as usize];
            if node.kind == Kind::File && node.file_id != 0 && self.ids.get(&node.file_id) == Some(&n) {
                self.ids.remove(&node.file_id);
            }
            stack.extend_from_slice(&node.children);
        }

        // 2. Append the new nodes. Sub's node k (k >= 1) becomes offset + k;
        //    sub's root becomes `at`.
        let offset = self.nodes.len() as NodeId - 1;
        let map = |k: NodeId| if k == ROOT { at } else { k + offset };
        let mut sub_nodes = sub.nodes.into_iter();
        let sub_root = sub_nodes.next().expect("a tree always has a root");
        for mut node in sub_nodes {
            node.parent = map(node.parent);
            for c in &mut node.children {
                *c = map(*c);
            }
            let id = self.nodes.len() as NodeId;
            if node.kind == Kind::File && node.file_id != 0 {
                match self.ids.entry(node.file_id) {
                    Entry::Vacant(v) => {
                        v.insert(id);
                    }
                    Entry::Occupied(_) => {
                        // Its first name is outside the rescanned folder.
                        node.kind = Kind::HardLink;
                        node.link_dup = node.on_disk;
                        node.on_disk = 0;
                    }
                }
            }
            self.nodes.push(node);
        }
        let at_node = &mut self.nodes[at as usize];
        at_node.children = sub_root.children.into_iter().map(map).collect();
        at_node.kind = sub_root.kind;
        at_node.unreadable = sub_root.unreadable;
        // Children still have larger indices than parents: the new nodes are
        // appended after `at` and after each other in their original order.
        self.finish();
    }

    /// Whether `id` is still part of the tree (a rescan leaves the old nodes of
    /// the rescanned folder behind, unreachable).
    pub fn is_live(&self, id: NodeId) -> bool {
        if id as usize >= self.nodes.len() {
            return false;
        }
        let mut n = id;
        loop {
            let p = self.node(n).parent;
            if p == NO_PARENT {
                return n == ROOT;
            }
            if !self.node(p).children.contains(&n) {
                return false;
            }
            n = p;
        }
    }

    /// Nodes reachable from the root (rescans leave old nodes behind).
    pub fn live_nodes(&self) -> usize {
        let mut count = 0;
        let mut stack = vec![ROOT];
        while let Some(n) = stack.pop() {
            count += 1;
            stack.extend_from_slice(&self.node(n).children);
        }
        count
    }

    /// Approximate heap use of the tree, in bytes.
    pub fn memory_estimate(&self) -> usize {
        let nodes = self.nodes.capacity() * std::mem::size_of::<Node>();
        let names: usize = self.nodes.iter().map(|n| n.name.len()).sum();
        let kids: usize = self.nodes.iter().map(|n| n.children.capacity() * 4).sum();
        // hashbrown: key + value + 1 control byte per bucket.
        let ids = self.ids.capacity() * (8 + 4 + 1);
        nodes + names + kids + ids
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::ffi::OsString;

    pub fn file(name: &str, allocated: u64, id: u64) -> RawEntry {
        RawEntry { name: OsString::from(name), attrs: 0x20, size: allocated - 1, allocated, file_id: id }
    }

    pub fn dir(name: &str) -> RawEntry {
        RawEntry { name: OsString::from(name), attrs: 0x10, size: 0, allocated: 0, file_id: 0 }
    }

    /// D:\  { a\ { big.bin 300, link.bin (hard link to small.bin) }, small.bin 100, j (junction), locked\ }
    pub fn sample() -> Tree {
        let mut t = Tree::new(Path::new(r"D:\"));
        let small = t.add_child(ROOT, file("small.bin", 100, 2));
        let a = t.add_child(ROOT, dir("a"));
        t.add_child(ROOT, RawEntry { attrs: 0x10 | 0x400, ..dir("j") });
        let locked = t.add_child(ROOT, dir("locked"));
        t.mark_unreadable(locked);
        t.add_child(a, file("big.bin", 300, 1));
        let link = t.add_child(a, file("link.bin", 100, 2));
        t.finish();
        assert_eq!(t.node(small).kind, Kind::File);
        assert_eq!(t.node(link).kind, Kind::HardLink);
        t
    }

    #[test]
    fn finish_totals_folders_and_counts_hard_links_once() {
        let t = sample();
        let root = t.node(ROOT);
        assert_eq!(root.on_disk, 400); // 300 + 100, the link copy not again
        assert_eq!(root.link_dup, 100);
        assert_eq!(root.files, 3);
        assert_eq!(root.unreadable, 1);
        assert_eq!(root.listed, 299 + 99 + 99);
        // Sorted largest first: a (300), small.bin (100), then the 0-byte ones by name.
        let names: Vec<_> = root.children.iter().map(|&c| t.name(c).into_owned()).collect();
        assert_eq!(names, ["a", "small.bin", "j", "locked"]);
    }

    #[test]
    fn paths_and_ancestors() {
        let t = sample();
        let a = t.node(ROOT).children[0];
        let big = t.node(a).children[0];
        assert_eq!(t.path(big), PathBuf::from(r"D:\a\big.bin"));
        assert_eq!(t.path(ROOT), PathBuf::from(r"D:\"));
        assert_eq!(t.ancestors(big).collect::<Vec<_>>(), vec![big, a, ROOT]);
        assert_eq!(t.child_toward(ROOT, big), Some(a));
        assert_eq!(t.child_toward(a, big), Some(big));
        assert_eq!(t.child_toward(big, a), None);
    }

    #[test]
    fn graft_replaces_a_subtree_and_keeps_hard_links_consistent() {
        let mut t = sample();
        let a = t.node(ROOT).children[0];

        // Rescan of D:\a after big.bin was deleted and new.bin (500) appeared.
        // link.bin's first name (small.bin) is outside, so it stays a copy.
        let old_big = t.node(a).children[0];
        let mut sub = Tree::new(Path::new(r"D:\a"));
        sub.add_child(ROOT, file("link.bin", 100, 2));
        sub.add_child(ROOT, file("new.bin", 500, 9));
        sub.finish();
        t.graft(a, sub);

        assert_eq!(t.node(a).on_disk, 500);
        assert_eq!(t.node(ROOT).on_disk, 600);
        assert_eq!(t.node(ROOT).link_dup, 100);
        let kids: Vec<_> = t.node(a).children.iter().map(|&c| (t.name(c).into_owned(), t.node(c).kind)).collect();
        assert_eq!(kids, [("new.bin".to_string(), Kind::File), ("link.bin".to_string(), Kind::HardLink)]);
        assert_eq!(t.path(t.node(a).children[0]), PathBuf::from(r"D:\a\new.bin"));
        assert_eq!(t.live_nodes(), 7); // root, small, a, j, locked, new, link
        assert!(!t.is_live(old_big));
        assert!(t.is_live(t.node(a).children[0]) && t.is_live(a) && t.is_live(ROOT));

        // big.bin's ID is free again: a later copy of it would carry bytes.
        assert!(!t.ids.contains_key(&1));
    }
}
