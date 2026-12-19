//! What a folder holds by file type: space per type group and per extension, and its
//! largest files. Computed from the scanned tree; nothing is read from disk.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use crate::filetype::{self, Group};
use crate::tree::{Kind, NodeId, Tree};

/// Which files to pick out: one type group, or one extension.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TypeFilter {
    Group(Group),
    /// A lowercase extension; `None` for files without one.
    Ext(Option<String>),
}

impl TypeFilter {
    /// Whether a file with this name passes.
    pub fn matches(&self, name: &str) -> bool {
        let ext = filetype::extension(name);
        let group = ext.as_deref().map_or(Group::Other, filetype::group_of_ext);
        self.matches_parts(ext.as_deref(), group)
    }

    fn matches_parts(&self, ext: Option<&str>, group: Group) -> bool {
        match self {
            TypeFilter::Group(g) => *g == group,
            TypeFilter::Ext(e) => e.as_deref() == ext,
        }
    }

    pub fn label(&self) -> String {
        match self {
            TypeFilter::Group(g) => g.label().to_owned(),
            TypeFilter::Ext(e) => ext_label(e.as_deref()),
        }
    }
}

/// `.mp4`, or "(no extension)".
pub fn ext_label(ext: Option<&str>) -> String {
    ext.map_or_else(|| "(no extension)".to_owned(), |e| format!(".{e}"))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Total {
    pub bytes: u64,
    pub files: u64,
}

impl Total {
    fn add(&mut self, bytes: u64) {
        self.bytes += bytes;
        self.files += 1;
    }
}

#[derive(Debug)]
pub struct TypeStats {
    /// All files below the folder.
    pub total: Total,
    /// Per type group, indexed like [`Group::ALL`].
    pub groups: [Total; Group::ALL.len()],
    /// Per extension, largest first.
    pub exts: Vec<(Option<String>, Total)>,
    /// The largest files that pass the filter, largest first.
    pub largest: Vec<NodeId>,
}

/// Space by type in `folder` and everything below it, and its `top` largest files
/// (only those passing `filter`, if one is given).
///
/// Counts files once: hard-link copies take no extra space and are left out, as are
/// folders that couldn't be read and links that aren't followed.
pub fn type_stats(tree: &Tree, folder: NodeId, filter: Option<&TypeFilter>, top: usize) -> TypeStats {
    let mut total = Total::default();
    let mut groups = [Total::default(); Group::ALL.len()];
    let mut exts: HashMap<Option<String>, Total> = HashMap::new();
    // A min-heap of the largest so far: the smallest of them is dropped first.
    let mut largest: BinaryHeap<Reverse<(u64, NodeId)>> = BinaryHeap::with_capacity(top + 1);

    let mut stack = vec![folder];
    while let Some(id) = stack.pop() {
        let node = tree.node(id);
        match node.kind {
            Kind::Dir => stack.extend_from_slice(&node.children),
            Kind::File => {
                let bytes = node.on_disk;
                let ext = filetype::extension(&tree.name(id));
                let group = ext.as_deref().map_or(Group::Other, filetype::group_of_ext);
                total.add(bytes);
                groups[group as usize].add(bytes);
                if bytes > 0 && top > 0 && filter.is_none_or(|f| f.matches_parts(ext.as_deref(), group)) {
                    largest.push(Reverse((bytes, id)));
                    if largest.len() > top {
                        largest.pop();
                    }
                }
                exts.entry(ext).or_default().add(bytes);
            }
            Kind::HardLink | Kind::Unreadable | Kind::Link => {}
        }
    }

    let mut exts: Vec<_> = exts.into_iter().collect();
    exts.sort_by(|a, b| b.1.bytes.cmp(&a.1.bytes).then_with(|| a.0.cmp(&b.0)));
    // Sorting the Reverse values ascending puts the largest files first.
    let largest = largest.into_sorted_vec().into_iter().map(|Reverse((_, id))| id).collect();
    TypeStats { total, groups, exts, largest }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::ROOT;
    use crate::tree::tests::{dir, file, sample};
    use std::path::Path;

    #[test]
    fn group_enum_order_matches_all() {
        for (i, g) in Group::ALL.iter().enumerate() {
            assert_eq!(*g as usize, i, "{g:?}");
        }
    }

    /// D:\ { film.mp4 500, song.MP3 50, a\ { app.dll 200, b\ { clip.mp4 300, notes } } }
    fn media_tree() -> Tree {
        let mut t = Tree::new(Path::new(r"D:\"));
        t.add_child(ROOT, file("film.mp4", 500, 1));
        t.add_child(ROOT, file("song.MP3", 50, 2));
        let a = t.add_child(ROOT, dir("a"));
        t.add_child(a, file("app.dll", 200, 3));
        let b = t.add_child(a, dir("b"));
        t.add_child(b, file("clip.mp4", 300, 4));
        t.add_child(b, file("notes", 10, 5));
        t.finish();
        t
    }

    fn names(t: &Tree, ids: &[NodeId]) -> Vec<String> {
        ids.iter().map(|&id| t.name(id).into_owned()).collect()
    }

    #[test]
    fn totals_by_group_and_extension() {
        let t = media_tree();
        let s = type_stats(&t, ROOT, None, 10);
        assert_eq!(s.total, Total { bytes: 1060, files: 5 });
        assert_eq!(s.groups[Group::Media as usize], Total { bytes: 850, files: 3 });
        assert_eq!(s.groups[Group::Executable as usize], Total { bytes: 200, files: 1 });
        assert_eq!(s.groups[Group::Other as usize], Total { bytes: 10, files: 1 });
        let exts: Vec<_> = s.exts.iter().map(|(e, t)| (ext_label(e.as_deref()), t.bytes)).collect();
        assert_eq!(exts, [(".mp4".into(), 800), (".dll".into(), 200), (".mp3".into(), 50), ("(no extension)".into(), 10)]);
        assert_eq!(names(&t, &s.largest), ["film.mp4", "clip.mp4", "app.dll", "song.MP3", "notes"]);
    }

    #[test]
    fn largest_is_capped_and_filtered() {
        let t = media_tree();
        let top2 = type_stats(&t, ROOT, None, 2);
        assert_eq!(names(&t, &top2.largest), ["film.mp4", "clip.mp4"]);

        let media = type_stats(&t, ROOT, Some(&TypeFilter::Group(Group::Media)), 10);
        assert_eq!(names(&t, &media.largest), ["film.mp4", "clip.mp4", "song.MP3"]);
        assert_eq!(media.total.files, 5, "the filter only narrows the largest-files list");

        let none = type_stats(&t, ROOT, Some(&TypeFilter::Ext(None)), 10);
        assert_eq!(names(&t, &none.largest), ["notes"]);
    }

    #[test]
    fn only_looks_below_the_folder() {
        let t = media_tree();
        let a = t.node(ROOT).children.iter().copied().find(|&c| t.name(c) == "a").unwrap();
        let s = type_stats(&t, a, None, 10);
        assert_eq!(s.total, Total { bytes: 510, files: 3 });
        assert_eq!(names(&t, &s.largest), ["clip.mp4", "app.dll", "notes"]);
    }

    #[test]
    fn hard_link_copies_count_once() {
        let t = sample(); // big.bin 300, small.bin 100, plus a hard-link copy of small.bin
        let s = type_stats(&t, ROOT, None, 10);
        assert_eq!(s.total, Total { bytes: 400, files: 2 });
    }

    #[test]
    fn filter_matches_names() {
        assert!(TypeFilter::Group(Group::Media).matches("x.MKV"));
        assert!(!TypeFilter::Group(Group::Media).matches("x.dll"));
        assert!(TypeFilter::Ext(Some("dll".into())).matches("Y.DLL"));
        assert!(TypeFilter::Ext(None).matches("README"));
        assert_eq!(TypeFilter::Ext(Some("mp4".into())).label(), ".mp4");
    }
}
