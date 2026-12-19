//! Squarified treemap layout (Bruls, Huizing & van Wijk, 2000).
//!
//! Pure functions from sizes and a rectangle to rectangles: no GUI types, so
//! they're unit-tested here and the app only paints what they return.
//!
//! The idea: fill the rectangle in rows along its shorter side. Keep adding the
//! next (smaller) item to the current row while that makes the row's worst
//! aspect ratio better; when it would make it worse, close the row and start a
//! new one in the space left. Rectangles stay close to square, so they stay
//! readable and easy to point at.

use crate::tree::{Kind, NodeId, Tree};

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x, y, w, h }
    }

    pub fn area(&self) -> f32 {
        self.w * self.h
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }

    /// Shrunk by `d` on every side (never below zero size).
    pub fn inset(&self, d: f32) -> Rect {
        Rect::new(self.x + d, self.y + d, (self.w - 2.0 * d).max(0.0), (self.h - 2.0 * d).max(0.0))
    }
}

/// The worst aspect ratio in a row of total area `sum`, smallest item `min`,
/// largest `max`, laid along a side of length `side`.
fn worst(sum: f64, min: f64, max: f64, side: f64) -> f64 {
    let s2 = side * side;
    let sum2 = sum * sum;
    (s2 * max / sum2).max(sum2 / (s2 * min))
}

/// Lay out `sizes` in `area`. `sizes` should be sorted largest first (the
/// rectangles come out squarer); zeros get empty rectangles. Returns one
/// rectangle per size, in the same order.
pub fn squarify(sizes: &[u64], area: Rect) -> Vec<Rect> {
    let mut out = vec![Rect::new(area.x, area.y, 0.0, 0.0); sizes.len()];
    let total: f64 = sizes.iter().map(|&s| s as f64).sum();
    if total <= 0.0 || area.w <= 0.0 || area.h <= 0.0 {
        return out;
    }
    // Work in f64 so long rows don't accumulate f32 rounding error.
    let scale = f64::from(area.w) * f64::from(area.h) / total;
    let (mut x, mut y, mut w, mut h) = (f64::from(area.x), f64::from(area.y), f64::from(area.w), f64::from(area.h));

    let mut i = 0;
    while i < sizes.len() {
        if sizes[i] == 0 {
            i += 1;
            continue;
        }
        let side = w.min(h);
        // Grow the row i..j while its worst aspect ratio keeps improving.
        let (mut j, mut sum, mut min, mut max, mut best) = (i, 0.0, f64::INFINITY, 0.0f64, f64::INFINITY);
        while j < sizes.len() {
            if sizes[j] == 0 {
                j += 1;
                continue;
            }
            let a = sizes[j] as f64 * scale;
            let (s, mn, mx) = (sum + a, min.min(a), max.max(a));
            let r = worst(s, mn, mx, side);
            if sum > 0.0 && r > best {
                break;
            }
            (sum, min, max, best) = (s, mn, mx, r);
            j += 1;
        }
        // Lay the row along the short side; its thickness gives it area `sum`.
        let thick = if side > 0.0 { sum / side } else { 0.0 };
        let mut pos = 0.0;
        for k in i..j {
            let a = sizes[k] as f64 * scale;
            let len = if thick > 0.0 { a / thick } else { 0.0 };
            out[k] = if w >= h {
                // A column at the left edge.
                Rect::new(x as f32, (y + pos) as f32, thick as f32, len as f32)
            } else {
                // A row along the top edge.
                Rect::new((x + pos) as f32, y as f32, len as f32, thick as f32)
            };
            pos += len;
        }
        if w >= h {
            x += thick;
            w = (w - thick).max(0.0);
        } else {
            y += thick;
            h = (h - thick).max(0.0);
        }
        i = j;
    }
    out
}

/// One rectangle of the nested treemap.
#[derive(Clone, Copy, Debug)]
pub struct Tile {
    pub node: NodeId,
    pub rect: Rect,
    pub depth: u16,
    /// A folder: drawn as a background frame, its children on top.
    pub is_dir: bool,
}

