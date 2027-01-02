mod bags;
#[cfg(any(test, feature = "dev"))]
mod dev;
mod enemies;
mod log;
mod shots;

use std::collections::BTreeMap;
use std::mem;
use std::sync::Arc;

use glam::Vec2;
use rand::{RngExt, SeedableRng};
use rand_pcg::Pcg32;
use serde::{Deserialize, Serialize};

use bags::{Bags, Fallen};
#[cfg(any(test, feature = "dev"))]
pub use dev::{DevCommand, DevReject, Switches};
use log::EventLog;
pub use log::{ACK_LIMIT, CombatEvent, EVENTS_KEPT};
use shots::{Flight, Slain};

use crate::arena::{Arena, ArenaPhase, Cue, Stage};
use crate::character::{Character, CharacterId};
use crate::defs::{Content, EnemyDefId};
use crate::enemy::Enemy;
use crate::levels;
use crate::map::Map;
use crate::player::{Env, Hit, InputFrame, PlayerState, step_player};
use crate::seat::{Seat, Turn};
use crate::timeline::Timeline;
use crate::{EntityId, Tick};

/// How early everything an enemy does is announced.
pub const PLAN_AHEAD: Tick = 15;
/// How late an input may come and still count.
pub const FREEZE_AFTER: Tick = 6;
/// Ticks since the last input that counted that send a player to town.
pub const GONE_AFTER: Tick = 60;
/// Lost ticks within `GONE_WINDOW` that send a player to town.
pub const GONE_TOTAL: Tick = 120;
/// Shielded ticks within `GONE_WINDOW` that send a player to town. A short gap costs a tick or two,
/// but the shield after it lasts for a whole round trip.
pub const SHIELD_TOTAL: Tick = 360;
pub const GONE_WINDOW: Tick = 3600;
/// How far ahead of the world an input may be.
pub const MAX_LEAD: Tick = 30;
/// How long the first input after joining may take.
pub const JOIN_GRACE: Tick = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorldKind {
    Town,
    Arena,
    Attic,
}

