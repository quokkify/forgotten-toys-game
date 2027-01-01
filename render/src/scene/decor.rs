//! What a map shows besides its tiles: the backdrop that they lie on, and the things that stand
//! around.

use client::{MeView, TILE};
use glam::{IVec2, Vec2, ivec2, vec2};
use sim::defs::{ItemKind, OwnSprite, Tier};
use sim::loot::LootBag;
use sim::map::Map;

use super::{Layer, Name, PLAIN, PLAYER_FOOT, Scene, Shape, bounds};

/// How far below its point in the world a thing ends.
const FOOT: f32 = 6.0;
/// The shadow lies around the foot. It is so much wider than the thing, and so high for its width.
const SHADOW_WIDTH: f32 = 1.2;
const SHADOW_HEIGHT: f32 = 0.375;
/// How much of a thing is left when all of the player is behind it.
const SEEN_THROUGH: f32 = 0.55;
/// In tiles. So much of the backdrop goes under the edge of a floor, or the void would shine through
/// where the two meet.
const OVERLAP: f32 = 0.1;
/// In points. So much of a piece of the backdrop lies over what is beside it. Its corners are not
/// those of its neighbours, and a browser may place each up to 1/16 of a pixel off, so there could
/// be a gap between them otherwise.
const SEAM: f32 = 1.0 / 16.0;

/// An upright picture on the screen.
#[derive(Clone, Copy)]
struct Rect {
    low: Vec2,
    high: Vec2,
}

impl Rect {
    fn standing(foot: Vec2, size: Vec2) -> Self {
        Self {
            low: foot - vec2(size.x / 2.0, size.y),
            high: foot + vec2(size.x / 2.0, 0.0),
        }
    }

    fn corners(self) -> [Vec2; 4] {
        let Self { low, high } = self;
        [low, vec2(high.x, low.y), high, vec2(low.x, high.y)]
    }

    /// How much of it is behind `other`, from 0 to 1.
    fn share_behind(self, other: Self) -> f32 {
        let area = (self.high - self.low).element_product();
        let both = self.high.min(other.high) - self.low.max(other.low);
        if area > 0.0 {
            both.max(Vec2::ZERO).element_product() / area
        } else {
            0.0
        }
    }
}

impl<'a> Scene<'a> {
    /// The picture under everything, laid side by side over the whole world. What the floor hides is
    /// cut out along the tiles: without a graphics card, every pixel that is painted twice counts.
    pub(super) fn backdrop(&mut self, map: &Map, sprite: Name<'a>) {
        let size = self.size(sprite);
        if size.min_element() <= 0.0 {
            return;
        }
        // The last tile takes what is left of the picture.
        let tiles = (size / TILE).as_ivec2().max(IVec2::ONE);
        let cut = |i: IVec2| Vec2::select(i.cmpeq(tiles), size, i.as_vec2() * TILE);
        let field = Rect {
            low: -self.half,
            high: self.half,
        };
        let (low, high) = bounds(&field.corners().map(|corner| self.cam.to_world(corner)));
        let (low, high) = (low * TILE, high * TILE);
        for picture in grid(
            (low / size).floor().as_ivec2(),
            (high / size).ceil().as_ivec2(),
        ) {
            let start = picture.as_vec2() * size;
            let place = |from, to| Rect {
                low: (start + from) / TILE,
                high: (start + to) / TILE,
            };
            // What is out of view may stay, if that makes a larger piece.
            let is_near =
                |part: Rect| part.low.cmplt(high / TILE).all() && part.high.cmpgt(low / TILE).all();
            let is_wanted = |tile: IVec2| {
                let part = place(cut(tile), cut(tile + 1));
                !is_near(part) || !is_under_floor(map, part)
            };
            for (first, last) in cover(tiles, is_wanted) {
                let (mut from, mut to) = (cut(first), cut(last));
                // Whole pictures have their corners in common.
                if to - from != size {
                    from -= SEAM;
                    to += SEAM;
                }
                let corners = place(from, to).corners();
                let corners = corners.map(|corner| self.cam.to_view(corner));
                if self.in_view(&corners, 0.0) {
                    let shape = Shape::Part { corners, from, to };
                    self.push(Layer::Floor, -1.0, sprite, shape, PLAIN);
                }
            }
        }
    }

    /// The props of the map, its portal, and the bag that waits for the player.
    pub(super) fn things(&mut self, map: &'a Map, me: &MeView, loot: Option<&LootBag>) {
        let class = self.bundle.content.classes.get(&me.class);
        let size = class.map_or(Vec2::ZERO, |class| self.size(&class.sprite));
        let foot = self.cam.to_view(me.pos) + vec2(0.0, PLAYER_FOOT);
        let player = (Rect::standing(foot, size), self.depth(me.pos));
        for (pos, sprite) in &map.props {
            self.thing(sprite, *pos, player);
        }
        if let Some((pos, _)) = map.portal {
            self.thing(OwnSprite::PORTAL, pos, player);
        }
        if let Some(bag) = loot {
            self.thing(self.bag(bag), bag.pos, player);
        }
    }

