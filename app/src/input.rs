//! Turns keys and the mouse into what the player wants. Nothing else knows about keys.

use std::collections::BTreeMap;

use client::{Camera, Intent};
use glam::{Vec2, ivec2};
use sim::player::{ABILITY, HEAL, SHOOT};

use crate::settings::{Binding, Command, Settings};

/// For how long a tap turns the view if it turns smoothly, in seconds. Without it, that would be one
/// frame, however long that is.
const TAP_TURN: f32 = 1.0 / 60.0;

#[derive(Debug, Clone, Copy, Default)]
struct Press {
    down: bool,
    /// It went down after the last tick. Even a tap that is over before the next one counts for it.
    fresh: bool,
    /// What the view still has to turn for if the key is let go now, in seconds.
    turn_due: f32,
}

impl Press {
    fn set(&mut self, down: bool) {
        self.fresh |= down;
        self.down = down;
        if down {
            self.turn_due = TAP_TURN;
        }
    }

    fn turn(&mut self, passed: f32) -> f32 {
        let first = self.turn_due == TAP_TURN;
        let turn = match self.down {
            // It may still be a tap.
            true if first => passed.min(TAP_TURN),
            true => passed,
            false => self.turn_due,
        };
        self.turn_due = (self.turn_due - turn).max(0.0);
        turn
    }

    fn counts(self) -> bool {
        self.down || self.fresh
    }
}

pub struct InputState {
    settings: Settings,
    presses: BTreeMap<Command, Press>,
    /// In points from the middle of the field.
    cursor: Vec2,
    /// It shoots without the key of `Command::Shoot`.
    auto: bool,
}

