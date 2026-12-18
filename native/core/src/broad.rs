//! A static broad phase for the level's boxes: a uniform grid over their bounds, built once when
//! the world is made, so a bullet's sweep is tested only against the boxes near it.
//!
//! Each cell holds a bit set of the boxes that overlap it (as closed boxes). A swept segment
//! visits the cells its bounding box overlaps and tests the boxes in their union, in index
//! order, so the earliest contact and its tie-break (the lowest index) are exactly what testing
//! every box in turn gives ([`first_box_hit_linear`], the reference): a box the segment can touch
//! shares a point with the segment's bounding box, and that point's cell is among those visited.
//!
//! A query allocates nothing; the grid's storage is fixed when it is built.

use crate::fixed::Vec3;
use crate::shape::{sweep_box, Aabb};

/// The smallest cell, as a power of two in mm (512 mm). Cells grow (doubling) until no axis has
/// more than [`MAX_CELLS_PER_AXIS`] of them.
const MIN_CELL_SHIFT: u32 = 9;
const MAX_CELLS_PER_AXIS: i64 = 32;

/// The level's boxes, and the grid over them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct BoxGrid {
    boxes: Box<[Aabb]>,
    /// The grid's lowest corner (the boxes' lowest corner), in mm.
    origin: [i64; 3],
    /// Cells per axis (0 with no boxes).
    dims: [i64; 3],
    /// A cell's size is `1 << shift` mm on every axis.
    shift: u32,
    /// 64-bit words per cell's bit set.
    words: usize,
    /// Cell `(x, y, z)`'s bit set starts at `((z × dims.y + y) × dims.x + x) × words`.
    cells: Box<[u64]>,
}

impl BoxGrid {
    /// A grid over `boxes`. The only allocations it makes.
    #[must_use]
    pub fn new(boxes: &[Aabb]) -> Self {
        let Some(first) = boxes.first() else {
            return Self::default();
        };
        let (mut lo, mut hi) = (first.min.wide(), first.max.wide());
        for b in boxes {
            let (bl, bh) = (b.min.wide(), b.max.wide());
            for i in 0..3 {
                lo[i] = lo[i].min(bl[i]);
                hi[i] = hi[i].max(bh[i]);
            }
        }
        let mut shift = MIN_CELL_SHIFT;
        let dims = loop {
            let dims: [i64; 3] = std::array::from_fn(|i| ((hi[i] - lo[i]) >> shift) + 1);
            if dims.iter().all(|&d| d <= MAX_CELLS_PER_AXIS) {
                break dims;
            }
            shift += 1;
        };
        let words = boxes.len().div_ceil(64);
        let count = usize::try_from(dims[0] * dims[1] * dims[2]).unwrap_or(0) * words;
        let mut grid = Self {
            boxes: boxes.into(),
            origin: lo,
            dims,
            shift,
            words,
            cells: vec![0; count].into_boxed_slice(),
        };
        for (i, b) in boxes.iter().enumerate() {
            let range = grid.cell_range(b).expect("a box is inside the grid");
            grid.for_each_cell(range, |grid, cell| {
                grid.cells[cell + i / 64] |= 1 << (i % 64);
            });
        }
        grid
    }

    /// The boxes, in the level's order.
    #[must_use]
    pub fn boxes(&self) -> &[Aabb] {
        &self.boxes
    }

    /// The cells `area` overlaps, as inclusive index ranges per axis, clamped to the grid; `None`
    /// if it misses the grid altogether.
    fn cell_range(&self, area: &Aabb) -> Option<[(i64, i64); 3]> {
        if self.boxes.is_empty() {
            return None;
        }
        let (min, max) = (area.min.wide(), area.max.wide());
        let mut out = [(0, 0); 3];
        for i in 0..3 {
            let (a, b) = (min[i] - self.origin[i], max[i] - self.origin[i]);
            let last = self.dims[i] - 1;
            if b < 0 || (a >> self.shift) > last {
                return None;
            }
            out[i] = ((a >> self.shift).max(0), (b >> self.shift).min(last));
        }
        Some(out)
    }

