//! What tells the player how the fight stands: bars, numbers, the mark and the portrait of the boss.

use std::f64::consts::TAU;
use std::iter;

use client::{EnemyView, NumberView, TILE, ViewState};
use glam::{Vec2, vec2};
use sim::TICK_RATE;
use sim::arena::ArenaPhase;
use sim::defs::{Action, ClassId, OwnSprite};

use super::name::Name;
use super::{ENEMY_FOOT, Layer, PLAIN, PLAYER_FOOT, Scene, Shape, square};
use crate::viewport::Viewport;

/// How far below its point the bars of a player and of an enemy begin.
const PLAYER_BARS: f32 = 11.0;
const ENEMY_BARS: f32 = 13.0;
const PLAYER_BAR_WIDTH: f32 = 26.0;
const ENEMY_BAR_WIDTH: f32 = 46.0;
const BAR_HEIGHT: f32 = 3.0;
const BAR_BACK: [u8; 4] = [0x0d, 0x0b, 0x14, 255];
pub(super) const HEALTH: [u8; 4] = [0x5f, 0xd0, 0x68, 255];
pub(super) const MANA: [u8; 4] = [0x58, 0xa8, 0xff, 255];
const ENEMY_HEALTH: [u8; 4] = [0xe0, 0x5a, 0x4a, 255];

/// Between what is written or a portrait and the edge of the field, and between the two of them.
const GAP: f32 = 3.0;

/// The square with the figure of a boss that is off the screen.
struct Look {
    side: f32,
    frame: [u8; 3],
}

const CALM: Look = Look {
    side: 40.0,
    frame: [0x8a, 0x5a, 0x34],
};
/// While it prepares an attack.
const WARNING: Look = Look {
    side: 46.0,
    frame: [0xe2, 0x3a, 0x30],
};
const GROUND: [u8; 3] = [0x1b, 0x0f, 0x11];
const FRAME: f32 = 2.0;
/// Between the frame and the figure.
const MARGIN: f32 = 4.0;
/// Seconds from one moment of full strength to the next, whatever the boss does: with a second rhythm, the
/// jumps between the two would add up to more than three flashes a second, which is dangerous with
/// photosensitive epilepsy.
const BLINK: f64 = 0.8;
/// How much covers what is behind at the faintest moment.
const FAINTEST: f64 = 0.35;

const DIGITS: [OwnSprite; 10] = [
    OwnSprite::DIGIT_0,
    OwnSprite::DIGIT_1,
    OwnSprite::DIGIT_2,
    OwnSprite::DIGIT_3,
    OwnSprite::DIGIT_4,
    OwnSprite::DIGIT_5,
    OwnSprite::DIGIT_6,
    OwnSprite::DIGIT_7,
    OwnSprite::DIGIT_8,
    OwnSprite::DIGIT_9,
];
const DIGIT: Vec2 = vec2(7.0, 9.0);
/// How many points a number rises in a second, and how many in all.
const NUMBER_SPEED: f32 = 30.0;
const NUMBER_RISE: f32 = 24.0;
/// Of the damage to the player.
const HURT: [u8; 4] = [0xff, 0x8a, 0x7a, 255];
/// How many times their size the digits of the countdown are.
const COUNTDOWN: f32 = 2.0;

impl<'a> Scene<'a> {
    pub(super) fn player_bars(&mut self, pos: Vec2, sort: f32, bars: &[(f32, [u8; 4])]) {
        for (i, &(share, colour)) in bars.iter().enumerate() {
            let top = PLAYER_BARS + i as f32 * (BAR_HEIGHT + 2.0);
            self.bar(pos, top, PLAYER_BAR_WIDTH, sort, share, colour);
        }
    }

    pub(super) fn enemy_bar(&mut self, enemy: &EnemyView) {
        let (pos, colour) = (enemy.pos, ENEMY_HEALTH);
        let sort = self.depth(pos);
        self.bar(pos, ENEMY_BARS, ENEMY_BAR_WIDTH, sort, enemy.hp, colour);
    }

    /// The portrait of the nearest boss, if that one is off the screen. There is never more than one,
    /// and of two that are equally near it is always the same, or it would flicker.
    pub(super) fn lead(&mut self, v: &'a ViewState) {
        let way = |boss: &EnemyView| boss.pos.distance_squared(v.me.pos);
        let bosses = v.enemies.iter().filter(|enemy| enemy.boss);
        let nearest = bosses.min_by(|a, b| way(a).total_cmp(&way(b)).then(a.id.cmp(&b.id)));
        let Some(boss) = nearest else {
            return;
        };
        let figure = self.picture(boss);
        let at = self.cam.to_view(boss.pos);
        if !self.in_sight(at + vec2(0.0, ENEMY_FOOT), self.size(figure)) {
            self.portrait(at, figure, if boss.warning { &WARNING } else { &CALM });
        }
    }