/// Lay out the folder `root` of `tree` in `area`, nested by folder.
///
/// Tiles come parent first, so painting them in order puts children on top
/// and searching them backwards finds the deepest tile under the pointer.
/// Items whose rectangle would be thinner than `min_side` aren't emitted:
/// their area shows as their parent folder's background. Folders leave a
/// `pad`-wide margin so the nesting stays visible.
pub fn layout_tree(tree: &Tree, root: NodeId, area: Rect, min_side: f32, pad: f32) -> Vec<Tile> {
    const MAX_TILES: usize = 500_000; // a safety cap on paint work
    let mut tiles = Vec::new();
    let mut stack = vec![(root, area, 0u16)];
    let mut sizes = Vec::new();
    while let Some((id, rect, depth)) = stack.pop() {
        if tiles.len() >= MAX_TILES {
            break;
        }
        let node = tree.node(id);
        if node.kind != Kind::Dir {
            tiles.push(Tile { node: id, rect, depth, is_dir: false });
            continue;
        }
        tiles.push(Tile { node: id, rect, depth, is_dir: true });
        let inner = if rect.w > 4.0 * pad && rect.h > 4.0 * pad { rect.inset(pad) } else { rect };
        sizes.clear();
        sizes.extend(node.children.iter().map(|&c| tree.node(c).on_disk));
        let rects = squarify(&sizes, inner);
        // Pushed in reverse so the stack pops them largest first.
        for (&child, r) in node.children.iter().zip(rects).rev() {
            if r.w >= min_side && r.h >= min_side {
                stack.push((child, r, depth + 1));
            }
        }
    }
    tiles
}

/// The deepest tile under the point, as an index into `tiles`.
pub fn hit_test(tiles: &[Tile], x: f32, y: f32) -> Option<usize> {
    tiles.iter().rposition(|t| t.rect.contains(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f32 = 0.01;

    fn check_partition(sizes: &[u64], area: Rect) -> Vec<Rect> {
        let rects = squarify(sizes, area);
        assert_eq!(rects.len(), sizes.len());
        let total: f64 = sizes.iter().map(|&s| s as f64).sum();
        for (r, &s) in rects.iter().zip(sizes) {
            // Inside the area.
            assert!(r.x >= area.x - EPS && r.y >= area.y - EPS, "{r:?}");
            assert!(r.x + r.w <= area.x + area.w + EPS && r.y + r.h <= area.y + area.h + EPS, "{r:?}");
            // Area proportional to size.
            let want = (s as f64 / total) as f32 * area.area();
            assert!((r.area() - want).abs() <= want * 0.001 + EPS, "{r:?} want {want}");
        }
        // No two rectangles overlap.
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                let ox = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
                let oy = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
                assert!(ox <= EPS || oy <= EPS, "{a:?} overlaps {b:?}");
            }
        }
        rects
    }

    #[test]
    fn the_papers_example_partitions_exactly() {
        // Bruls et al.'s worked example: 6,6,4,3,2,2,1 in a 6x4 rectangle.
        let rects = check_partition(&[6, 6, 4, 3, 2, 2, 1], Rect::new(0.0, 0.0, 6.0, 4.0));
        // The first row is the two 6s stacked in a 3-wide column at the left.
        assert!((rects[0].w - 3.0).abs() < EPS && (rects[0].h - 2.0).abs() < EPS);
        assert!((rects[1].y - 2.0).abs() < EPS);
    }

    #[test]
    fn many_sizes_partition_and_stay_squarish() {
        let sizes: Vec<u64> = (1..=200u64).rev().map(|i| i * i).collect();
        let rects = check_partition(&sizes, Rect::new(10.0, 20.0, 1600.0, 900.0));
        // The big items should be close to square.
        for r in &rects[..20] {
            let ratio = r.w.max(r.h) / r.w.min(r.h);
            assert!(ratio < 3.0, "{r:?}");
        }
    }

    #[test]
    fn one_item_fills_the_area_and_zeros_are_empty() {
        let area = Rect::new(5.0, 5.0, 100.0, 50.0);
        let rects = squarify(&[42, 0, 0], area);
        assert_eq!(rects[0], area);
        assert_eq!(rects[1].area(), 0.0);
        assert!(squarify(&[], area).is_empty());
        assert!(squarify(&[0, 0], area).iter().all(|r| r.area() == 0.0));
        assert!(squarify(&[1, 2], Rect::new(0.0, 0.0, 0.0, 10.0)).iter().all(|r| r.area() == 0.0));
    }

    #[test]
    fn layout_tree_nests_and_hit_tests_the_deepest_tile() {
        let t = crate::tree::tests::sample();
        let tiles = layout_tree(&t, crate::tree::ROOT, Rect::new(0.0, 0.0, 400.0, 100.0), 2.0, 1.0);
        // root, a, big.bin, small.bin (zero-size and link copies are skipped)
        let names: Vec<_> = tiles.iter().map(|tile| t.name(tile.node).into_owned()).collect();
        assert_eq!(names, [r"D:\", "a", "big.bin", "small.bin"]);
        assert!(tiles[0].is_dir && tiles[1].is_dir && !tiles[2].is_dir);
        let big = tiles[2].rect;
        let hit = hit_test(&tiles, big.x + big.w / 2.0, big.y + big.h / 2.0).unwrap();
        assert_eq!(t.name(tiles[hit].node), "big.bin");
        assert_eq!(hit_test(&tiles, -5.0, 0.0), None);
    }
}
