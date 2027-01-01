//! What is drawn, where and in which order. No graphics here: the same view always makes the same
//! list.

mod decor;
mod name;
mod order;
mod signs;

use client::{BulletView, Camera, EnemyView, TILE, ViewState};
use glam::{UVec2, Vec2, uvec2, vec2};
use sim::defs::{Bundle, ClassId, OwnSprite, Sprite};
use sim::map::{Map, Picture};
use sim::math::Angle;

use crate::viewport::{Bars, Field};
use crate::walls;
use name::Name;
use order::Piece;
use signs::{HEALTH, MANA};

/// How far below its point in the world a sprite ends.
const PLAYER_FOOT: f32 = 8.0;
const ENEMY_FOOT: f32 = 10.0;
/// The shadow is 12 points high and lies around the feet.
const SHADOW_FOOT: f32 = 4.0;
/// What the picture of a hero that shoots is called after the dot. It is drawn with the weapon to
/// the right.
pub const SHOOT_POSE: &str = "shoot";
const PLAIN: [u8; 4] = [255; 4];
const DIMMED: [u8; 4] = [255, 255, 255, 110];

/// In points from the middle of the screen, Y down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    /// The middle of the lower edge of a sprite that is never turned and begins at a whole pixel.
    Upright(Vec2),
    /// The same, seen in a mirror: what is on the left of the sprite is on the right.
    Mirrored(Vec2),
    /// A rectangle that is never turned and covers whole pixels: two opposite corners, counted from
    /// the first point.
    Level { at: Vec2, from: Vec2, to: Vec2 },
    /// The corners of a parallelogram that a sprite is stretched over, clockwise from where its
    /// top left one goes.
    Quad([Vec2; 4]),
    /// The same with only a part of the sprite: two opposite corners, in points from its top left
    /// one. Beyond its edges, the sprite goes on with the colour that it has there.
    Part {
        corners: [Vec2; 4],
        from: Vec2,
        to: Vec2,
    },
}

/// From the lowest one to the one that nothing covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layer {
    Floor,
    Shadow,
    Standing,
    /// Bars, numbers and signs.
    Overlay,
    /// The shots of all players.
    OwnShots,
    EnemyBullets,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawItem<'a> {
    pub sprite: &'a str,
    pub shape: Shape,
    pub layer: Layer,
    /// Within its layer, an item covers those with less. Equal ones stay in their order.
    pub sort: f32,
    /// What the colour is multiplied by. The last one is how much covers what is behind.
    pub tint: [u8; 4],
}

/// Everything there is to draw, in the order of drawing.
pub fn build_scene<'a>(
    v: &'a ViewState,
    map: &'a Map,
    b: &'a Bundle,
    cam: &Camera,
    field: impl Into<Field>,
) -> Vec<DrawItem<'a>> {
    let Field {
        half,
        columns,
        bars,
    } = field.into();
    let mut scene = Scene {
        items: Vec::new(),
        bundle: b,
        cam: *cam,
        half,
        columns,
        down: Vec2::from_angle(cam.angle).perp(),
        arrow: None,
        warnings: Vec::new(),
        unseen: Vec::new(),
        bullet: ("", Vec2::ZERO),
        pieces: Vec::new(),
    };
    let me = &v.me;
    scene.map(map);
    scene.things(map, me, &v.loot);
    scene.mark(v);
    for enemy in &v.enemies {
        scene.enemy(enemy);
    }
    scene.edge_signs();
    for other in &v.others {
        scene.player(&other.class, other.pos, other.shooting);
        let sort = scene.depth(other.pos);
        scene.player_bars(other.pos, sort, &[(other.hp, HEALTH)]);
    }
    // After the others, to be in front of whoever is in the same place.
    scene.player(&me.class, me.pos, me.shooting);
    let health = (share(me.hp, me.max_hp), HEALTH);
    let own: &[_] = match bars {
        Bars::HealthAndMana => &[health, (share(me.mp, me.max_mp), MANA)],
        Bars::Health => &[health],
        Bars::Hidden => &[],
    };
    scene.player_bars(me.pos, f32::MAX, own);
    for number in &v.numbers {
        scene.number(number, &me.class);
    }
    for bullet in &v.bullets {
        scene.bullet(bullet);
    }
    scene.cover();
    let mut items = scene.items;
    items.sort_by(|a, b| a.layer.cmp(&b.layer).then(a.sort.total_cmp(&b.sort)));
    items
}

