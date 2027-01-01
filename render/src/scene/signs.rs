//! What tells the player how the fight stands: bars, warnings, numbers, the mark and the arrow.

use std::mem;

use client::{EnemyView, NumberView, TILE, ViewState};
use glam::{Vec2, vec2};
use sim::defs::{ClassId, OwnSprite};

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

/// Between a sign or an arrow and the edge of the field, and between the two of them.
const GAP: f32 = 3.0;
/// How many times its size the arrow is, and while the boss warns of an attack.
const ARROW: f32 = 1.25;
const ARROW_WARNING: f32 = 1.75;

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

    /// `size` is that of its picture.
    pub(super) fn enemy_signs(&mut self, enemy: &EnemyView, size: Vec2) {
        let (pos, colour) = (enemy.pos, ENEMY_HEALTH);
        let sort = self.depth(pos);
        self.bar(pos, ENEMY_BARS, ENEMY_BAR_WIDTH, sort, enemy.hp, colour);
        let at = self.cam.to_view(pos);
        let head = at.y + ENEMY_FOOT - size.y;
        let sign = self.size(OwnSprite::TELEGRAPH);
        if self.in_sight(at.with_y(head + size.y / 2.0)) {
            if let Some(warning) = enemy.warning {
                let top = GAP + sign.y - self.half.y;
                self.warning(at.with_y(head.max(top)), warning, sort);
            }
        } else if enemy.boss {
            let beside = self.arrow(at, enemy.warning.is_some());
            if let Some(warning) = enemy.warning {
                self.warning(beside + vec2(0.0, sign.y / 2.0), warning, sort);
            }
        } else if let Some(warning) = enemy.warning.filter(|_| enemy.reaches) {
            self.unseen.push((warning, pos));
        }
    }

    /// The signs of `unseen`, once all others stand. One that would cover another is left out:
    /// several who are in the same direction say the same.
    pub(super) fn edge_signs(&mut self) {
        let mut unseen = mem::take(&mut self.unseen);
        // The attack that is furthest into its wind-up, even if the shot of another one comes sooner.
        // Of two alike, always the same one, or they would flicker: the enemies come in ascending order
        // of ids.
        unseen.sort_by(|(a, _), (b, _)| b.total_cmp(a));
        let sign = self.size(OwnSprite::TELEGRAPH);
        for (warning, pos) in unseen {
            let at = self.beyond(self.cam.to_view(pos)) + vec2(0.0, sign.y / 2.0);
            let covers = |other: &Vec2| (at - other).abs().cmplt(sign).all();
            if !self.warnings.iter().any(covers) {
                self.warning(at, warning, self.depth(pos));
            }
        }
    }

    /// The middle of the sign of something at `to` that has no arrow: at the edge of the field, or
    /// before the arrow to the boss if that is there.
    fn beyond(&self, to: Vec2) -> Vec2 {
        let way = (to - self.cam.player).normalize();
        let sign = self.size(OwnSprite::TELEGRAPH).max_element();
        let at = self.edge(way, sign / 2.0 + GAP);
        match self.arrow {
            Some((arrow, size)) if at.distance(arrow) < (sign + size.max_element()) / 2.0 => {
                self.before_arrow(arrow, size, way)
            }
            _ => at,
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

    /// Clear from the start, and still clearer up to the first shot, when it is time to be gone.
    fn warning(&mut self, foot: Vec2, progress: f32, sort: f32) {
        let alpha = 155.0 + 100.0 * progress.clamp(0.0, 1.0);
        let tint = [255, 255, 255, alpha as u8];
        let sign = Shape::Upright(foot);
        self.push(Layer::Overlay, sort, OwnSprite::TELEGRAPH, sign, tint);
        self.warnings.push(foot);
    }

    /// At the edge of the field on the way to `to`. Returns the middle of the place beside it for
    /// what there is to say.
    fn arrow(&mut self, to: Vec2, warning: bool) -> Vec2 {
        let scale = if warning { ARROW_WARNING } else { ARROW };
        let size = self.size(OwnSprite::ARROW) * scale;
        let way = (to - self.cam.player).normalize();
        let at = self.edge(way, size.max_element() / 2.0 + GAP);
        let quad = square(at, way.perp() * size.x, -way * size.y);
        self.push(Layer::Overlay, f32::MAX, OwnSprite::ARROW, quad, PLAIN);
        self.arrow = Some((at, size));
        self.before_arrow(at, size, way)
    }

    /// The middle of the place for a sign on this side of an arrow of `size` points at `at`.
    fn before_arrow(&self, at: Vec2, size: Vec2, way: Vec2) -> Vec2 {
        let sign = self.size(OwnSprite::TELEGRAPH);
        let beside = at - way * (size.y / 2.0 + GAP + sign.y / 2.0);
        if beside.x.abs() + sign.x / 2.0 <= self.half.x - Viewport::PANEL_WIDTH {
            return beside;
        }
        // Below a column, it may be higher than the arrow.
        let top = self.below_column(beside) + GAP + sign.y / 2.0;
        beside.with_y(beside.y.max(top))
    }

    /// Where the boss will appear, and in how many seconds.
    pub(super) fn mark(&mut self, v: &ViewState) {
        let (Some(pos), Some(seconds)) = (v.mark(), v.countdown()) else {
            return;
        };
        let size = self.size(OwnSprite::BOSS_MARK) / TILE;
        // Chalk on the rug, so it turns with it.
        let mark = Shape::Quad(self.lying(pos, size));
        self.push(Layer::Floor, 2.0, OwnSprite::BOSS_MARK, mark, PLAIN);
        let at = self.cam.to_view(pos);
        let height = DIGIT.y * COUNTDOWN;
        let middle = if self.in_sight(at) {
            let top = GAP + height / 2.0 - self.half.y;
            let above = at.y - (size.y * TILE + height) / 2.0 - GAP;
            at.with_y(above.max(top))
        } else {
            self.arrow(at, false)
        };
        let foot = middle + vec2(0.0, height / 2.0);
        self.digits(&seconds.to_string(), foot, COUNTDOWN, PLAIN);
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
        let (aside, tint) = match number.enemy {
            // The place above the head belongs to the warning.
            Some(_) => {
                let width = DIGIT.x * number.text.len() as f32;
                (
                    (self.size(OwnSprite::TELEGRAPH).x + width) / 2.0 + GAP,
                    PLAIN,
                )
            }
            None => (0.0, HURT),
        };
        self.digits(&number.text, at + vec2(aside, 0.0), 1.0, tint);
    }

    /// `foot` is the middle of the lower edge. Above the bars and signs of everyone.
    fn digits(&mut self, text: &str, foot: Vec2, scale: f32, tint: [u8; 4]) {
        let last = text.chars().count() as f32 - 1.0;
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

    /// Whether nothing of the app covers what is there, and the field has not ended.
    fn in_sight(&self, at: Vec2) -> bool {
        let covered = if at.y < self.below_column(at) {
            Viewport::PANEL_WIDTH
        } else {
            0.0
        };
        at.abs().cmplt(self.half - Vec2::X * covered).all()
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