    /// Calls `f` with the start of each cell's bit set in `range`.
    fn for_each_cell(&mut self, range: [(i64, i64); 3], mut f: impl FnMut(&mut Self, usize)) {
        for z in range[2].0..=range[2].1 {
            for y in range[1].0..=range[1].1 {
                for x in range[0].0..=range[0].1 {
                    let cell = (z * self.dims[1] + y) * self.dims[0] + x;
                    f(self, usize::try_from(cell).unwrap_or(0) * self.words);
                }
            }
        }
    }

    /// Where the segment `p0`→`p1` first enters a box, as a sweep fraction, and which box; on a
    /// tie the lowest index. Exactly [`first_box_hit_linear`] over [`BoxGrid::boxes`].
    #[must_use]
    pub fn first_hit(&self, p0: Vec3, p1: Vec3) -> Option<(u32, usize)> {
        let seg = Aabb::new(p0, p1);
        let range = self.cell_range(&seg)?;
        let mut best: Option<(u32, usize)> = None;
        for w in 0..self.words {
            let mut set = 0_u64;
            for z in range[2].0..=range[2].1 {
                for y in range[1].0..=range[1].1 {
                    let row = (z * self.dims[1] + y) * self.dims[0];
                    let (a, b) = (row + range[0].0, row + range[0].1);
                    let (a, b) = (
                        usize::try_from(a).unwrap_or(0),
                        usize::try_from(b).unwrap_or(0),
                    );
                    for cell in a..=b {
                        set |= self.cells[cell * self.words + w];
                    }
                }
            }
            while set != 0 {
                let i = w * 64 + set.trailing_zeros() as usize;
                set &= set - 1;
                if let Some(t) = sweep_box(p0, p1, &self.boxes[i]) {
                    if best.is_none_or(|(b, _)| t < b) {
                        best = Some((t, i));
                    }
                }
            }
        }
        best
    }
}