fn share(value: f32, max: f32) -> f32 {
    if max > 0.0 { value / max } else { 0.0 }
}

struct Scene<'a> {
    items: Vec<DrawItem<'a>>,
    bundle: &'a Bundle,
    cam: Camera,
    /// The way from the middle of the field to its bottom right corner.
    half: Vec2,
    /// As in `Field`.
    columns: [f32; 2],
    /// The way down the screen in the world.
    down: Vec2,
    /// The middle and the size of the arrow, if there is one.
    arrow: Option<(Vec2, Vec2)>,
    /// Where the signs of all warnings so far stand.
    warnings: Vec<Vec2>,
    /// Who warns from out of sight without an arrow: how near the attack is, and where in the world.
    unseen: Vec<(f32, Vec2)>,
    /// The sprite of the last bullet and its size. Most others have the same.
    bullet: (&'a str, Vec2),
    /// What the items on `Layer::Standing` are parts of.
    pieces: Vec<Piece>,
}

impl<'a> Scene<'a> {
    fn push(
        &mut self,
        layer: Layer,
        sort: f32,
        sprite: impl Into<Name<'a>>,
        shape: Shape,
        tint: [u8; 4],
    ) {
        self.items.push(DrawItem {
            sprite: sprite.into().get(),
            shape,
            layer,
            sort,
            tint,
        });
    }

    /// Puts the blocks before what is behind them and after what is before them. Without any, all that
    /// stands is in its order already.
    fn cover(&mut self) {
        if !self.pieces.iter().any(|piece| piece.is_block) {
            return;
        }
        for (i, piece) in (0..).zip(order::back_to_front(&self.pieces, self.down)) {
            for item in &mut self.items[piece.items.clone()] {
                item.sort = i as f32;
            }
        }
    }

    /// How far down the screen `world` is, counted from a fixed point of the world. Counted from
    /// the camera, the last digits would change with every step, and with them the order of
    /// things at the same height.
    fn depth(&self, world: Vec2) -> f32 {
        world.dot(self.down)
    }

