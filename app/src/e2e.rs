//! What a test page tells of the game. In the page of the players there is none of it, because the
//! feature `e2e` is off there.

use client::Screen;
use glam::Vec2;
use render::{Layer, SHOOT_POSE, Shape};
use serde::Serialize;
use sim::Tick;
use sim::world::WorldKind;

use crate::fit::Fit;
use crate::game::Game;

/// Goes up when a field gets another meaning.
const VERSION: u32 = 1;
/// After a longer break between two frames, in seconds, the game leaves out ticks and the input in
/// them.
const LATE: f64 = 0.1;

/// How a frame lies on the page.
pub(crate) struct Picture {
    pub backend: &'static str,
    pub fit: Fit,
    pub scale_factor: f64,
    /// Whether a button has the focus.
    pub focused: bool,
}

/// What comes out of the speaker.
pub(crate) struct Heard {
    /// How many sounds have begun by now.
    pub sounds: u32,
    /// Whether the music plays.
    pub music: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct State {
    v: u32,
    frame: u64,
    at: f64,
    late_frames: u32,
    backend: &'static str,
    screen: &'static str,
    characters: Option<usize>,
    ready: bool,
    world: Option<&'static str>,
    confirmed: Option<Confirmed>,
    shown: Option<Point>,
    hero: Option<Area>,
    sounds: u32,
    music: bool,
    level: Option<u8>,
    /// Gathered at this level.
    xp: Option<u32>,
    /// How many packs of the content this connection has asked the server for.
    packs_wanted: u32,
}

#[derive(Serialize)]
struct Confirmed {
    tick: Tick,
    x: f32,
    y: f32,
}

#[derive(Serialize)]
struct Point {
    x: f32,
    y: f32,
}

/// In pixels of CSS from the corner of the page.
#[derive(Serialize)]
struct Area {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

#[derive(Default)]
pub(crate) struct Probe {
    frame: u64,
    late_frames: u32,
    /// When the last frame was, and in which world.
    last: Option<(f64, WorldKind)>,
}

impl Probe {
    /// Takes note of a frame that has just been drawn, `at` in seconds, and tells of it in JSON.
    pub fn frame(&mut self, at: f64, game: &Game, picture: Picture, heard: Heard) -> String {
        let view = game.view();
        let world = (view.screen == Screen::World).then_some(view.world);
        self.frame += 1;
        self.count_late(at, world);

        let confirmed = game.confirmed();
        let character = world.and_then(|_| game.character());
        let state = State {
            v: VERSION,
            frame: self.frame,
            at,
            late_frames: self.late_frames,
            backend: picture.backend,
            screen: match view.screen {
                Screen::Connecting => "connecting",
                Screen::ServerDown => "server-down",
                Screen::WrongVersion => "wrong-version",
                Screen::Characters(_) => "characters",
                Screen::Loading { .. } => "loading",
                Screen::World => "world",
                Screen::Dead(_) => "dead",
            },
            characters: match &view.screen {
                Screen::Characters(list) => Some(list.len()),
                _ => None,
            },
            ready: match view.screen {
                Screen::Characters(_) => picture.focused,
                Screen::World => confirmed.is_some(),
                _ => false,
            },
            world: world.map(|world| match world {
                WorldKind::Town => "town",
                WorldKind::Arena => "arena",
                WorldKind::Attic => "attic",
            }),
            confirmed: confirmed.map(|(tick, Vec2 { x, y })| Confirmed { tick, x, y }),
            shown: world.map(|_| Point {
                x: view.me.pos.x,
                y: view.me.pos.y,
            }),
            hero: hero(game, &picture),
            sounds: heard.sounds,
            music: heard.music,
            level: character.map(|character| character.level),
            xp: character.map(|character| character.xp),
            packs_wanted: game.packs_wanted(),
        };
        serde_json::to_string(&state).expect("names and numbers always make JSON")
    }

