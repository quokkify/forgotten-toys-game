//! Where the enemies are, in what state and which of their bullets are in the air, on any tick. The
//! world and its clients make it from the same events, so all of them see the same fight.

use std::collections::BTreeMap;

use glam::Vec2;

use crate::bullets::Emission;
use crate::defs::{EnemyDefId, PatternId};
use crate::world::{CombatEvent, EVENTS_KEPT};
use crate::{EntityId, Tick};

/// Takes the events in the order of their numbers. What has been over for longer than events are
/// kept is forgotten on the way.
///
/// It can begin in the middle of a fight. Then every enemy needs a `Spawn` with the place where it
/// is now, the last `Move` and the last `State` that have begun, the last `Telegraph` that has, unless
/// it is over, and all events that come after them; and the bullets in the air need their `Fire`.
/// `World::recap` tells all that.
#[derive(Debug, Clone, Default)]
pub struct Timeline {
    enemies: BTreeMap<EntityId, Track>,
    /// In the order of their numbers.
    emissions: Vec<Emission>,
}

/// What is known of one enemy.
#[derive(Debug, Clone)]
struct Track {
    def: EnemyDefId,
    hp: u32,
    max_hp: u32,
    /// From its first tick on, each replaces those before it.
    legs: Vec<Leg>,
    /// The same goes for these.
    states: Vec<State>,
    /// Those that are not over. The same goes for these, too: with its next attack, an enemy has given
    /// up what was left of the one before.
    warnings: Vec<Warning>,
    died: Option<Tick>,
}

#[derive(Debug, Clone, Copy)]
struct Leg {
    from_tick: Tick,
    to_tick: Tick,
    from: Vec2,
    to: Vec2,
}

#[derive(Debug, Clone)]
struct State {
    since: Tick,
    invulnerable: bool,
    pose: String,
}

/// That an attack is on its way.
#[derive(Debug, Clone, PartialEq)]
pub struct Warning {
    pub from_tick: Tick,
    /// When the last shot comes.
    pub to_tick: Tick,
    pub pattern: PatternId,
}

/// An enemy on some tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sighting<'a> {
    pub id: EntityId,
    pub def: &'a EnemyDefId,
    pub pos: Vec2,
    /// Empty for the usual one.
    pub pose: &'a str,
    /// After all hits that the timeline has been told of, whatever the tick.
    pub hp: u32,
    pub max_hp: u32,
    pub warning: Option<&'a Warning>,
}

impl Timeline {
    pub fn apply(&mut self, event: &CombatEvent) {
        let tick = match *event {
            CombatEvent::Spawn {
                enemy,
                ref def,
                tick,
                pos,
                hp,
                max_hp,
            } => {
                let still = Leg {
                    from_tick: tick,
                    to_tick: tick,
                    from: pos,
                    to: pos,
                };
                let track = Track {
                    def: def.clone(),
                    hp,
                    max_hp,
                    legs: vec![still],
                    states: Vec::new(),
                    warnings: Vec::new(),
                    died: None,
                };
                self.enemies.insert(enemy, track);
                tick
            }
            CombatEvent::Move {
                enemy,
                from_tick,
                to_tick,
                from,
                to,
            } => {
                if let Some(track) = self.enemies.get_mut(&enemy) {
                    track.legs.push(Leg {
                        from_tick,
                        to_tick,
                        from,
                        to,
                    });
                }
                from_tick
            }
            CombatEvent::State {
                enemy,
                tick,
                invulnerable,
                ref pose,
            } => {
                if let Some(track) = self.enemies.get_mut(&enemy) {
                    track.states.push(State {
                        since: tick,
                        invulnerable,
                        pose: pose.clone(),
                    });
                }
                tick
            }
            CombatEvent::EnemyDied { enemy, tick } => {
                if let Some(track) = self.enemies.get_mut(&enemy) {
                    track.died = Some(tick);
                }
                self.emissions.retain(|e| e.enemy != enemy);
                tick
            }
            CombatEvent::Fire(ref e) => {
                self.emissions.push(e.clone());
                e.tick
            }
            CombatEvent::Telegraph {
                enemy,
                from_tick,
                to_tick,
                ref pattern,
                ..
            } => {
                if let Some(track) = self.enemies.get_mut(&enemy) {
                    track.warnings.push(Warning {
                        from_tick,
                        to_tick,
                        pattern: pattern.clone(),
                    });
                }
                from_tick
            }
            CombatEvent::EnemyHit {
                enemy,
                damage,
                tick,
                ..
            } => {
                if let Some(track) = self.enemies.get_mut(&enemy) {
                    track.hp = track.hp.saturating_sub(damage);
                }
                tick
            }
            CombatEvent::PlayerFired(_)
            | CombatEvent::LevelUp { .. }
            | CombatEvent::Arena { .. }
            | CombatEvent::Resumed { .. } => return,
        };
        self.forget_before(tick.saturating_sub(EVENTS_KEPT));
    }