    /// Which picture a bag has, by the best of what is still in it: the white one for a unique thing,
    /// the blue one for a potion that makes its drinker stronger, the plain one for all the rest.
    fn bag(&self, bag: &LootBag) -> OwnSprite {
        let items = &self.bundle.content.items;
        let mut sprite = OwnSprite::LOOT_BAG;
        for item in bag.items.iter().flatten() {
            match items.get(&item.def).map(|def| &def.kind) {
                Some(ItemKind::Gear {
                    tier: Tier::Unique, ..
                }) => return OwnSprite::LOOT_BAG_KEEPSAKE,
                Some(ItemKind::StatPotion(_)) => sprite = OwnSprite::LOOT_BAG_POTION,
                _ => {}
            }
        }
        sprite
    }

    fn thing(&mut self, sprite: impl Into<Name<'a>>, pos: Vec2, (player, depth): (Rect, f32)) {
        let sprite = sprite.into();
        let size = self.size(sprite);
        let foot = self.cam.to_view(pos) + vec2(0.0, FOOT);
        let shadow = vec2(1.0, SHADOW_HEIGHT) * SHADOW_WIDTH * size.x;
        // Most of it is behind the foot, where the thing covers it.
        let under = Rect::standing(foot + vec2(0.0, shadow.y / 3.0), shadow).corners();
        let there = Rect::standing(foot, size);
        if !self.in_view(&there.corners(), 0.0) && !self.in_view(&under, 0.0) {
            return;
        }
        let sort = self.depth(pos);
        self.push(
            Layer::Shadow,
            sort,
            OwnSprite::SHADOW,
            Shape::Quad(under),
            PLAIN,
        );

        // The player shows through what stands before him, all the more the less is seen of him.
        let hidden = if sort > depth {
            player.share_behind(there)
        } else {
            0.0
        };
        let left = 1.0 - (1.0 - SEEN_THROUGH) * hidden;
        let tint = [255, 255, 255, (left * 255.0) as u8];
        self.push(Layer::Standing, sort, sprite, Shape::Upright(foot), tint);
    }
}

/// Row by row, without `last`.
fn grid(first: IVec2, last: IVec2) -> impl Iterator<Item = IVec2> {
    (first.y..last.y).flat_map(move |y| (first.x..last.x).map(move |x| ivec2(x, y)))
}

/// Rectangles of the `wanted` tiles of a picture that has `size` of them, as large as they come row
/// by row: the first tile of each and the one after its last.
fn cover(size: IVec2, wanted: impl Fn(IVec2) -> bool) -> Vec<(IVec2, IVec2)> {
    let mut found: Vec<(IVec2, IVec2)> = Vec::new();
    for y in 0..size.y {
        let mut x = 0;
        while x < size.x {
            let start = x;
            while x < size.x && wanted(ivec2(x, y)) {
                x += 1;
            }
            if x == start {
                x += 1;
                continue;
            }
            // Just as wide as the one above, it only makes that one higher.
            let above = found
                .iter_mut()
                .find(|(low, high)| (low.x, high.x, high.y) == (start, x, y));
            match above {
                Some((_, high)) => high.y += 1,
                None => found.push((ivec2(start, y), ivec2(x, y + 1))),
            }
        }
    }
    found
}

/// Whether there is a floor or a wall on every tile that `part` of the world touches. Neither is
/// see-through, and a wall hides the ground it stands on.
fn is_under_floor(map: &Map, part: Rect) -> bool {
    let first = (part.low - OVERLAP).floor().as_ivec2();
    let last = (part.high + OVERLAP).ceil().as_ivec2();
    let size = map.size.as_ivec2();
    let inside = first.cmpge(IVec2::ZERO).all() && last.cmple(size).all();
    inside
        && grid(first, last).all(|tile| !map.floor[(tile.y * size.x + tile.x) as usize].is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangles_cover_what_is_wanted_and_nothing_else() {
        let drawing = [
            "####..", //
            "####.#", //
            "##...#", //
            "######", //
            "######", //
        ];
        let wanted = |tile: IVec2| drawing[tile.y as usize].as_bytes()[tile.x as usize] == b'#';
        let found = cover(ivec2(6, 5), wanted);
        let found: Vec<_> = found
            .iter()
            .map(|(low, high)| (low.to_array(), high.to_array()))
            .collect();
        assert_eq!(
            found,
            [
                ([0, 0], [4, 2]),
                ([5, 1], [6, 3]),
                ([0, 2], [2, 3]),
                ([0, 3], [6, 5]),
            ]
        );
        assert_eq!(cover(ivec2(4, 4), |_| false), []);
        // As wide as the first one, but not just below it.
        let apart = cover(ivec2(2, 3), |tile| tile.y != 1);
        let [top, bottom] = [0, 2].map(|y| (ivec2(0, y), ivec2(2, y + 1)));
        assert_eq!(apart, [top, bottom]);
    }
}
