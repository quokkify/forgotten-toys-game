//! The character's stay in a world, from one `Enter` to the next: ties the clock, the prediction
//! and everything else that is shown together.

use std::mem;

use glam::Vec2;
use protocol::{MAX_FRAMES, Snapshot};
use sim::arena::ArenaPhase;
use sim::bullets::bullet_pos;
use sim::character::Character;
use sim::defs::{Action, Bundle, Content, EnemyDefId};
use sim::loot::Bag;
use sim::map::Map;
use sim::math::{Angle, secs};
use sim::player::{Hit, InputFrame, PlayerShot, PlayerState, shot_def, shot_pos};
use sim::timeline::{Sighting, Timeline, Warning};
use sim::world::{CombatEvent, WorldKind};
use sim::{EntityId, Tick};

use crate::Intent;
use crate::clock::{Clock, MAX_BREAK};
use crate::fired::Fired;
use crate::numbers::Numbers;
use crate::others::Others;
use crate::predict::Prediction;
use crate::view::{BulletView, EnemyView, MeView, ViewState};

/// The most ticks one frame makes up for. After a longer hitch, the older ones are skipped.
const MAX_CATCH_UP: Tick = 6;
const _: () = assert!(MAX_CATCH_UP as usize <= MAX_FRAMES);
/// How many seconds a correction by the server takes on the screen.
const FADE: f64 = 0.1;
/// Seconds without a snapshot that make a bad link.
const MAX_SILENCE: f64 = 0.25;

pub(crate) struct Stay {
    world: WorldKind,
    /// A key of `Bundle::maps`.
    map: String,
    /// As it is on disk. What it wears in the world is in the prediction.
    character: Character,
    loot: Vec<Bag>,
    clock: Clock,
    prediction: Prediction,
    /// The enemies and their bullets.
    timeline: Timeline,
    phase: ArenaPhase,
    lap: u32,
    numbers: Numbers,
    /// Of all players. The own ones come from the first prediction of their tick: neither the server
    /// nor a replay adds them again, unless they were guessed with other gear or stats.
    shots: Vec<PlayerShot>,
    /// Who is shown shooting.
    fired: Fired,
    others: Others,
    /// The number of the last event that has come.
    seen_event: u32,
    /// The last one that the client knows all about. Inputs carry it, and what comes after it cannot
    /// hurt the player yet.
    confirmed_event: u32,
    /// The last tick of the player that is over on the server, as far as the client has heard.
    settled: Tick,
    /// The last tick that is over for the client: its input is sent, or never will be.
    last_tick: Tick,
    /// How far the character is still drawn from where it is, and since when that fades.
    offset: (Vec2, f64),
    heard_at: f64,
    /// Hits of this player on enemies that the next frame will tell of.
    dealt: usize,
    /// Bags of loot that the next frame will tell of.
    bags: usize,
    /// The attacks that are on their way and have been told of: by whom, and since when.
    warned: Vec<(EntityId, Tick)>,
    /// From the last snapshot.
    slack: i16,
    confirmed: Option<(Tick, Vec2)>,
}

/// What is new since the frame before the last one: what the last one has predicted, every tick once,
/// and what the server has told.
#[derive(Default)]
pub(crate) struct News {
    pub hits: Vec<(Tick, Hit)>,
    pub shots: Vec<PlayerShot>,
    /// Only the server knows of these.
    pub dealt: usize,
    pub bags: usize,
    pub warnings: usize,
    pub teas: usize,
    pub hurt: bool,
    pub died: bool,
}

impl News {
    pub fn clear(&mut self) {
        self.hits.clear();
        self.shots.clear();
        self.dealt = 0;
        self.bags = 0;
        self.warnings = 0;
        self.teas = 0;
        self.hurt = false;
        self.died = false;
    }
}

/// How near the first shot of an attack may be, as in `progress`, when the player is told that it
/// reaches them.
const LAST_CALL: f32 = 0.5;

/// What `ServerMsg::Enter` tells.
pub(crate) struct Entry {
    pub world: WorldKind,
    pub map: String,
    pub tick: Tick,
    pub you: EntityId,
    pub state: PlayerState,
    pub character: Character,
    pub events: Vec<CombatEvent>,
    pub seen_event: u32,
}