    /// `None` before the enemy has appeared and since it has died.
    pub fn pos(&self, id: EntityId, tick: f64) -> Option<Vec2> {
        self.enemies.get(&id)?.pos(tick)
    }

    pub fn invulnerable(&self, id: EntityId, tick: Tick) -> bool {
        let track = self.enemies.get(&id);
        let state = track.and_then(|track| track.state(f64::from(tick)));
        state.is_some_and(|state| state.invulnerable)
    }

    /// Those who are there on `tick`, in ascending order of ids.
    pub fn enemies(&self, tick: f64) -> impl Iterator<Item = Sighting<'_>> {
        let enemies = self.enemies.iter();
        enemies.filter_map(move |(&id, track)| {
            Some(Sighting {
                id,
                def: &track.def,
                pos: track.pos(tick)?,
                pose: track.state(tick).map_or("", |state| &state.pose),
                hp: track.hp,
                max_hp: track.max_hp,
                warning: track.warning(tick),
            })
        })
    }

    /// What another timeline that begins on `tick` has to be told of a living enemy: where it is
    /// then, or when and where it will appear, and every `Move` and `State` from the last that have
    /// begun on.
    pub(crate) fn course(
        &self,
        enemy: EntityId,
        tick: Tick,
    ) -> Option<(Tick, Vec2, Vec<CombatEvent>)> {
        let mut track = self.enemies.get(&enemy)?.clone();
        track.forget_before(tick);
        let from = tick.max(track.legs.first()?.from_tick);
        let pos = self.pos(enemy, f64::from(from))?;
        let legs = track.legs.into_iter().map(|leg| CombatEvent::Move {
            enemy,
            from_tick: leg.from_tick,
            to_tick: leg.to_tick,
            from: leg.from,
            to: leg.to,
        });
        let states = track.states.into_iter().map(|state| CombatEvent::State {
            enemy,
            tick: state.since,
            invulnerable: state.invulnerable,
            pose: state.pose,
        });
        Some((from, pos, legs.chain(states).collect()))
    }

    pub(crate) fn emissions(&self) -> &[Emission] {
        &self.emissions
    }

    /// Every emission that may have a bullet in the air on `tick`, and some that have none: how long
    /// a bullet lives is up to its pattern.
    pub fn live_emissions(&self, tick: Tick) -> &[Emission] {
        let live = |e: &Emission| (e.tick..=e.tick + EVENTS_KEPT).contains(&tick);
        let first = self.emissions.iter().position(live);
        let last = self.emissions.iter().rposition(live);
        match (first, last) {
            (Some(first), Some(last)) => &self.emissions[first..=last],
            _ => &[],
        }
    }

    /// For whoever knows the patterns, and with them what is over sooner.
    pub fn retain_emissions(&mut self, keep: impl FnMut(&Emission) -> bool) {
        self.emissions.retain(keep);
    }

    fn forget_before(&mut self, tick: Tick) {
        self.emissions.retain(|e| e.tick >= tick);
        self.enemies
            .retain(|_, track| track.died.is_none_or(|died| died >= tick));
        for track in self.enemies.values_mut() {
            track.forget_before(tick);
        }
    }
}