/// Where the segment `p0`→`p1` first enters one of `boxes`, and which; on a tie the first listed.
/// Every box in turn: for a few boxes, and the reference for [`BoxGrid::first_hit`].
#[must_use]
pub fn first_box_hit_linear(boxes: &[Aabb], p0: Vec3, p1: Vec3) -> Option<(u32, usize)> {
    boxes
        .iter()
        .enumerate()
        .filter_map(|(i, b)| Some((sweep_box(p0, p1, b)?, i)))
        .reduce(|best, next| if next.0 < best.0 { next } else { best })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::LevelDesc;
    use crate::test_rng::Lcg;

    fn point(rng: &mut Lcg, lo: Vec3, hi: Vec3) -> Vec3 {
        Vec3::new(
            rng.range(lo.x, hi.x),
            rng.range(lo.y, hi.y),
            rng.range(lo.z, hi.z),
        )
    }

    /// A segment from somewhere in (or a little outside) `area`: short like a tick's flight,
    /// long like a piece of a long step, axis-aligned, or a single point.
    fn segment(rng: &mut Lcg, area: &Aabb) -> (Vec3, Vec3) {
        let margin = Vec3::new(600, 600, 600);
        let p0 = point(rng, area.min - margin, area.max + margin);
        let reach = rng.pick(&[0, 1, 40, 120, 700, 3_000, 16_384]);
        let r = Vec3::new(reach, reach, reach);
        let mut d = point(rng, -r, r);
        match rng.next() % 5 {
            0 => d = Vec3::new(0, d.y, 0),
            1 => d = Vec3::ZERO,
            _ => {}
        }
        (p0, p0 + d)
    }

    fn agree(grid: &BoxGrid, boxes: &[Aabb], rng: &mut Lcg, area: &Aabb, n: usize) -> usize {
        let mut hits = 0;
        for _ in 0..n {
            let (p0, p1) = segment(rng, area);
            let fast = grid.first_hit(p0, p1);
            assert_eq!(fast, first_box_hit_linear(boxes, p0, p1), "{p0:?} {p1:?}");
            hits += usize::from(fast.is_some());
        }
        hits
    }

    #[test]
    fn the_grid_finds_exactly_what_testing_every_box_finds_in_the_arena() {
        let boxes = LevelDesc::arena().boxes;
        let grid = BoxGrid::new(&boxes);
        assert_eq!(grid.boxes(), &boxes[..]);
        let area = Aabb::new(
            Vec3::new(-4_200, -200, -5_700),
            Vec3::new(4_200, 3_200, 2_700),
        );
        let hits = agree(&grid, &boxes, &mut Lcg(0xa7e4a), &area, 200_000);
        assert!(hits > 20_000, "{hits}");
    }

    #[test]
    fn the_grid_finds_exactly_what_testing_every_box_finds_in_random_levels() {
        // Differential, over seeded random levels: few boxes and many (more than one 64-bit word
        // of them), overlapping, flat, tiny, huge and far out (so cells grow past the minimum),
        // with segments inside, across and outside the grid.
        let mut rng = Lcg(0x9e1d);
        for level in 0..300 {
            let n = rng.pick(&[1, 2, 7, 10, 40, 64, 65, 130]);
            let span = rng.pick(&[2_000, 8_000, 40_000, 1_000_000]);
            let s = Vec3::new(span, span / 2, span);
            let size = rng.pick(&[0, 10, 500, 3_000, span]);
            let boxes: Vec<Aabb> = (0..n)
                .map(|_| {
                    let c = point(&mut rng, -s, s);
                    let h = Vec3::new(size, size, size);
                    let h = point(&mut rng, Vec3::ZERO, h);
                    Aabb::from_center(c, h)
                })
                .collect();
            let grid = BoxGrid::new(&boxes);
            let area = Aabb::new(-s, s);
            agree(&grid, &boxes, &mut rng, &area, 600);
            // Segments aimed at a box: from near it to near it, so contacts are common.
            for _ in 0..300 {
                let b = rng.pick(&boxes);
                let near = b.grown(50);
                let (p0, p1) = (
                    point(&mut rng, near.min, near.max),
                    point(&mut rng, near.min, near.max),
                );
                let p0 = if level % 2 == 0 {
                    p0
                } else {
                    p0 - Vec3::new(400, 0, 0)
                };
                assert_eq!(
                    grid.first_hit(p0, p1),
                    first_box_hit_linear(&boxes, p0, p1),
                    "level {level}: {p0:?} {p1:?}"
                );
            }
        }
    }

    #[test]
    fn an_empty_grid_has_nothing_to_hit() {
        let grid = BoxGrid::new(&[]);
        assert_eq!(grid.first_hit(Vec3::ZERO, Vec3::new(10_000, 0, 0)), None);
        assert!(grid.boxes().is_empty());
    }

    #[test]
    fn ties_go_to_the_lowest_index_as_in_the_list() {
        // Two identical boxes, and a third whose face is the same plane: the first listed wins.
        let a = Aabb::new(Vec3::new(1_000, -100, -100), Vec3::new(1_100, 100, 100));
        let b = Aabb::new(Vec3::new(1_000, -500, -500), Vec3::new(1_050, 500, 500));
        let boxes = [b, a, a];
        let grid = BoxGrid::new(&boxes);
        let hit = grid.first_hit(Vec3::ZERO, Vec3::new(2_000, 0, 0));
        assert_eq!(hit.map(|h| h.1), Some(0));
        assert_eq!(
            hit,
            first_box_hit_linear(&boxes, Vec3::ZERO, Vec3::new(2_000, 0, 0))
        );
    }
}
