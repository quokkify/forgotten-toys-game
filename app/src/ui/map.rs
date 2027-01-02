//! The map on the panel: which part of the world it shows and which way round, the ground, and the
//! marks of who and what is there. It knows no more than what `ViewState` has for the field.

use std::f32::consts::FRAC_PI_2;

use egui::emath::Rot2;
use egui::{Align2, Rect, Ui, UiBuilder};
use glam::Vec2;
use sim::map::Map;

use super::Shown;
use super::panel::MAP;
use super::skin::{ARROW, Skin};
use super::widgets::{draw_at, draw_turned, piece, size_of};
use crate::settings::MapView;

/// Of a map with a longer side, only so many tiles around the player are shown.
const MOST_TILES: f32 = 64.0;
/// How many more tiles than a circle has from side to side.
const AROUND_CIRCLE: f32 = 2.0;
/// Of the place where the next boss appears, in seconds: half of them it is there, half of them not.
/// Whoever makes it shorter looks at `BLINK` in `render/src/scene/signs.rs` first: both blink at once.
const BLINK: f64 = 1.0;

/// How the world lies on the map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Look {
    /// What is in the middle of the window.
    middle: Vec2,
    /// In points.
    per_tile: f32,
    /// As that of `Camera`.
    angle: f32,
}

impl Look {
    /// A small map is there as a whole, whichever way it is turned, and only turns. A large one moves
    /// under the player, who is at `me`.
    pub fn of(map: &Map, me: Vec2, angle: f32) -> Self {
        let size = map.size.as_vec2();
        let (middle, tiles) = match map.circle {
            _ if size.max_element() > MOST_TILES => (me, MOST_TILES),
            Some((middle, radius)) => (middle, 2.0 * radius + AROUND_CIRCLE),
            None => (size / 2.0, size.length()),
        };
        Self {
            middle,
            per_tile: MAP.width() / tiles,
            angle,
        }
    }

    /// In points from the middle of the window, Y down.
    pub fn place(&self, world: Vec2) -> egui::Vec2 {
        let way = Vec2::from_angle(-self.angle).rotate(world - self.middle);
        egui::vec2(way.x, way.y) * self.per_tile
    }
}

/// With its middle in that of `window`, and nothing beyond. `name` paints the name of the map, which
/// lies on the ground and hides no mark.
pub(super) fn show(ui: &mut Ui, shown: &Shown, window: Rect, name: impl FnOnce(&Ui)) {
    let angle = match shown.settings.map {
        MapView::Turns => Some(shown.angle),
        MapView::Still => Some(0.0),
        MapView::Hidden => None,
    };
    let (Some(map), Some(angle)) = (shown.map, angle) else {
        return name(ui);
    };
    let view = shown.view;
    let look = Look::of(map, view.me.pos, angle);
    let place = |world| window.center() + look.place(world);
    let ui = &mut ui.new_child(UiBuilder::new().max_rect(window));
    ui.set_clip_rect(window);

    let skin = Skin::of(ui.ctx());
    let ground = shown.ground;
    let ground = ground.and_then(|ground| skin.ground(ui.ctx(), ground, map.size));
    if let Some(ground) = ground {
        let size = map.size.as_vec2();
        draw_turned(ui, &ground, |share| {
            place(Vec2::new(share.x, share.y) * size)
        });
    }

    name(ui);

    // From the lowest to the one on top.
    let doors = map.portals.iter().map(|door| ("map_door", door.centre));
    let bags = view.loot.iter().map(|bag| ("map_bag", bag.pos));
    let friends = view.others.iter().map(|other| ("map_friend", other.pos));
    let [enemies, bosses] = [("map_enemy", false), ("map_boss", true)].map(|(name, boss)| {
        let such = view.enemies.iter().filter(move |enemy| enemy.boss == boss);
        such.map(move |enemy| (name, enemy.pos))
    });
    let next = view
        .mark()
        .filter(|_| shown.now.rem_euclid(BLINK) < BLINK / 2.0);
    let next = next.map(|pos| ("map_boss", pos));
    let marks = doors.chain(bags).chain(friends);
    for (name, pos) in marks.chain(enemies).chain(bosses).chain(next) {
        let middle = Rect::from_pos(place(pos));
        draw_at(ui, &piece(ui, name), Align2::CENTER_CENTER, middle);
    }

    // In its picture the arrow points up, and an angle of 0 is to the right.
    let turned = Rot2::from_angle(shown.aim - angle + FRAC_PI_2);
    let arrow = piece(ui, ARROW);
    let (me, size) = (place(view.me.pos), size_of(ui, &arrow));
    draw_turned(ui, &arrow, |share| {
        me + turned * ((share - egui::Pos2::new(0.5, 0.5)) * size)
    });
}