    /// Counts from the last way into a world.
    fn count_late(&mut self, at: f64, world: Option<WorldKind>) {
        match (self.last, world) {
            (Some((last, before)), Some(now)) if before == now => {
                self.late_frames += u32::from(at - last > LATE);
            }
            _ => self.late_frames = 0,
        }
        self.last = world.map(|world| (at, world));
    }
}

/// Where the player's own figure is drawn. `None` if it is not.
fn hero(game: &Game, picture: &Picture) -> Option<Area> {
    let bundle = game.bundle()?;
    let class = bundle.content.classes.get(&game.view().me.class)?;
    let sprite = bundle.sprites.get(&class.sprite)?;
    let scene = game.scene(picture.fit.field.half);
    // With its usual picture or in the pose of a shot, which stands on the same feet. The area is
    // that of the usual picture either way.
    let is_hero = |name: &str| {
        let pose = name
            .strip_suffix(SHOOT_POSE)
            .and_then(|rest| rest.strip_suffix('.'));
        pose.unwrap_or(name) == class.sprite
    };
    let feet = scene.iter().filter_map(|item| match item.shape {
        Shape::Upright(foot) | Shape::Mirrored(foot)
            if item.layer == Layer::Standing && is_hero(item.sprite) =>
        {
            Some(foot)
        }
        _ => None,
    });
    // The camera knows where the player is, others of the same class are farther from there.
    let place = game.camera().player;
    let foot = feet.min_by(|a, b| a.distance(place).total_cmp(&b.distance(place)))?;
    let area = picture.fit.field.upright(foot, sprite.size());
    let scale = picture.fit.native_pixels_per_point(picture.scale_factor);
    let [corner, size] = area.map(|pixels| pixels / scale);
    Some(Area {
        x: corner.x,
        y: corner.y,
        width: size.x,
        height: size.y,
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use glam::{UVec2, uvec2};
    use protocol::{OtherPlayer, ServerMsg, Snapshot};
    use serde_json::{Value, json};
    use sim::EntityId;
    use sim::player::PlayerState;

    use super::*;
    use crate::game::tests::{Line, at_the_list, connected, in_town, newcomer, say};

    const WINDOW: UVec2 = uvec2(1280, 720);

    fn picture(window: UVec2, scale_factor: f64) -> Picture {
        Picture {
            backend: "webgl2",
            fit: Fit::new(window, window),
            scale_factor,
            focused: true,
        }
    }

    fn told(probe: &mut Probe, at: f64, game: &Game, picture: Picture) -> Value {
        let heard = Heard {
            sounds: 3,
            music: true,
        };
        serde_json::from_str(&probe.frame(at, game, picture, heard)).unwrap()
    }

    fn told_once(game: &Game) -> Value {
        told(&mut Probe::default(), 1.0, game, picture(WINDOW, 1.0))
    }

    /// The first word from the server since the way into the town.
    fn hear_a_snapshot(game: &mut Game, line: &RefCell<Line>) -> Vec2 {
        hear_of_others(game, line, Vec::new())
    }

    fn hear_of_others(game: &mut Game, line: &RefCell<Line>, others: Vec<OtherPlayer>) -> Vec2 {
        let bundle = game.bundle().unwrap();
        let spawn = bundle.maps["town"].spawn;
        let snapshot = Snapshot {
            tick: 345,
            me: PlayerState::enter(&newcomer(bundle), &bundle.content, spawn, 340),
            frozen: false,
            slack: 2,
            gear: None,
            others,
            events: Vec::new(),
        };
        say(line, ServerMsg::Snapshot(snapshot));
        game.frame(1.1);
        spawn
    }

    #[test]
    fn every_field_has_its_name() {
        let state = told_once(&at_the_list().0);
        let mut names: Vec<&str> = state.as_object().unwrap().keys().map(|k| &**k).collect();
        names.sort_unstable();
        let expected = [
            "at",
            "backend",
            "characters",
            "confirmed",
            "frame",
            "hero",
            "lateFrames",
            "level",
            "music",
            "packsWanted",
            "ready",
            "screen",
            "shown",
            "sounds",
            "v",
            "world",
            "xp",
        ];
        assert_eq!(names, expected);
        assert_eq!((&state["v"], &state["frame"]), (&json!(1), &json!(1)));
        assert_eq!(state["backend"], "webgl2");
        assert_eq!(state["sounds"], 3);
        assert_eq!(state["music"], true);
    }

    #[test]
    fn the_list_is_ready_once_a_button_has_the_focus() {
        let (game, _line) = at_the_list();
        let state = told_once(&game);
        assert_eq!(state["screen"], "characters");
        assert_eq!(state["characters"], 1);
        assert_eq!(state["ready"], true);
        for name in ["world", "confirmed", "shown", "hero", "level", "xp"] {
            assert_eq!(state[name], Value::Null, "{name}");
        }

        let unfocused = Picture {
            focused: false,
            ..picture(WINDOW, 1.0)
        };
        let state = told(&mut Probe::default(), 1.0, &game, unfocused);
        assert_eq!(state["ready"], false);
    }

    #[test]
    fn packs_count_when_the_server_is_asked_for_them() {
        let (game, _line) = connected();
        assert_eq!(told_once(&game)["packsWanted"], 0);
        // Nothing is on the shelf.
        let (game, _line) = in_town();
        let packs = game.bundle().unwrap().maps.len() + 2;
        assert_eq!(told_once(&game)["packsWanted"], packs);
    }

    /// The list may come first, but nobody can play before the content is there.
    #[test]
    fn without_content_there_is_nothing_to_press() {
        let (mut game, line) = connected();
        let characters = Vec::new();
        say(&line, ServerMsg::Welcome { characters });
        game.frame(1.0);
        let state = told_once(&game);
        assert_eq!(state["screen"], "connecting");
        assert_eq!(state["characters"], Value::Null);
        assert_eq!(state["ready"], false);
    }

    #[test]
    fn the_town_is_ready_with_the_first_snapshot() {
        let (mut game, line) = in_town();
        let state = told_once(&game);
        assert_eq!(
            (&state["screen"], &state["world"]),
            (&json!("world"), &json!("town"))
        );
        assert_eq!(
            (&state["ready"], &state["confirmed"]),
            (&json!(false), &Value::Null)
        );

        let spawn = hear_a_snapshot(&mut game, &line);
        let state = told_once(&game);
        assert_eq!(state["ready"], true);
        // The tick is the player's own, not that of the world.
        let confirmed = json!({ "tick": 340, "x": spawn.x, "y": spawn.y });
        assert_eq!(state["confirmed"], confirmed);
        assert_eq!(state["shown"], json!({ "x": spawn.x, "y": spawn.y }));
        assert_eq!(state["characters"], Value::Null);
    }

    #[test]
    fn the_level_and_the_experience_are_of_the_own_character() {
        let (mut game, line) = in_town();
        let state = told_once(&game);
        assert_eq!((&state["level"], &state["xp"]), (&json!(1), &json!(0)));

        let mut grown = newcomer(game.bundle().unwrap());
        (grown.level, grown.xp) = (7, 180);
        say(&line, ServerMsg::Character(grown));
        game.frame(1.1);
        let state = told_once(&game);
        assert_eq!((&state["level"], &state["xp"]), (&json!(7), &json!(180)));
    }

    #[test]
    fn the_hero_is_where_it_is_drawn() {
        let (game, _line) = in_town();
        // The second one is a Retina screen: twice the pixels on the same page.
        for (window, scale_factor) in [(WINDOW, 1.0), (WINDOW * 2, 2.0)] {
            let picture = picture(window, scale_factor);
            let state = told(&mut Probe::default(), 1.0, &game, picture);
            let expected = json!({ "x": 469.0, "y": 448.0, "width": 42.0, "height": 48.0 });
            assert_eq!(state["hero"], expected, "{window}");
        }
    }

    #[test]
    fn another_one_in_the_middle_of_the_screen_is_not_the_hero() {
        let (mut game, line) = in_town();
        hear_a_snapshot(&mut game, &line);
        let alone = told_once(&game)["hero"].clone();

        let (mut game, line) = in_town();
        let other = OtherPlayer {
            id: EntityId(77),
            class: game.view().me.class.clone(),
            tick: 345,
            pos: game.camera().to_world(Vec2::ZERO),
            hp: 1.0,
        };
        hear_of_others(&mut game, &line, vec![other]);
        assert_eq!(game.view().others.len(), 1);
        assert_eq!(told_once(&game)["hero"], alone);
    }

    #[test]
    fn late_frames_count_from_the_last_way_into_a_world() {
        let (list, _line) = at_the_list();
        let (town, _line) = in_town();
        let mut probe = Probe::default();
        for (at, game, late) in [
            (1.0, &list, 0),
            (2.0, &list, 0),
            (3.0, &town, 0),
            (3.09, &town, 0),
            (3.2, &town, 1),
            (4.2, &town, 2),
            (5.2, &list, 0),
            (6.2, &town, 0),
        ] {
            let state = told(&mut probe, at, game, picture(WINDOW, 1.0));
            assert_eq!(state["lateFrames"], late, "at {at}");
        }
    }
}
