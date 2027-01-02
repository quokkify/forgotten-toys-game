//! In which order the things on the floor are drawn, so that each covers what is behind it.
//!
//! The middles of two things tell which one is further down the screen, and that is enough as long as
//! they are small. A block is not: as soon as the camera turns, whoever stands behind its near end is
//! further down than whoever stands before its far one. So a block is compared with everything that
//! it meets on the screen by where they are nearest to each other.

use std::mem;
use std::ops::Range;

use glam::Vec2;

/// Less than any gap between two things, for those that touch.
const TOUCH: f32 = 1e-3;
/// In points. Rounding may put the edges of two things side by side so far over each other.
const SLACK: f32 = 1e-2;

/// Something that stands on the floor.
pub(super) struct Piece {
    /// Two opposite corners of its ground in the world, the lower coordinates first. A figure stands
    /// on a point.
    pub ground: (Vec2, Vec2),
    /// The same for what it takes of the screen.
    pub view: (Vec2, Vec2),
    /// How far down the screen its middle is.
    pub depth: f32,
    /// Whether it has more than one tile.
    pub is_block: bool,
    /// Where it is in the items of the scene.
    pub items: Range<usize>,
}

impl Piece {
    fn meets(&self, other: &Self) -> bool {
        let reaches = |a: &Self, b: &Self| a.view.0.cmplt(b.view.1 - SLACK).all();
        reaches(self, other) && reaches(other, self)
    }

    /// The shortest way from its ground to that of `other`.
    fn way_to(&self, other: &Self) -> Vec2 {
        let gap = |a: &Self, b: &Self| {
            let gap = b.ground.0 - a.ground.1;
            Vec2::select(gap.cmpge(Vec2::ZERO), gap + TOUCH, Vec2::ZERO)
        };
        gap(self, other) - gap(other, self)
    }
}

/// From the one that is drawn first to the one that nothing covers. `down` is the way down the screen
/// in the world. Without blocks, they go by their depth, and equal ones stay in their order.
pub(super) fn back_to_front(pieces: &[Piece], down: Vec2) -> Vec<&Piece> {
    let mut by_depth: Vec<_> = pieces.iter().collect();
    by_depth.sort_by(|a, b| a.depth.total_cmp(&b.depth));
    let count = by_depth.len();
    let mut order = Order {
        by_depth,
        down,
        taken: vec![false; count],
        done: Vec::with_capacity(count),
    };
    for i in 0..count {
        order.add(i);
    }
    order.done
}

struct Order<'a> {
    by_depth: Vec<&'a Piece>,
    down: Vec2,
    taken: Vec<bool>,
    done: Vec<&'a Piece>,
}

impl Order<'_> {
    /// Adds the `i`-th by depth after all that it covers. Wide pictures on two sides of a small block
    /// may cover it and each other in a circle. No order is right then, and one of them comes too
    /// early.
    fn add(&mut self, i: usize) {
        if mem::replace(&mut self.taken[i], true) {
            return;
        }
        for j in 0..self.by_depth.len() {
            if !self.taken[j] && self.covers(i, j) {
                self.add(j);
            }
        }
        self.done.push(self.by_depth[i]);
    }

    fn covers(&self, i: usize, j: usize) -> bool {
        let (front, back) = (self.by_depth[i], self.by_depth[j]);
        let is_before = match front.is_block || back.is_block {
            true => back.way_to(front).dot(self.down) > 0.0,
            false => i > j,
        };
        is_before && back.meets(front)
    }
}