impl Track {
    fn pos(&self, tick: f64) -> Option<Vec2> {
        if self.died.is_some_and(|died| tick >= f64::from(died)) {
            return None;
        }
        let mut legs = self.legs.iter();
        let leg = legs.rfind(|leg| f64::from(leg.from_tick) <= tick)?;
        Some(leg.pos(tick))
    }

    fn state(&self, tick: f64) -> Option<&State> {
        let mut states = self.states.iter();
        states.rfind(|state| f64::from(state.since) <= tick)
    }

    fn warning(&self, tick: f64) -> Option<&Warning> {
        let mut warnings = self.warnings.iter();
        let last = warnings.rfind(|warning| f64::from(warning.from_tick) <= tick);
        last.filter(|warning| tick < f64::from(warning.to_tick))
    }

    /// What was replaced by then.
    fn forget_before(&mut self, tick: Tick) {
        let leg = self.legs.iter().rposition(|leg| leg.from_tick <= tick);
        self.legs.drain(..leg.unwrap_or(0));
        let state = self.states.iter().rposition(|state| state.since <= tick);
        self.states.drain(..state.unwrap_or(0));
        self.warnings.retain(|warning| warning.to_tick > tick);
    }
}

impl Leg {
    fn pos(&self, tick: f64) -> Vec2 {
        if tick >= f64::from(self.to_tick) {
            return self.to;
        }
        let part = (tick - f64::from(self.from_tick)) / f64::from(self.to_tick - self.from_tick);
        self.from.lerp(self.to, part as f32)
    }
}

#[cfg(test)]
mod tests {
    use glam::vec2;

    use super::*;
    use crate::defs::PatternId;
    use crate::math::Angle;

    const MOUSE: EntityId = EntityId(900);

    fn spawn(tick: Tick, pos: Vec2) -> CombatEvent {
        CombatEvent::Spawn {
            enemy: MOUSE,
            def: EnemyDefId("mouse".to_owned()),
            tick,
            pos,
            hp: 100,
            max_hp: 100,
        }
    }

    fn dash(from_tick: Tick, to_tick: Tick, from: Vec2, to: Vec2) -> CombatEvent {
        CombatEvent::Move {
            enemy: MOUSE,
            from_tick,
            to_tick,
            from,
            to,
        }
    }

    fn state(tick: Tick, invulnerable: bool) -> CombatEvent {
        CombatEvent::State {
            enemy: MOUSE,
            tick,
            invulnerable,
            pose: String::new(),
        }
    }

    fn fire(seq: u32, enemy: EntityId, tick: Tick) -> CombatEvent {
        CombatEvent::Fire(Emission {
            seq,
            enemy,
            tick,
            origin: Vec2::ZERO,
            angle: Angle(0),
            pattern: PatternId("dot".to_owned()),
            speed_mul: 1.0,
        })
    }

    fn told(events: &[CombatEvent]) -> Timeline {
        let mut timeline = Timeline::default();
        for event in events {
            timeline.apply(event);
        }
        timeline
    }

    fn live(timeline: &Timeline, tick: Tick) -> Vec<u32> {
        let live = timeline.live_emissions(tick).iter();
        live.map(|e| e.seq).collect()
    }

    #[test]
    fn a_dash_is_even_and_ends_where_it_says() {
        let (a, b) = (vec2(1.0, 2.0), vec2(4.0, 6.0));
        let t = told(&[spawn(100, a), dash(110, 120, a, b)]);
        for (tick, at) in [
            (99.9, None),
            (100.0, Some(a)),
            (110.0, Some(a)),
            (115.0, Some(vec2(2.5, 4.0))),
            (117.5, Some(vec2(3.25, 5.0))),
            (120.0, Some(b)),
            (500.0, Some(b)),
        ] {
            assert_eq!(t.pos(MOUSE, tick), at, "at {tick}");
        }
        assert_eq!(t.pos(EntityId(901), 115.0), None);
    }