impl WorldKind {
    /// The name of its map, a key of `Bundle::maps`.
    pub const fn map(self) -> &'static str {
        match self {
            Self::Town => "town",
            Self::Arena => "arena",
            Self::Attic => "attic",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinError {
    AlreadyHere,
    /// The id is one of an enemy.
    NotAPlayer,
    /// The character has left the arena while others stayed. It has to wait for the next lap, or
    /// until they are gone too.
    ArenaLocked,
    /// As many are in the attic as its rules allow.
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputReject {
    /// There is no such player in this world.
    NotHere,
    /// Not newer than the input before it.
    NotNext,
    TooFarAhead,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Death {
    pub id: EntityId,
    pub character: Character,
    pub killer: EnemyDefId,
    pub rounds: u32,
    pub level: u8,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StepOutput {
    /// Repeated on every step until the player is taken out with `leave`.
    pub to_town: Vec<EntityId>,
    pub deaths: Vec<Death>,
    /// Characters that have changed and need saving.
    pub dirty: Vec<EntityId>,
    /// Every hit on a player and the tick it counts for.
    pub hits: Vec<(EntityId, Tick, Hit)>,
    /// Every tick that a player has lost to the connection. Those before its first input that
    /// counts are not here.
    pub lost: Vec<(EntityId, Tick)>,
}

pub struct World {
    kind: WorldKind,
    map: Arc<Map>,
    content: Arc<Content>,
    random: Pcg32,
    tick: Tick,
    players: BTreeMap<EntityId, Seat>,
    /// The living, and those who are about to appear.
    enemies: BTreeMap<EntityId, Enemy>,
    /// How many there have been.
    spawned: u32,
    /// The bullets of the players.
    flights: Vec<Flight>,
    /// With every emission whose bullets can still meet an input, however late.
    timeline: Timeline,
    /// What kind of enemy fired each emission of `timeline`, by its number.
    shooters: BTreeMap<u32, EnemyDefId>,
    log: EventLog,
    /// The beaten of this step, until their loot is handed out.
    fallen: Vec<Fallen>,
    /// The beaten of this step, until their experience is handed out.
    slain: Vec<Slain>,
    /// Those who have gained experience, until `StepOutput::dirty` tells of it.
    learned: Vec<EntityId>,
    bags: Bags,
    /// The number of the next one.
    next_bag: u32,
    /// `None` everywhere else.
    arena: Option<Arena>,
}

impl World {
    pub fn new(kind: WorldKind, map: Arc<Map>, content: Arc<Content>, seed: u64) -> World {
        World {
            kind,
            map,
            content,
            random: Pcg32::seed_from_u64(seed),
            tick: 0,
            players: BTreeMap::new(),
            enemies: BTreeMap::new(),
            spawned: 0,
            flights: Vec::new(),
            timeline: Timeline::default(),
            shooters: BTreeMap::new(),
            log: EventLog::default(),
            fallen: Vec::new(),
            slain: Vec::new(),
            learned: Vec::new(),
            bags: Bags::default(),
            next_bag: 0,
            arena: (kind == WorldKind::Arena).then(Arena::default),
        }
    }

    pub fn join(&mut self, id: EntityId, mut c: Character) -> Result<(), JoinError> {
        if id.is_enemy() {
            return Err(JoinError::NotAPlayer);
        }
        if self.players.contains_key(&id) {
            return Err(JoinError::AlreadyHere);
        }
        if self.refuses(c.id) {
            return Err(JoinError::ArenaLocked);
        }
        if self.is_full() {
            return Err(JoinError::Full);
        }
        // A save may be older than the rules.
        levels::mend(&mut c, &self.content.rules.levels);
        let at = self.way_in();
        let state = PlayerState::enter(&c, &self.content, at, self.tick);
        self.players.insert(id, Seat::new(state, c));
        Ok(())
    }

    /// Whether `join` would refuse this character with `JoinError::ArenaLocked`. That cannot become
    /// true while the character is somewhere else.
    pub fn refuses(&self, character: CharacterId) -> bool {
        let arena = self.arena.as_ref();
        arena.is_some_and(|arena| arena.refuses(character))
    }

    /// Whether `join` would refuse everyone with `JoinError::Full`. Someone else may come or go before
    /// the next one joins.
    pub fn is_full(&self) -> bool {
        let most = usize::from(self.content.rules.attic.players);
        self.kind == WorldKind::Attic && self.players.len() >= most
    }

    /// Where the next one appears: at the entrance with the fewest players, each of whom counts at the
    /// one it is nearest to. If there are several of those, chance decides.
    fn way_in(&mut self) -> Vec2 {
        let entrances = &self.map.entrances;
        let mut guests = vec![0; entrances.len()];
        for (_, seat) in self.present() {
            let far = |i: &usize| seat.state.pos.distance_squared(entrances[*i]);
            let nearest = (0..entrances.len()).min_by(|a, b| far(a).total_cmp(&far(b)));
            if let Some(nearest) = nearest {
                guests[nearest] += 1;
            }
        }
        let fewest = guests.iter().min();
        let calm = entrances.iter().zip(&guests);
        let calm = calm.filter(|(_, guests)| Some(*guests) == fewest);
        let calm: Vec<Vec2> = calm.map(|(at, _)| *at).collect();
        match calm[..] {
            [] => self.map.spawn,
            [only] => only,
            _ => calm[self.random.random_range(0..calm.len())],
        }
    }

    /// Lets those in again who have left others in the arena. Not for the game: there is a fight that
    /// is never over, the one of a measurement.
    pub fn unlock(&mut self) {
        if let Some(arena) = &mut self.arena {
            arena.unlock();
        }
    }

    /// Takes the player out at once, whatever inputs are still waiting.
    pub fn leave(&mut self, id: EntityId) -> Option<Character> {
        let seat = self.players.remove(&id)?;
        self.clear_loot_of(seat.character.id);
        if let Some(arena) = self.arena.as_mut().filter(|_| seat.has_played()) {
            arena.escape(seat.character.id);
        }
        self.close_if_empty();
        Some(seat.character)
    }

    /// Those who are really there, and not on their way back to the town.
    fn present(&self) -> impl Iterator<Item = (EntityId, &Seat)> {
        let players = self.players.iter().map(|(&id, seat)| (id, seat));
        players.filter(|(_, seat)| !seat.is_gone())
    }

    /// The end of a run: the arena begins anew as soon as nobody is there.
    fn close_if_empty(&mut self) {
        let empty = self.present().next().is_none();
        let arena = self.arena.as_mut();
        let Some(arena) = arena.filter(|arena| empty && arena.is_open()) else {
            return;
        };
        let boss = arena.close();
        let event = arena.event();
        if let Some(boss) = boss {
            self.kill(boss, self.tick);
        }
        self.announce(event);
    }

    /// An input that came too late to count is dropped without an error.
    pub fn push_input(&mut self, id: EntityId, f: InputFrame) -> Result<(), InputReject> {
        let seat = self.players.get_mut(&id).ok_or(InputReject::NotHere)?;
        seat.push(f, self.tick, self.log.last)
    }

    pub fn step(&mut self) -> StepOutput {
        self.tick += 1;
        self.log.forget_before(self.tick);
        self.clear_dropped();
        // The slowest clock of a player is `FREEZE_AFTER` behind the world's.
        let now = self.tick;
        self.retain_emissions(|last| now <= last + FREEZE_AFTER);

        let mut out = StepOutput::default();
        let there: Vec<_> = self.present().map(|(id, _)| id).collect();
        // Every clock gets at least this far now. Later ticks are judged as the players reach them,
        // or it would matter how late their inputs come.
        self.fly_shots(now.saturating_sub(FREEZE_AFTER));
        self.step_players(&mut out);
        self.hand_out();
        self.hand_out_xp();
        self.step_arena(&there, &mut out);
        self.plan_enemies();
        self.report_learned(&mut out);
        out
    }

    /// Shows the arena what has become of the players and the enemies, and does what it asks for.
    /// `there` are the players from the beginning of this step.
    fn step_arena(&mut self, there: &[EntityId], out: &mut StepOutput) {
        let players: Vec<_> = self.present().map(|(_, seat)| seat.state.pos).collect();
        let stage = Stage {
            now: self.tick,
            map: &self.map,
            content: &self.content,
            players: &players,
            enemies: &self.enemies,
        };
        let arena = self.arena.as_mut();
        let cues = arena.map(|arena| arena.step(&stage, &mut self.random));
        for cue in cues.into_iter().flatten() {
            match cue {
                Cue::CountRound => self.count_round(there, out),
                Cue::Announce(event) => {
                    // The time to gather is over.
                    if let CombatEvent::Arena {
                        phase: ArenaPhase::Countdown { .. },
                        ..
                    } = event
                    {
                        self.clear_loot();
                    }
                    self.announce(event);
                }
                Cue::Boss {
                    def,
                    at,
                    hp_mul,
                    speed_mul,
                } => {
                    let boss = self.spawn(&def, at, hp_mul, speed_mul);
                    if let Some(arena) = &mut self.arena {
                        arena.boss = boss;
                    }
                }
            }
        }
        self.close_if_empty();
    }

    /// Everyone who was `there` when this step began has got through a round, unless it has died. The
    /// link may have taken someone away on this very step.
    fn count_round(&mut self, there: &[EntityId], out: &mut StepOutput) {
        let seats = self.players.iter_mut();
        for (&id, seat) in seats.filter(|(id, _)| there.contains(id)) {
            seat.character.rounds_cleared += 1;
            if !out.dirty.contains(&id) {
                out.dirty.push(id);
            }
        }
    }

    /// Gives one player experience as it is, without the limit of a kill. A new level fills health
    /// and mana.
    fn reward(&mut self, id: EntityId, xp: u32, tick: Tick) {
        let Some(seat) = self.players.get_mut(&id).filter(|_| xp > 0) else {
            return;
        };
        self.learned.push(id);
        let gained = levels::gain(&mut seat.character, xp, &self.content, &mut self.random);
        let Some(level) = gained else {
            return;
        };
        seat.refresh(&self.content);
        seat.state.hp = seat.state.stats.hp as f32;
        seat.state.mp = seat.state.stats.mp as f32;
        self.announce(CombatEvent::LevelUp {
            who: id,
            level,
            tick,
        });
    }

    /// Those who have left the world by now were saved as they went.
    fn report_learned(&mut self, out: &mut StepOutput) {
        for id in mem::take(&mut self.learned) {
            if self.players.contains_key(&id) && !out.dirty.contains(&id) {
                out.dirty.push(id);
            }
        }
    }

    fn announce(&mut self, event: CombatEvent) {
        self.timeline.apply(&event);
        self.log.push(self.tick, event);
    }

    /// In ascending order of ids.
    fn step_players(&mut self, out: &mut StepOutput) {
        // Out of the world for as long as it changes with each of them.
        let mut players = mem::take(&mut self.players);
        players.retain(|&id, seat| self.step_seat(id, seat, out));
        self.players = players;
    }

    /// Every tick of the player's clock that is due. `false` if it has died.
    fn step_seat(&mut self, id: EntityId, seat: &mut Seat, out: &mut StepOutput) -> bool {
        let heals = seat.character.heals;
        while let Some(turn) = seat.next_turn(self.tick) {
            match turn {
                Turn::Input(input) if !self.log.overdue(input.seen_event, input.tick) => {
                    if !self.play(id, seat, &input, out) {
                        self.clear_loot_of(seat.character.id);
                        return false;
                    }
                }
                Turn::Input(_) | Turn::Lost => {
                    if seat.lose_tick() {
                        out.lost.push((id, seat.state.tick));
                    }
                }
            }
            // At once, so that no input after this tick can still get the player killed.
            if self.kind != WorldKind::Town && seat.lost_too_much() {
                seat.give_up();
            }
        }
        if self.kind != WorldKind::Town && seat.silent_too_long(self.tick) {
            seat.give_up();
        }
        if seat.is_gone() {
            self.clear_loot_of(seat.character.id);
            out.to_town.push(id);
        }
        if seat.character.heals != heals {
            out.dirty.push(id);
        }
        true
    }

    /// A tick with an input that counts. `false` if the player has died of it.
    fn play(
        &mut self,
        id: EntityId,
        seat: &mut Seat,
        input: &InputFrame,
        out: &mut StepOutput,
    ) -> bool {
        // The shots come first: a boss that they kill cannot hurt anyone on the same tick.
        self.fly_shots(input.tick);
        if seat.diverged {
            let (player, tick) = (id, input.tick);
            self.announce(CombatEvent::Resumed { player, tick });
            seat.state.resumed_event = self.log.last;
        }
        let safe = self.kind == WorldKind::Town;
        #[cfg(any(test, feature = "test-hooks", feature = "dev"))]
        let safe = safe || seat.protected;
        let env = Env {
            owner: id,
            map: &self.map,
            content: &self.content,
            emissions: self.timeline.live_emissions(input.tick),
            safe,
        };
        let before = seat.state.pos;
        let step = step_player(&mut seat.state, &seat.character.gear, input, &env);
        seat.velocity = seat.state.pos - before;
        seat.played(input);
        for shot in step.shots {
            self.launch(shot, seat.state.stats.atk);
        }
        seat.character.heals = seat.state.heals;
        let hits = step.hits.iter().map(|&hit| (id, input.tick, hit));
        out.hits.extend(hits);
        // Hits of one tick are simultaneous, so the heaviest gets the blame.
        let worst = step.hits.iter().max_by_key(|hit| hit.damage);
        let Some(hit) = worst.filter(|_| seat.state.hp <= 0.0) else {
            return true;
        };
        out.deaths.push(Death {
            id,
            character: seat.character.clone(),
            killer: self.shooters[&hit.emission].clone(),
            rounds: seat.character.rounds_cleared,
            level: seat.character.level,
        });
        false
    }

    pub fn kind(&self) -> WorldKind {
        self.kind
    }

    pub fn map(&self) -> &Arc<Map> {
        &self.map
    }

    pub fn content(&self) -> &Arc<Content> {
        &self.content
    }

    /// In ascending order of ids.
    pub fn players(&self) -> impl Iterator<Item = (EntityId, &PlayerState, &Character)> {
        let players = self.players.iter();
        players.map(|(&id, seat)| (id, &seat.state, &seat.character))
    }

    pub fn player(&self, id: EntityId) -> Option<&PlayerState> {
        self.players.get(&id).map(|seat| &seat.state)
    }

    pub fn character(&self, id: EntityId) -> Option<&Character> {
        self.players.get(&id).map(|seat| &seat.character)
    }

    /// Whether the player's last tick was lost to the connection, or none has been played yet.
    pub fn frozen(&self, id: EntityId) -> bool {
        self.players.get(&id).is_some_and(Seat::frozen)
    }

    /// From now on, nothing hurts this player.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn protect(&mut self, id: EntityId) {
        if let Some(seat) = self.players.get_mut(&id) {
            seat.protected = true;
        }
    }

    /// The last tick that has been stepped.
    pub fn tick(&self) -> Tick {
        self.tick
    }

    /// Replaces the rules and the map of a running world. Everyone stays where they are, unless
    /// there is a wall now. An enemy that is not in the content any more dies. Clients have to be sent
    /// the new content before the next events.
    pub fn set_content(&mut self, map: Arc<Map>, content: Arc<Content>) {
        // A longer life must not bring back what clients have forgotten. Inputs that are still late
        // do not need it either: nothing hurts before the client knows the new content.
        let now = self.tick;
        self.retain_emissions(|last| now < last);
        for seat in self.players.values_mut() {
            seat.diverged = true;
            seat.refresh(&content);
            let p = &mut seat.state;
            if map.blocked(p.pos, content.rules.player.radius) {
                p.pos = map.spawn;
            }
        }
        for enemy in self.enemies.values_mut() {
            enemy.start_over();
        }
        self.map = map;
        self.content = content;
        let known = &self.content.enemies;
        let unknown = self
            .enemies
            .values()
            .filter(|e| !known.contains_key(&e.def));
        for id in unknown.map(|e| e.id).collect::<Vec<_>>() {
            self.kill(id, now);
        }
        let corrected = self.arena.as_mut().and_then(|arena| {
            let changed = arena.set_content(&self.content, &self.enemies);
            changed.then(|| arena.event())
        });
        if let Some(event) = corrected {
            self.announce(event);
        }
    }
}

#[cfg(test)]
mod tests;