    /// In points. Zero for an unknown sprite: the renderer is the one to report it.
    fn size<'b>(&self, sprite: impl Into<Name<'b>>) -> Vec2 {
        let sprite = self.bundle.sprites.get(sprite.into().get());
        sprite.map_or(Vec2::ZERO, Sprite::size)
    }

    // --- The map ---

    fn map(&mut self, map: &'a Map) {
        if let Some(sprite) = &map.backdrop {
            self.backdrop(map, sprite.into());
        }
        let (first, last) = self.tiles_around(map);
        for block in map.blocks_in(first, last) {
            self.obstacle(map, block.corner, block.size, Name::of_block(map, block));
        }
        // Looked up once for each picture, and not again on every tile.
        let sizes: Vec<_> = map.names.iter().map(|name| self.size(name)).collect();
        for y in first.y..last.y {
            for x in first.x..last.x {
                let tile = uvec2(x, y);
                if map.is_block(tile) {
                    continue;
                }
                let sprite = Name::of_tile(map, tile);
                if map.is_solid(tile.as_ivec2()) {
                    self.obstacle(map, tile, UVec2::ONE, sprite);
                } else if !sprite.get().is_empty() {
                    let corners = self.corners(tile, UVec2::ONE);
                    if self.in_view(&corners, 0.0) {
                        let number = map.tiles[(y * map.size.x + x) as usize];
                        let shape = part_on(tile, sizes[usize::from(number)], corners);
                        self.push(Layer::Floor, 0.0, sprite, shape, PLAIN);
                    }
                }
            }
        }
        for Picture { pos, sprite, .. } in self.pictures_around(map, &map.decals) {
            let corners = self.lying(*pos, self.size(sprite) / TILE);
            if self.in_view(&corners, 0.0) {
                self.push(Layer::Floor, 1.0, sprite, Shape::Quad(corners), PLAIN);
            }
        }
    }

    /// The corners of something on the floor that turns with it. `size` is in tiles.
    fn lying(&self, pos: Vec2, size: Vec2) -> [Vec2; 4] {
        let half = size / 2.0;
        let corner = |x, y| self.cam.to_view(pos + vec2(x, y) * half);
        [
            corner(-1.0, -1.0),
            corner(1.0, -1.0),
            corner(1.0, 1.0),
            corner(-1.0, 1.0),
        ]
    }

    /// The rectangle of the world that has all of the one on the screen in it.
    fn world_around(&self, low: Vec2, high: Vec2) -> (Vec2, Vec2) {
        let corners = [low, vec2(high.x, low.y), high, vec2(low.x, high.y)];
        bounds(&corners.map(|corner| self.cam.to_world(corner)))
    }

    /// Those of `pictures`, which are decals or props of the map, that can be in view. Each comes
    /// after all that it covers.
    fn pictures_around(&self, map: &Map, pictures: &'a [Picture]) -> Vec<&'a Picture> {
        let reach = self.half + map.max_lying() * TILE;
        let (low, high) = self.world_around(-reach, reach);
        let mut near: Vec<_> = Picture::within(pictures, low, high).collect();
        near.sort_unstable_by_key(|picture| picture.order);
        near
    }

    /// The first tile and the one after the last of those that can be in view.
    fn tiles_around(&self, map: &Map) -> (UVec2, UVec2) {
        let below = vec2(0.0, walls::HEIGHT);
        let (low, high) = self.world_around(-self.half, self.half + below);
        let clamp = |tile: Vec2| tile.max(Vec2::ZERO).as_uvec2().min(map.size);
        (clamp(low.floor()), clamp(high.ceil()))
    }

    /// Those of `size` tiles on the floor, clockwise from the north-western one of `tile`.
    fn corners(&self, tile: UVec2, size: UVec2) -> [Vec2; 4] {
        let corner = |x, y| self.cam.to_view((tile + uvec2(x, y)).as_vec2());
        [
            corner(0, 0),
            corner(size.x, 0),
            corner(size.x, size.y),
            corner(0, size.y),
        ]
    }

    /// Whether anything of a tile can be on the field, if it is `raised` points above the floor.
    fn in_view(&self, corners: &[Vec2; 4], raised: f32) -> bool {
        let (low, high) = bounds(corners);
        let low = low - vec2(0.0, raised);
        low.cmplt(self.half).all() && high.cmpgt(-self.half).all()
    }

    /// A block, or a wall, which is one of a single tile.
    fn obstacle(&mut self, map: &Map, tile: UVec2, size: UVec2, sprite: Name<'a>) {
        let corners = self.corners(tile, size);
        if !self.in_view(&corners, walls::HEIGHT) {
            return;
        }
        let start = self.items.len();
        let ground = (tile.as_vec2(), (tile + size).as_vec2());
        let sort = self.depth((ground.0 + ground.1) / 2.0);
        for (x, y) in (0..size.y).flat_map(|y| (0..size.x).map(move |x| (x, y))) {
            let tile = tile + uvec2(x, y);
            let corners = self.corners(tile, UVec2::ONE);
            for (side, light) in walls::sides(map, tile, corners, self.down) {
                let light = (light * 255.0) as u8;
                let tint = [light, light, light, 255];
                self.push(Layer::Standing, sort, sprite, Shape::Quad(side), tint);
            }
        }
        let top = Shape::Quad(walls::top(corners));
        self.push(
            Layer::Standing,
            sort,
            self.variant(sprite, "top"),
            top,
            PLAIN,
        );
        let (low, high) = bounds(&corners);
        self.pieces.push(Piece {
            ground,
            view: (low - vec2(0.0, walls::HEIGHT), high),
            depth: sort,
            is_block: size != UVec2::ONE,
            items: start..self.items.len(),
        });
    }

    /// The sprite `<sprite>.<what>`, or `sprite` itself if there is none.
    fn variant(&self, sprite: Name<'a>, what: &str) -> Name<'a> {
        let name = format!("{}.{what}", sprite.get());
        let variant = self.bundle.sprites.get_key_value(&name);
        variant.map_or(sprite, |(name, _)| name.into())
    }

    // --- Figures ---

    /// Something that stands at `pos` and ends at `foot` on the screen.
    fn standing(&mut self, sprite: Name<'a>, pos: Vec2, foot: Vec2, mirrored: bool, tint: [u8; 4]) {
        let shape = match mirrored {
            true => Shape::Mirrored(foot),
            false => Shape::Upright(foot),
        };
        let (sort, size) = (self.depth(pos), self.size(sprite));
        let start = self.items.len();
        self.push(Layer::Standing, sort, sprite, shape, tint);
        self.pieces.push(Piece {
            ground: (pos, pos),
            view: (
                foot - vec2(size.x / 2.0, size.y),
                foot + vec2(size.x / 2.0, 0.0),
            ),
            depth: sort,
            is_block: false,
            items: start..self.items.len(),
        });
    }

    fn figure(&mut self, sprite: Name<'a>, pos: Vec2, foot: f32, mirrored: bool) {
        let foot = self.cam.to_view(pos) + vec2(0.0, foot);
        let shadow = Shape::Upright(foot + vec2(0.0, SHADOW_FOOT));
        self.push(
            Layer::Shadow,
            self.depth(pos),
            OwnSprite::SHADOW,
            shadow,
            PLAIN,
        );
        self.standing(sprite, pos, foot, mirrored, PLAIN);
    }

    /// A hero that shoots wears its pose if it has one, and only the pose is ever mirrored.
    /// `shooting` is where its shot went in the world.
    fn player(&mut self, class: &'a ClassId, pos: Vec2, shooting: Option<Angle>) {
        let def = self.bundle.content.classes.get(class);
        let usual: Name = def.map_or(&class.0, |def| &def.sprite).into();
        let sprite = match shooting {
            Some(_) => self.variant(usual, SHOOT_POSE),
            None => usual,
        };
        let left = shooting.is_some_and(|aim| self.points_left(aim));
        self.figure(
            sprite,
            pos,
            PLAYER_FOOT,
            left && sprite.get() != usual.get(),
        );
    }

    /// Whether a direction of the world points into the left half of the screen, however the view
    /// is turned. Straight up and straight down do not.
    fn points_left(&self, aim: Angle) -> bool {
        /// Less is straight up or down, but for the rounding of an angle.
        const LEAN: f32 = 1e-3;
        Vec2::from_angle(aim.radians() - self.cam.angle).x < -LEAN
    }

    fn enemy(&mut self, enemy: &'a EnemyView) {
        let def = self.bundle.content.enemies.get(&enemy.kind);
        let sprite = def.map_or(&enemy.kind.0, |def| &def.sprite);
        let sprite = self.variant(sprite.into(), &enemy.pose);
        self.figure(sprite, enemy.pos, ENEMY_FOOT, false);
        self.enemy_signs(enemy, self.size(sprite));
    }

    fn bullet(&mut self, bullet: &'a BulletView) {
        let (layer, tint) = match (bullet.hostile, bullet.mine) {
            (true, _) => (Layer::EnemyBullets, PLAIN),
            (false, true) => (Layer::OwnShots, PLAIN),
            (false, false) => (Layer::OwnShots, DIMMED),
        };
        if self.bullet.0 != bullet.sprite {
            self.bullet = (&bullet.sprite, self.size(&bullet.sprite));
        }
        let half = vec2(0.0, self.bullet.1.y / 2.0);
        let foot = self.cam.to_view(bullet.pos) + half;
        self.push(layer, 0.0, &bullet.sprite, Shape::Upright(foot), tint);
    }
}

/// What is seen on `tile`, which has these `corners`, of a floor whose picture has `size` points. The
/// picture lies over the world as a grid, and may be several tiles wide and high.
fn part_on(tile: UVec2, size: Vec2, corners: [Vec2; 4]) -> Shape {
    let tiles = (size / TILE).as_uvec2().max(UVec2::ONE);
    if tiles == UVec2::ONE {
        return Shape::Quad(corners);
    }
    let part = size / tiles.as_vec2();
    let from = (tile % tiles).as_vec2() * part;
    Shape::Part {
        corners,
        from,
        to: from + part,
    }
}

/// A sprite around `middle`, from its left to its right edge and from its top to its bottom.
fn square(middle: Vec2, right: Vec2, down: Vec2) -> Shape {
    let corner = |x: f32, y: f32| middle + right * x + down * y;
    Shape::Quad([
        corner(-0.5, -0.5),
        corner(0.5, -0.5),
        corner(0.5, 0.5),
        corner(-0.5, 0.5),
    ])
}

fn bounds(points: &[Vec2; 4]) -> (Vec2, Vec2) {
    let [first, rest @ ..] = points;
    rest.iter().fold((*first, *first), |(low, high), point| {
        (low.min(*point), high.max(*point))
    })
}