    #[test]
    fn the_later_of_two_moves_wins_from_its_first_tick_on() {
        let (a, b, c) = (Vec2::ZERO, vec2(10.0, 0.0), vec2(4.0, 3.0));
        let on_the_way = vec2(4.0, 0.0);
        let t = told(&[
            spawn(100, a),
            dash(100, 200, a, b),
            dash(140, 143, on_the_way, c),
        ]);
        assert_eq!(t.pos(MOUSE, 120.0), Some(vec2(2.0, 0.0)));
        assert_eq!(t.pos(MOUSE, 140.0), Some(on_the_way));
        assert_eq!(t.pos(MOUSE, 143.0), Some(c));
        // Not back to the first.
        assert_eq!(t.pos(MOUSE, 180.0), Some(c));
    }

    #[test]
    fn a_teleport_takes_no_time() {
        let (a, b) = (Vec2::ZERO, vec2(10.0, 0.0));
        let t = told(&[spawn(100, a), dash(140, 140, a, b)]);
        assert_eq!(t.pos(MOUSE, 139.9), Some(a));
        assert_eq!(t.pos(MOUSE, 140.0), Some(b));
    }

    #[test]
    fn an_enemy_is_seen_with_its_pose_and_its_warning() {
        let pose = |tick, pose: &str| CombatEvent::State {
            enemy: MOUSE,
            tick,
            invulnerable: false,
            pose: pose.to_owned(),
        };
        let warn = |from_tick, to_tick| CombatEvent::Telegraph {
            enemy: MOUSE,
            from_tick,
            to_tick,
            pattern: PatternId("dot".to_owned()),
            angle: Angle(0),
        };
        let t = told(&[
            spawn(100, Vec2::ZERO),
            warn(110, 130),
            // Both are announced before the first begins.
            warn(140, 144),
            pose(130, "still"),
            pose(140, ""),
        ]);
        for (tick, expected) in [
            (99.9, None),
            (100.0, Some(("", None))),
            (109.9, Some(("", None))),
            (110.0, Some(("", Some(110)))),
            (129.9, Some(("", Some(110)))),
            (130.0, Some(("still", None))),
            (139.9, Some(("still", None))),
            (142.0, Some(("", Some(140)))),
            (144.0, Some(("", None))),
        ] {
            let warned = |seen: &Sighting| seen.warning.map(|warning| warning.from_tick);
            let seen = t.enemies(tick).map(|seen| (seen.pose, warned(&seen)));
            assert_eq!(seen.collect::<Vec<_>>(), Vec::from_iter(expected), "{tick}");
        }
    }

    /// Regression guard: with nobody left to shoot at, an enemy gives up the rest of a salvo. The
    /// warning of it went on and hid that of the next attack.
    #[test]
    fn the_warning_of_the_next_attack_replaces_that_of_a_salvo_cut_short() {
        let warn = |from_tick, to_tick| CombatEvent::Telegraph {
            enemy: MOUSE,
            from_tick,
            to_tick,
            pattern: PatternId("dot".to_owned()),
            angle: Angle(0),
        };
        let t = told(&[spawn(100, Vec2::ZERO), warn(110, 350), warn(200, 230)]);
        for (tick, expected) in [
            (199.9, Some(110)),
            (200.0, Some(200)),
            (229.9, Some(200)),
            // Nothing more will come of the first one.
            (230.0, None),
            (300.0, None),
        ] {
            let seen = t.enemies(tick).next().unwrap();
            let since = seen.warning.map(|warning| warning.from_tick);
            assert_eq!(since, expected, "{tick}");
        }
    }

    #[test]
    fn hits_take_health_until_the_enemy_is_gone() {
        let hit = |damage, tick| CombatEvent::EnemyHit {
            enemy: MOUSE,
            by: EntityId(1),
            damage,
            tick,
        };
        let hp = |t: &Timeline, tick| t.enemies(tick).map(|seen| (seen.hp, seen.max_hp)).next();
        // Someone who came later than the first hits.
        let hurt = CombatEvent::Spawn {
            enemy: MOUSE,
            def: EnemyDefId("mouse".to_owned()),
            tick: 100,
            pos: Vec2::ZERO,
            hp: 70,
            max_hp: 100,
        };
        let mut t = told(&[hurt]);
        assert_eq!(hp(&t, 150.0), Some((70, 100)));
        // A hit can count for a tick before that: it is news all the same.
        t.apply(&hit(30, 95));
        t.apply(&hit(15, 120));
        assert_eq!(hp(&t, 150.0), Some((25, 100)));
        t.apply(&hit(25, 151));
        t.apply(&CombatEvent::EnemyDied {
            enemy: MOUSE,
            tick: 151,
        });
        assert_eq!(hp(&t, 150.0), Some((0, 100)));
        assert_eq!(hp(&t, 151.0), None);
    }