impl Stay {
    /// `trip` is how many seconds a message takes to the server and back.
    pub fn new(now: f64, entry: Entry, trip: f64) -> Self {
        let gear = entry.character.gear.clone();
        let safe = entry.world == WorldKind::Town;
        let clock = Clock::new(now, entry.tick, trip);
        let mut stay = Self {
            world: entry.world,
            map: entry.map,
            character: entry.character,
            loot: Vec::new(),
            settled: entry.state.tick,
            last_tick: clock.tick() as Tick,
            clock,
            prediction: Prediction::new(entry.you, gear, safe, entry.state),
            timeline: Timeline::default(),
            phase: ArenaPhase::Empty,
            lap: 0,
            numbers: Numbers::default(),
            shots: Vec::new(),
            fired: Fired::default(),
            others: Others::default(),
            seen_event: entry.seen_event,
            confirmed_event: entry.seen_event,
            offset: (Vec2::ZERO, now),
            heard_at: now,
            dealt: 0,
            bags: 0,
            warned: Vec::new(),
            slack: 0,
            confirmed: None,
        };
        for event in entry.events {
            stay.hear_event(now, event, false);
        }
        // These go on already, and a newcomer would hear all of them at once.
        let underway = stay.underway();
        stay.warned = underway
            .map(|(enemy, warning)| (enemy.id, warning.from_tick))
            .collect();
        stay
    }

    pub fn you(&self) -> EntityId {
        self.prediction.you
    }

    pub fn confirmed(&self) -> Option<(Tick, Vec2)> {
        self.confirmed
    }