impl InputState {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            presses: BTreeMap::new(),
            cursor: Vec2::ZERO,
            auto: false,
        }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn set_settings(&mut self, settings: Settings) {
        self.settings = settings;
    }

    /// What `binding` is for.
    pub fn commands(&self, binding: Binding) -> Vec<Command> {
        let keys = self.settings.keys.iter();
        keys.filter(|(_, bound)| **bound == binding)
            .map(|(command, _)| *command)
            .collect()
    }

    pub fn press(&mut self, binding: Binding, down: bool) {
        for command in self.commands(binding) {
            self.presses.entry(command).or_default().set(down);
        }
    }

    /// As if the key of `command` were down all the time.
    pub fn hold(&mut self, command: Command) {
        let press = self.presses.entry(command).or_default();
        if !press.down {
            press.set(true);
        }
    }

    pub fn mouse(&mut self, cursor: Vec2) {
        self.cursor = cursor;
    }

    #[cfg(feature = "dev")]
    pub fn cursor(&self) -> Vec2 {
        self.cursor
    }

    /// As if the player had let go of everything.
    pub fn release(&mut self) {
        self.presses.clear();
        self.auto = false;
    }

    /// Whether it shoots on its own.
    pub fn auto(&self) -> bool {
        self.auto
    }

    pub fn toggle_auto(&mut self) {
        self.auto = !self.auto;
    }

    pub fn stop_auto(&mut self) {
        self.auto = false;
    }

    /// The last intent has made it into a tick, or there is none for it: a tap must not wait for
    /// one that comes much later.
    pub fn tick_passed(&mut self) {
        for press in self.presses.values_mut() {
            press.fresh = false;
        }
    }

    /// Which way the keys that are held turn the view: 1 is to the right, -1 to the left.
    pub fn held_turn(&self) -> i32 {
        let held = |command| self.presses.get(&command).is_some_and(|press| press.down);
        i32::from(held(Command::TurnRight)) - i32::from(held(Command::TurnLeft))
    }

    /// For how many seconds the view turns in a frame that is `passed` seconds after the last one, if
    /// it turns smoothly. Negative is to the left.
    pub fn turn(&mut self, passed: f32) -> f32 {
        let mut turn = |command| {
            let press = self.presses.get_mut(&command);
            press.map_or(0.0, |press| press.turn(passed))
        };
        turn(Command::TurnRight) - turn(Command::TurnLeft)
    }

    pub fn intent(&self, camera: &Camera) -> Intent {
        let keys = ivec2(
            self.axis(Command::Left, Command::Right),
            self.axis(Command::Up, Command::Down),
        );
        let buttons = [
            (self.auto || self.counts(Command::Shoot), SHOOT),
            (self.counts(Command::Ability), ABILITY),
            (self.counts(Command::Heal), HEAL),
        ];
        let buttons = buttons.into_iter().filter(|(pressed, _)| *pressed);
        Intent {
            mv: camera.move_angle(keys),
            aim: camera.aim_angle(self.cursor),
            buttons: buttons.fold(0, |all, (_, button)| all | button),
        }
    }

    fn axis(&self, less: Command, more: Command) -> i32 {
        i32::from(self.counts(more)) - i32::from(self.counts(less))
    }

    fn counts(&self, command: Command) -> bool {
        self.presses.get(&command).is_some_and(|p| p.counts())
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

    use glam::vec2;
    use winit::keyboard::KeyCode;

    use super::*;
    use crate::settings::MouseKey;

    const TRIGGER: Binding = Binding::Mouse(MouseKey::Left);

    const STRAIGHT: Camera = Camera {
        center: Vec2::ZERO,
        angle: 0.0,
        player: vec2(0.0, 60.0),
    };

    fn input() -> InputState {
        InputState::new(Settings::default())
    }

    fn holding(keys: &[KeyCode]) -> InputState {
        let mut input = input();
        for key in keys {
            input.press((*key).into(), true);
        }
        input
    }

    #[track_caller]
    fn assert_angle(actual: f32, expected: f32) {
        let off = (actual - expected + PI).rem_euclid(TAU) - PI;
        assert!(off.abs() < 1e-4, "expected {expected}, got {actual}");
    }

    #[test]
    fn everything_can_be_released_at_once() {
        let mut input = holding(&[KeyCode::KeyW, KeyCode::KeyE, KeyCode::Space, KeyCode::KeyF]);
        input.press(TRIGGER, true);
        let before = input.intent(&STRAIGHT);
        assert!(before.mv.is_some() && input.turn(0.01) != 0.0);
        assert_eq!(before.buttons, SHOOT | ABILITY | HEAL);

        input.release();
        let after = input.intent(&STRAIGHT);
        let turn = input.turn(0.01);
        assert_eq!((after.mv, after.buttons, turn), (None, 0, 0.0));
    }

    #[test]
    fn auto_fire_shoots_until_it_is_stopped() {
        let mut input = input();
        assert!(!input.auto());
        input.toggle_auto();
        input.tick_passed();
        assert_eq!(input.intent(&STRAIGHT).buttons, SHOOT);
        // The trigger changes nothing, held or let go.
        input.press(TRIGGER, true);
        assert_eq!(input.intent(&STRAIGHT).buttons, SHOOT);
        input.press(TRIGGER, false);
        input.tick_passed();
        assert_eq!(input.intent(&STRAIGHT).buttons, SHOOT);
        input.toggle_auto();
        assert_eq!(input.intent(&STRAIGHT).buttons, 0);
        input.toggle_auto();
        input.release();
        assert_eq!((input.auto(), input.intent(&STRAIGHT).buttons), (false, 0));
        input.toggle_auto();
        input.stop_auto();
        assert!(!input.auto());
    }

    #[test]
    fn opposite_keys_cancel() {
        use KeyCode::{KeyA, KeyD, KeyE, KeyQ, KeyS, KeyW};
        assert_eq!(holding(&[KeyW, KeyS]).intent(&STRAIGHT).mv, None);
        assert_eq!(holding(&[KeyA, KeyD]).intent(&STRAIGHT).mv, None);
        assert_eq!(holding(&[KeyQ, KeyE]).turn(0.01), 0.0);
        let diagonal = holding(&[KeyW, KeyD]).intent(&STRAIGHT).mv;
        assert_angle(diagonal.unwrap(), -FRAC_PI_4);
        // The two that are left decide.
        let mut input = holding(&[KeyW, KeyA, KeyS]);
        assert_angle(input.intent(&STRAIGHT).mv.unwrap(), PI);
        input.tick_passed();
        input.press(KeyW.into(), false);
        let down_left = input.intent(&STRAIGHT).mv;
        assert_angle(down_left.unwrap(), PI - FRAC_PI_4);
    }

    /// What turns the view in steps.
    #[test]
    fn both_turn_keys_held_do_not_turn() {
        let mut input = holding(&[KeyCode::KeyQ, KeyCode::KeyE]);
        assert_eq!(input.held_turn(), 0);
        input.press(KeyCode::KeyQ.into(), false);
        assert_eq!(input.held_turn(), 1);
    }

    #[test]
    fn a_tap_shorter_than_a_tick_counts() {
        let mut input = input();
        for binding in [TRIGGER, KeyCode::Space.into(), KeyCode::KeyD.into()] {
            input.press(binding, true);
            input.press(binding, false);
        }
        let tapped = input.intent(&STRAIGHT);
        assert_eq!((tapped.mv, tapped.buttons), (Some(0.0), SHOOT | ABILITY));
        input.tick_passed();
        let after = input.intent(&STRAIGHT);
        assert_eq!((after.mv, after.buttons), (None, 0));
    }

    #[test]
    fn a_tap_turns_the_view_by_as_much_at_any_frame_rate() {
        for rate in [24.0, 30.0, 60.0, 144.0, 240.0] {
            // Over before the frame, in the middle of one and after several.
            for frames in [0, 1, (rate / 60.0) as u32] {
                for (key, sign) in [(KeyCode::KeyE, 1.0), (KeyCode::KeyQ, -1.0)] {
                    let mut input = input();
                    input.press(key.into(), true);
                    let held: f32 = (0..frames).map(|_| input.turn(1.0 / rate)).sum();
                    input.press(key.into(), false);
                    let rest: f32 = (0..9).map(|_| input.turn(1.0 / rate)).sum();
                    let turned = (held + rest) * sign;
                    assert!(
                        (turned - 1.0 / 60.0).abs() < 1e-5,
                        "{rate} {frames} {turned}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_held_key_turns_at_full_speed_from_the_second_frame_on() {
        for rate in [24.0, 30.0, 60.0, 144.0] {
            let mut input = input();
            input.press(KeyCode::KeyE.into(), true);
            let frame = 1.0 / rate;
            assert_eq!(input.turn(frame), frame.min(1.0 / 60.0), "{rate}");
            for _ in 0..5 {
                assert_eq!(input.turn(frame), frame, "{rate}");
            }
            input.press(KeyCode::KeyE.into(), false);
            // The tap is long over at all of these rates.
            assert_eq!(input.turn(frame), 0.0, "{rate}");
        }
    }

    #[test]
    fn movement_and_aim_follow_the_turned_view() {
        let turned = Camera {
            center: vec2(20.0, 15.0),
            angle: FRAC_PI_2,
            player: Vec2::ZERO,
        };
        let mut input = holding(&[KeyCode::KeyW]);
        // What is up on the screen is to the right in the world.
        assert_angle(input.intent(&turned).mv.unwrap(), 0.0);
        assert_angle(input.intent(&STRAIGHT).mv.unwrap(), -FRAC_PI_2);

        for cursor in [vec2(100.0, 0.0), vec2(-30.0, -40.0), vec2(0.5, 170.0)] {
            input.mouse(cursor);
            for camera in [STRAIGHT, turned] {
                let target = camera.to_world(cursor) - camera.center;
                assert_angle(input.intent(&camera).aim, target.to_angle());
            }
        }
    }

    #[test]
    fn keys_do_what_the_settings_say() {
        let mut settings = Settings::default();
        settings.keys.insert(Command::Up, KeyCode::ArrowUp.into());
        let mut input = InputState::new(settings);
        input.press(KeyCode::KeyW.into(), true);
        assert_eq!(input.intent(&STRAIGHT).mv, None);
        input.press(KeyCode::ArrowUp.into(), true);
        assert_angle(input.intent(&STRAIGHT).mv.unwrap(), -FRAC_PI_2);
        assert_eq!(input.commands(KeyCode::ArrowUp.into()), [Command::Up]);
        assert_eq!(input.commands(KeyCode::KeyW.into()), []);
    }
}