    #[test]
    fn invulnerable_from_one_state_to_the_next() {
        let t = told(&[
            spawn(100, Vec2::ZERO),
            state(110, true),
            state(120, false),
            // Of two on the same tick, the second counts.
            state(130, true),
            state(130, false),
        ]);
        let safe = (95..140).filter(|&tick| t.invulnerable(MOUSE, tick));
        assert_eq!(safe.collect::<Vec<_>>(), (110..120).collect::<Vec<_>>());
        assert!(!t.invulnerable(EntityId(901), 115));
    }

    #[test]
    fn death_takes_the_enemy_and_all_its_bullets() {
        let other = EntityId(901);
        let died = CombatEvent::EnemyDied {
            enemy: MOUSE,
            tick: 150,
        };
        let mut t = told(&[
            spawn(100, Vec2::ZERO),
            fire(2, MOUSE, 120),
            fire(3, other, 130),
            fire(4, MOUSE, 155),
        ]);
        assert_eq!(live(&t, 149), [2, 3]);
        t.apply(&died);
        assert_eq!(t.pos(MOUSE, 149.9), Some(Vec2::ZERO));
        assert_eq!(t.pos(MOUSE, 150.0), None);
        // On the ticks before its death, too: a late input must not meet them.
        assert_eq!((live(&t, 149), live(&t, 155)), (vec![3], vec![3]));
    }

    #[test]
    fn live_emissions_have_left_and_are_not_too_old() {
        let t = told(&[
            fire(1, MOUSE, 1000),
            fire(2, MOUSE, 1300),
            fire(3, MOUSE, 1500),
        ]);
        for (tick, expected) in [
            (999, vec![]),
            (1000, vec![1]),
            (1400, vec![1, 2]),
            (1000 + EVENTS_KEPT, vec![1, 2, 3]),
            (1001 + EVENTS_KEPT, vec![2, 3]),
            (1501 + EVENTS_KEPT, vec![]),
        ] {
            assert_eq!(live(&t, tick), expected, "on {tick}");
        }
    }

    #[test]
    fn what_is_over_for_longer_than_events_are_kept_is_forgotten() {
        let (a, b, c) = (Vec2::ZERO, vec2(1.0, 0.0), vec2(2.0, 0.0));
        let died = CombatEvent::EnemyDied {
            enemy: EntityId(901),
            tick: 1000,
        };
        let mut t = told(&[
            spawn(900, a),
            dash(950, 960, a, b),
            state(950, true),
            fire(4, MOUSE, 1000),
        ]);
        t.apply(&CombatEvent::Spawn {
            enemy: EntityId(901),
            def: EnemyDefId("mouse".to_owned()),
            tick: 900,
            pos: a,
            hp: 1,
            max_hp: 1,
        });
        t.apply(&died);
        let old = |t: &Timeline| {
            (
                t.pos(MOUSE, 940.0),
                t.pos(EntityId(901), 940.0),
                live(t, 1000),
            )
        };
        t.apply(&dash(1000 + EVENTS_KEPT, 1000 + EVENTS_KEPT, b, c));
        assert_eq!(old(&t), (None, Some(a), vec![4]));
        t.apply(&dash(1001 + EVENTS_KEPT, 1001 + EVENTS_KEPT, c, a));
        assert_eq!(old(&t), (None, None, vec![]));
        // What still holds is not over, however long ago it began.
        assert_eq!(t.pos(MOUSE, 1500.0), Some(b));
        assert!(t.invulnerable(MOUSE, 1500));
    }
}