    pub fn map<'a>(&self, bundle: &'a Bundle) -> Option<&'a Map> {
        bundle.maps.get(&self.map)
    }

    pub fn map_name(&self) -> &str {
        &self.map
    }

    pub fn character(&self) -> &Character {
        &self.character
    }

    /// The client has the content for everything it has heard of, and has predicted with it.
    pub fn confirm_events(&mut self) {
        self.confirmed_event = self.seen_event;
    }

    /// Whether nothing hurts the player, although this may not be the town.
    #[cfg(feature = "dev")]
    pub fn set_safe(&mut self, safe: bool) {
        self.prediction.safe = safe || self.world == WorldKind::Town;
    }

    pub fn hear_character(&mut self, character: Character) {
        self.character = character;
    }

    pub fn hear_loot(&mut self, loot: Vec<Bag>) {
        // What somebody has put down has an end. The loot of whoever goes is gone at once, so nobody
        // finds any when they come.
        let fallen = loot
            .iter()
            .filter(|bag| bag.until.is_none() && !self.loot.iter().any(|known| known.id == bag.id));
        self.bags += fallen.count();
        self.loot = loot;
    }

    /// Returns the level that the player has reached, if the snapshot tells of a new one.
    pub fn hear(&mut self, now: f64, snapshot: Snapshot, trip: f64, bundle: &Bundle) -> Option<u8> {
        self.clock.advance(now);
        if self.is_silent(now) {
            self.clock.excuse_late();
        }
        self.heard_at = now;
        self.slack = snapshot.slack;
        self.confirmed = Some((snapshot.me.tick, snapshot.me.pos));
        self.clock.hear_time(snapshot.tick, trip);
        self.clock
            .hear_slack(snapshot.slack, snapshot.tick, snapshot.me.tick);
        self.others.advance(now);
        self.others.hear(snapshot.tick, snapshot.others);
        let old = &self.prediction.state.stats;
        let guessed_wrong = snapshot.gear.is_some() || snapshot.me.stats != *old;
        // Someone who is moved has not fired from where the client has guessed either.
        #[cfg(feature = "dev")]
        let guessed_wrong =
            guessed_wrong || snapshot.me.resumed_event != self.prediction.state.resumed_event;
        if guessed_wrong {
            self.take_back_shots(&snapshot.events);
        }
        if let Some(gear) = snapshot.gear {
            self.prediction.gear = gear;
        }
        self.settled = snapshot.me.tick;
        let mut leveled = None;
        for (number, event) in snapshot.events {
            self.seen_event = number;
            // Not so in `new`: what is told there is over.
            if matches!(event, CombatEvent::EnemyHit { by, .. } if by == self.you()) {
                self.dealt += 1;
            }
            if let CombatEvent::LevelUp { who, level, .. } = event
                && who == self.you()
            {
                leveled = Some(level);
            }
            self.hear_event(now, event, true);
        }
        if let Some(map) = self.map(bundle) {
            let before = self.prediction.state.pos;
            let (timeline, content) = (&mut self.timeline, &bundle.content);
            let shots =
                self.prediction
                    .correct(snapshot.me, snapshot.frozen, timeline, map, content);
            if guessed_wrong {
                shots.iter().for_each(|shot| self.fired.note(shot));
                self.shots.extend(shots);
            }
            let after = self.prediction.state.pos;
            if after != before {
                self.offset = (before + self.offset_at(now) - after, now);
            }
        }
        leveled
    }

    /// The gear or the stats have changed on the server at some tick after `settled`. Those shots of
    /// the player that were guessed since then make way for what it has really fired.
    fn take_back_shots(&mut self, news: &[(u32, CombatEvent)]) {
        let (you, settled) = (self.you(), self.settled);
        self.shots
            .retain(|shot| shot.owner != you || shot.tick <= settled);
        let fired = news.iter().filter_map(|(_, event)| match event {
            CombatEvent::PlayerFired(shot) if shot.owner == you => Some(shot.clone()),
            _ => None,
        });
        for shot in fired {
            self.fired.note(&shot);
            self.shots.push(shot);
        }
    }

    /// `news` is what has only just happened, unlike what a newcomer is told.
    fn hear_event(&mut self, now: f64, event: CombatEvent, news: bool) {
        self.timeline.apply(&event);
        match event {
            CombatEvent::PlayerFired(shot) if shot.owner != self.you() => {
                // The shot is as old as its way here was long. Counted from its own tick, the
                // pose would be over before the next shot of a held button is heard.
                let heard = if news { self.clock.tick() as Tick } else { 0 };
                self.fired
                    .note_at(shot.owner, shot.tick.max(heard), shot.angle);
                self.shots.push(shot);
            }
            CombatEvent::EnemyHit {
                enemy, by, damage, ..
            } if by == self.you() => {
                let mut enemies = self.timeline.enemies(self.clock.tick());
                if let Some(hurt) = enemies.find(|seen| seen.id == enemy) {
                    self.numbers.add(now, Some(&hurt), damage);
                }
            }
            CombatEvent::Arena { phase, lap } => {
                self.phase = phase;
                self.lap = lap;
            }
            // What the rest means is in the timeline or in the state of this player.
            _ => {}
        }
    }

    /// The inputs for the ticks that have passed since the last frame. `news` gets what they do
    /// to the player, and what the player fires.
    pub fn frame(
        &mut self,
        now: f64,
        intent: &Intent,
        bundle: &Bundle,
        news: &mut News,
    ) -> Vec<InputFrame> {
        news.dealt = mem::take(&mut self.dealt);
        news.bags = mem::take(&mut self.bags);
        self.others.advance(now);
        self.clock.advance(now);
        if now - self.heard_at > MAX_BREAK {
            // Or the client would run away from a world that stands still.
            self.clock.stop();
        }
        let tick = self.clock.tick();
        self.numbers.follow(now, &self.timeline, tick);
        let Some(map) = self.map(bundle).filter(|_| self.clock.start()) else {
            return Vec::new();
        };
        let tick = self.clock.tick() as Tick;
        let first = (self.last_tick + 1).max((tick + 1).saturating_sub(MAX_CATCH_UP));
        self.last_tick = tick;
        let mut inputs = Vec::new();
        for tick in first..=tick {
            let input = InputFrame {
                tick,
                seen_event: self.confirmed_event,
                mv: intent.mv.map(Angle::from_radians),
                aim: Angle::from_radians(intent.aim),
                buttons: intent.buttons,
            };
            let (alive, cups) = (self.prediction.state.hp > 0.0, self.prediction.state.heals);
            let step = self
                .prediction
                .play(input, &self.timeline, map, &bundle.content);
            news.hurt |= alive && !step.hits.is_empty();
            news.teas += usize::from(cups.saturating_sub(self.prediction.state.heals));
            for hit in step.hits {
                self.numbers.add(now, None, hit.damage);
                news.hits.push((tick, hit));
            }
            news.shots.extend_from_slice(&step.shots);
            step.shots.iter().for_each(|shot| self.fired.note(shot));
            self.shots.extend(step.shots);
            inputs.push(input);
        }
        self.fired.forget(tick);
        self.shots.retain(|shot| {
            let def = shot_def(&shot.item, &bundle.content);
            def.is_some_and(|def| tick <= shot.tick + secs(def.life))
        });
        news.warnings = self.warn(&bundle.content);
        inputs
    }

    pub fn show(&self, now: f64, intent: &Intent, bundle: &Bundle, view: &mut ViewState) {
        let Some(map) = self.map(bundle) else {
            return;
        };
        let content = &bundle.content;
        let tick = self.clock.tick();
        let p = &self.prediction.state;
        // Drawn from the key that is down now, although its tick is not over: no press waits.
        let mv = intent.mv.map(Angle::from_radians);
        let part = tick.fract() as f32;
        view.world = self.world;
        view.tick = tick;
        view.slack = self.slack;
        view.me = MeView {
            class: self.character.class.clone(),
            pos: self.prediction.glimpse(part, mv, map, content) + self.offset_at(now),
            hp: p.hp,
            max_hp: p.stats.hp as f32,
            mp: p.mp,
            max_mp: p.stats.mp as f32,
            heals: p.heals,
            shooting: self.fired.aim(self.you(), tick),
        };
        view.phase = self.phase;
        view.lap = self.lap;
        view.enemies.clear();
        view.enemies.extend(self.enemies(tick));
        view.loot.clone_from(&self.loot);
        view.numbers.clear();
        view.numbers.extend(self.numbers.show(now, view.me.pos));
        self.others.show(&self.fired, tick, &mut view.others);
        // The names of the last frame are written over, so that not every bullet asks for memory.
        let mut old = std::mem::take(&mut view.bullets).into_iter();
        view.bullets.reserve(old.len());
        let mut show = |name: &String, pos, hostile, mine| {
            let mut sprite = old.next().map_or_else(String::new, |bullet| bullet.sprite);
            sprite.clone_from(name);
            view.bullets.push(BulletView {
                sprite,
                pos,
                hostile,
                mine,
            });
        };
        for shot in &self.shots {
            if let Some(def) = shot_def(&shot.item, content)
                && let Some(pos) = shot_pos(shot, def, tick)
            {
                show(&def.sprite, pos, false, shot.owner == self.you());
            }
        }
        for e in self.timeline.live_emissions(tick as Tick) {
            let Some(pattern) = content.patterns.get(&e.pattern) else {
                continue;
            };
            for index in 0..pattern.count {
                // A bullet that has hit the player is gone for it, though not for the others.
                if !p.taken.contains(&(e.seq, index))
                    && let Some(pos) = bullet_pos(e, pattern, index, tick)
                {
                    show(&pattern.sprite, pos, true, false);
                }
            }
        }
    }

    fn enemies(&self, tick: f64) -> impl Iterator<Item = EnemyView> {
        let phase = self.phase;
        let enemies = self.timeline.enemies(tick).enumerate();
        enemies.map(move |(i, enemy)| EnemyView {
            id: enemy.id,
            kind: enemy.def.clone(),
            pos: enemy.pos,
            pose: enemy.pose.to_owned(),
            hp: enemy.hp as f32 / enemy.max_hp as f32,
            boss: match phase {
                ArenaPhase::Fight { boss, .. } => enemy.id == boss,
                // It is there a little sooner than the news of the fight. Whoever it has summoned by
                // then has come after it.
                ArenaPhase::Countdown { .. } => i == 0,
                ArenaPhase::Empty | ArenaPhase::Loot { .. } => false,
            },
            warning: enemy.warning.is_some(),
        })
    }

    /// The attacks that are on their way now.
    fn underway(&self) -> impl Iterator<Item = (Sighting<'_>, &Warning)> {
        let enemies = self.timeline.enemies(self.clock.tick());
        enemies.filter_map(|enemy| Some((enemy, enemy.warning?)))
    }

    /// How many attacks the player has to be told of now. Forgets those that are over.
    fn warn(&mut self, content: &Content) -> usize {
        let (tick, me) = (self.clock.tick(), self.prediction.state.pos);
        let mut news = 0;
        let warned = self.underway().filter_map(|(enemy, warning)| {
            let attack = (enemy.id, warning.from_tick);
            if self.warned.contains(&attack) {
                return Some(attack);
            }
            let new = enemy.pos.distance(me) <= self.range(warning, content)
                && progress(warning, tick, enemy.def, content) <= LAST_CALL;
            news += usize::from(new);
            new.then_some(attack)
        });
        self.warned = warned.collect();
        news
    }

    /// How far from the enemy its shots can touch a player. Without the pattern there is no telling,
    /// and a warning too many does no harm.
    fn range(&self, warning: &Warning, content: &Content) -> f32 {
        let rules = &content.rules;
        let speed_mul = rules.arena.bullet_speed_mul(self.lap);
        let pattern = content.patterns.get(&warning.pattern);
        pattern.map_or(f32::INFINITY, |pattern| {
            pattern.speed * speed_mul * pattern.life + pattern.radius + rules.player.radius
        })
    }

    pub fn is_silent(&self, now: f64) -> bool {
        now - self.heard_at > MAX_SILENCE
    }

    fn offset_at(&self, now: f64) -> Vec2 {
        let (offset, since) = self.offset;
        offset * (1.0 - (now - since) / FADE).max(0.0) as f32
    }
}

/// How near the first shot is: 1 is when it comes. The message tells only of the last one, but the
/// content has the attack. Without it, the last one has to do.
fn progress(warning: &Warning, tick: f64, by: &EnemyDefId, content: &Content) -> f32 {
    let whole = warning.to_tick - warning.from_tick;
    let phases = content.enemies.get(by).into_iter();
    let actions = phases.flat_map(|def| def.phases.iter().flat_map(|phase| &phase.actions));
    let first = actions.filter_map(|action| match action {
        Action::Attack {
            telegraph,
            pattern,
            times,
            every,
            ..
        } if *pattern == warning.pattern => {
            let first = secs(*telegraph);
            let rest = secs(*every).saturating_mul(times.saturating_sub(1));
            (first.saturating_add(rest) == whole).then_some(first)
        }
        _ => None,
    });
    let first = first.min().unwrap_or(whole);
    let passed = tick - f64::from(warning.from_tick);
    (passed / f64::from(first)).min(1.0) as f32
}