#[cfg(test)]
mod tests {
    use std::f32::consts::{FRAC_PI_4, TAU};

    use client::{Camera, Sight};
    use glam::{uvec2, vec2};

    use super::*;
    use crate::ui::tests::bundle;

    const ME: Vec2 = vec2(20.3, 15.6);
    const THERE: Vec2 = vec2(31.0, 9.5);

    fn town() -> Map {
        bundle().maps["town"].clone()
    }

    #[test]
    fn the_map_shows_the_same_way_as_the_screen() {
        for sight in [Sight::Ahead, Sight::Centered] {
            for turns in 0..8 {
                let angle = turns as f32 * FRAC_PI_4;
                let camera = Camera {
                    center: ME,
                    angle,
                    player: sight.place(),
                };
                let look = Look::of(&town(), ME, angle);
                let on_screen = camera.to_view(THERE) - camera.to_view(ME);
                let on_map = look.place(THERE) - look.place(ME);
                let on_map = vec2(on_map.x, on_map.y);
                assert!(
                    on_screen.angle_to(on_map).abs() < 1e-3,
                    "{sight:?}, {angle}"
                );
            }
        }
    }

    #[test]
    fn all_of_a_small_map_is_in_sight() {
        let (town, mut rug) = (town(), bundle().maps["arena"].clone());
        let size = town.size.as_vec2();
        assert_eq!(size, vec2(48.0, 39.0));
        let corners = [Vec2::ZERO, vec2(size.x, 0.0), vec2(0.0, size.y), size];
        let (mut middle, radius) = rug.circle.unwrap();
        // It need not be in the middle of its map.
        middle += vec2(3.0, -2.0);
        rug.circle = Some((middle, radius));
        let edge = (0..64).map(|step| {
            let way = Vec2::from_angle(step as f32 * TAU / 64.0);
            middle + way * radius
        });
        for (map, places) in [(town, corners.to_vec()), (rug, edge.collect())] {
            let mut farthest: f32 = 0.0;
            for turns in 0..8 {
                let angle = turns as f32 * FRAC_PI_4;
                let look = Look::of(&map, ME, angle);
                // It stays where it is, wherever the player goes.
                assert_eq!(look, Look::of(&map, THERE, angle));
                for place in &places {
                    let place = look.place(*place).abs().max_elem();
                    assert!(place <= 55.001, "{place} at {angle}");
                    farthest = farthest.max(place);
                }
            }
            // And it is as large as it can be.
            assert!(farthest > 52.0, "{farthest}");
        }
    }

    #[test]
    fn a_large_map_follows_the_player() {
        let of = |size| Map { size, ..town() };
        // One long side is enough, and a circle does not matter then.
        let round = Map {
            circle: Some((vec2(256.0, 256.0), 250.0)),
            ..of(uvec2(512, 512))
        };
        for map in [of(uvec2(512, 512)), of(uvec2(30, 65)), round] {
            for (me, angle) in [(ME, 0.0), (THERE, FRAC_PI_4)] {
                let look = Look::of(&map, me, angle);
                assert_eq!(look.place(me), egui::Vec2::ZERO);
                let way = Vec2::from_angle(angle);
                let edge = look.place(me + way * 32.0);
                assert!((edge - egui::vec2(55.0, 0.0)).length() < 1e-3, "{edge}");
            }
        }
        // That is the largest one that stays.
        let small = of(uvec2(64, 64));
        assert_eq!(Look::of(&small, ME, 0.0), Look::of(&small, THERE, 0.0));
    }
}