    /// `top` is how far below `pos` it begins.
    fn bar(&mut self, pos: Vec2, top: f32, width: f32, sort: f32, share: f32, colour: [u8; 4]) {
        let at = self.cam.to_view(pos);
        let mut rect = |from: Vec2, size: Vec2, tint| {
            let to = from + size;
            let level = Shape::Level { at, from, to };
            self.push(Layer::Overlay, sort, OwnSprite::WHITE, level, tint);
        };
        let back = vec2(-width / 2.0 - 1.0, top);
        rect(back, vec2(width, BAR_HEIGHT) + 2.0, BAR_BACK);
        let filled = vec2(width * share.clamp(0.0, 1.0), BAR_HEIGHT);
        rect(back + 1.0, filled, colour);
    }

    /// A square with `figure` at the edge of the field on the way to `to`. Returns its middle.
    fn portrait(&mut self, to: Vec2, figure: Name<'a>, look: &Look) -> Vec2 {
        let way = (to - self.cam.player).normalize();
        let at = self.edge(way, look.side / 2.0 + GAP);
        let phase = self.tick / f64::from(TICK_RATE) / BLINK;
        let bright = 0.5 + 0.5 * (phase * TAU).cos();
        let alpha = (255.0 * (FAINTEST + (1.0 - FAINTEST) * bright)).round() as u8;
        let (outer, inner) = (look.side / 2.0, look.side / 2.0 - FRAME);
        let size = self.size(figure);
        let size = size * (2.0 * (inner - MARGIN) / size).min_element();
        let mut rect = |sprite: Name<'a>, from: Vec2, to: Vec2, [r, g, b]: [u8; 3]| {
            let level = Shape::Level { at, from, to };
            let tint = [r, g, b, alpha];
            self.push(Layer::Overlay, f32::MAX, sprite, level, tint);
        };
        let white = Name::from(OwnSprite::WHITE);
        // Only around the ground: whatever is below it would shine through.
        for (from, to) in [
            (vec2(-outer, -outer), vec2(outer, -inner)),
            (vec2(-outer, inner), vec2(outer, outer)),
            (vec2(-outer, -inner), vec2(-inner, inner)),
            (vec2(inner, -inner), vec2(outer, inner)),
        ] {
            rect(white, from, to, look.frame);
        }
        rect(white, Vec2::splat(-inner), Vec2::splat(inner), GROUND);
        rect(figure, -size / 2.0, size / 2.0, [255; 3]);
        at
    }

    /// The middle of the place for a text of `size` points on this side of a calm portrait at `at`.
    fn beside(&self, at: Vec2, size: Vec2) -> Vec2 {
        let way = (at - self.cam.player).normalize();
        let apart = (size + CALM.side) / 2.0 + GAP;
        let beside = at - way * (apart / way.abs()).min_element();
        if beside.x.abs() + size.x / 2.0 <= self.half.x - Viewport::PANEL_WIDTH {
            return beside;
        }
        // Below a column, it may be higher than the portrait.
        if beside.y < self.below_column(beside) + GAP + size.y / 2.0 {
            return at - Vec2::X * apart.x.copysign(at.x);
        }
        beside
    }

    /// The figure of the boss of `round`, who has not appeared yet: in the first look that is painted
    /// and not only a stub.
    fn coming(&self, round: u8) -> Name<'a> {
        let content = &self.bundle.content;
        let index = usize::from(round).checked_sub(1);
        let kind = index.and_then(|index| content.rules.arena.rounds.get(index));
        let Some(def) = kind.and_then(|kind| content.enemies.get(kind)) else {
            return OwnSprite::BOSS_MARK.into();
        };
        let usual = Name::from(&def.sprite);
        let actions = def.phases.iter().flat_map(|phase| &phase.actions);
        let poses = actions.filter_map(|action| match action {
            Action::Pose(pose) => Some(self.variant(usual, pose)),
            _ => None,
        });
        // Only the stubs have one pixel for a point. Whatever is painted has more.
        let painted = |look: &Name| {
            let sprite = self.bundle.sprites.get(look.get());
            sprite.is_some_and(|sprite| sprite.density > 1)
        };
        iter::once(usual)
            .chain(poses)
            .find(painted)
            .unwrap_or(usual)
    }

    /// Where the boss will appear, and in how many seconds.
    pub(super) fn mark(&mut self, v: &ViewState) {
        let (Some(pos), Some(seconds), ArenaPhase::Countdown { round, .. }) =
            (v.mark(), v.countdown(), v.phase)
        else {
            return;
        };
        let text = seconds.to_string();
        let size = self.size(OwnSprite::BOSS_MARK);
        // Chalk on the rug, so it turns with it.
        let mark = self.lying(pos, size / TILE);
        self.push(Layer::Floor, 2.0, OwnSprite::BOSS_MARK, mark, PLAIN);
        let at = self.cam.to_view(pos);
        let written = vec2(DIGIT.x * text.len() as f32, DIGIT.y) * COUNTDOWN;
        let middle = if self.in_sight(at + vec2(0.0, size.y / 2.0), size) {
            let top = GAP + written.y / 2.0 - self.half.y;
            let above = at.y - (size.y + written.y) / 2.0 - GAP;
            let middle = at.with_y(above.max(top));
            // Out from under a column, the shorter way.
            let down = self.below_column(at) + GAP + written.y / 2.0 - middle.y;
            let free = self.half.x - Viewport::PANEL_WIDTH;
            let aside = at.x.abs() + written.x / 2.0 + GAP - free;
            if down <= 0.0 || aside <= 0.0 {
                middle
            } else if down < aside {
                middle + vec2(0.0, down)
            } else {
                middle - vec2(aside.copysign(at.x), 0.0)
            }
        } else if v.enemies.iter().any(|enemy| enemy.boss) {
            // There is one already, and it has the portrait if that is needed.
            return;
        } else {
            let square = self.portrait(at, self.coming(round), &CALM);
            self.beside(square, written)
        };
        let foot = middle + vec2(0.0, written.y / 2.0);
        self.digits(&text, foot, COUNTDOWN, PLAIN);
    }

    /// `me` is the class of the player.
    pub(super) fn number(&mut self, number: &NumberView, me: &ClassId) {
        let content = &self.bundle.content;
        let (sprite, foot) = match &number.enemy {
            Some(kind) => (content.enemies.get(kind).map(|def| &def.sprite), ENEMY_FOOT),
            None => (content.classes.get(me).map(|def| &def.sprite), PLAYER_FOOT),
        };
        let height = sprite.map_or(0.0, |sprite| self.size(sprite).y);
        let at = self.cam.to_view(number.pos) + vec2(0.0, foot - height);
        // Up to the edge, so that none is cut off.
        let top = NUMBER_RISE + DIGIT.y - self.half.y;
        let at = at.with_y(at.y.max(top) - NUMBER_SPEED * number.age);
        let tint = if number.enemy.is_some() { PLAIN } else { HURT };
        self.digits(&number.text, at, 1.0, tint);
    }

    /// `foot` is the middle of the lower edge, but nothing is cut off at the sides of the field. Above
    /// the bars of everyone.
    fn digits(&mut self, text: &str, foot: Vec2, scale: f32, tint: [u8; 4]) {
        let count = text.chars().count() as f32;
        let most = self.half.x - GAP - count * DIGIT.x * scale / 2.0;
        let foot = foot.with_x(foot.x.clamp(-most, most));
        let last = count - 1.0;
        for (i, digit) in text.chars().enumerate() {
            let Some(digit) = digit.to_digit(10) else {
                continue;
            };
            let foot = foot + vec2((i as f32 - last / 2.0) * DIGIT.x * scale, 0.0);
            let shape = if scale == 1.0 {
                Shape::Upright(foot)
            } else {
                let size = DIGIT * scale;
                let middle = foot - vec2(0.0, size.y / 2.0);
                square(middle, vec2(size.x, 0.0), vec2(0.0, size.y))
            };
            self.push(
                Layer::Overlay,
                f32::MAX,
                DIGITS[digit as usize],
                shape,
                tint,
            );
        }
    }

    /// Whether anything is seen of what stands on `foot`.
    fn in_sight(&self, foot: Vec2, size: Vec2) -> bool {
        client::in_sight(foot, size, self.half, self.columns)
    }

    /// Where the column on the side of `at` ends. Below that, the field is free up to its edge.
    fn below_column(&self, at: Vec2) -> f32 {
        self.columns[usize::from(at.x > 0.0)] - self.half.y
    }

    /// The last place on the way from the player that is `margin` points away from all that is out
    /// of sight.
    fn edge(&self, way: Vec2, margin: f32) -> Vec2 {
        let from = self.cam.player;
        let within = |half: Vec2| {
            let corner = (half - margin).copysign(way);
            from + way * ((corner - from) / way).min_element()
        };
        let below = self.below_column(way) + margin;
        let at = within(self.half);
        // At the upper edge, the last digit may say that it is under a column that is not there.
        if at.y >= below || self.below_column(way) <= -self.half.y {
            return at;
        }
        let beside = within(self.half - Vec2::X * Viewport::PANEL_WIDTH);
        if beside.y <= below {
            return beside;
        }
        // It comes to the panel from below.
        from + way * ((below - from.y) / way.y)
    }
}
