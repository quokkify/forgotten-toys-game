//! A world and the thread it lives on. The thread waits for nothing but the clock: commands come
//! and answers go through queues that never block it.

use std::collections::BTreeMap;
use std::io;
use std::mem;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use protocol::bench::ServerReport;
use protocol::{Feed, Notice, Refusal, ServerMsg};
#[cfg(feature = "test-hooks")]
use sim::bullets::Emission;
use sim::character::{Character, CharacterId};
#[cfg(feature = "test-hooks")]
use sim::defs::EnemyDefId;
use sim::inventory::InvAction;
use sim::loot::BagId;
use sim::player::InputFrame;
#[cfg(feature = "dev")]
use sim::world::DevCommand;
use sim::world::{Death, JoinError, World, WorldKind};
use sim::{EntityId, TICK_RATE, Tick};
use tokio::sync::OwnedSemaphorePermit;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;

use crate::bench::Ticks;
use crate::session::Outgoing;
use crate::{LiveContent, Stop, StopReason};

const SNAPSHOT_EVERY: Tick = 2;
/// How far outside the portal a player may stand to enter it.
const PORTAL_REACH: f32 = 0.5;
/// A world that is further behind than this skips the time instead of catching up.
const MAX_LAG: Duration = Duration::from_millis(250);
/// How often a world may say that it has skipped time. On a machine that is never fast enough, it
/// would fill the log.
const TOLD_EVERY: Duration = Duration::from_secs(10);
/// For a killer that the content does not know.
const NAMELESS: &str = "Босс";

pub(crate) enum Command {
    Join {
        id: EntityId,
        character: Box<Character>,
        link: Link,
    },
    Leave(EntityId),
    EnterPortal(EntityId, Closed),
    /// Something that the player is to read in the world that it has joined.
    Tell(EntityId, Notice),
    /// Asks whether the character would be refused, because it has left others in the arena.
    Refuses(CharacterId, oneshot::Sender<bool>),
    /// Asks whether the attic has no room for one more.
    IsFull(oneshot::Sender<bool>),
    Inputs(EntityId, Vec<InputFrame>),
    /// The place is one of the few that a player has for this. It is free again when what comes of
    /// the action is on disk.
    Inv(EntityId, InvAction, OwnedSemaphorePermit),
    /// What `WorldEvent::Changed` has told of as `dropped`: that change is on disk.
    Settled(BagId, u64),
    /// What the developer panel asks for. The place is as in `Inv`, and a switch needs none.
    #[cfg(feature = "dev")]
    Dev(EntityId, DevCommand, Option<OwnedSemaphorePermit>),
    /// Everyone who has left others here may come back, not only whoever asks for a boss.
    #[cfg(feature = "dev")]
    Unlock,
    SetContent(Arc<LiveContent>),
    Stop,
    /// From now on, the world is that of a measurement: it keeps in mind how long its ticks take, and
    /// whoever leaves may come back at once.
    Measure,
    /// Asks for that. There is no answer before the first tick that was counted.
    TellTicks(oneshot::Sender<ServerReport>),
    #[cfg(feature = "test-hooks")]
    Inject(Emission, EnemyDefId),
    /// From now on, nothing hurts this player.
    #[cfg(feature = "test-hooks")]
    Protect(EntityId),
}

/// The doors that the town does not open to a character, as the worlds behind them have said.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Closed {
    /// The arena would send the character back.
    pub rug: bool,
    /// There is no room in the attic.
    pub attic: bool,
}

/// The way from a world back to the connection of a player. It is dropped with the player, so
/// a closed `events` without a last word means that the world is gone.
pub(crate) struct Link {
    pub client: Outgoing,
    /// Unbounded, but a player causes at most a few events per potion or stay, and has only a few
    /// places for its actions with things.
    pub events: UnboundedSender<WorldEvent>,
}

/// A stay in a world ends with exactly one `Left` or `Died`, and nothing follows it. Instead of a stay,
/// there may be a single `Full`.
pub(crate) enum WorldEvent {
    /// The character needs saving.
    Changed {
        character: Character,
        /// Of the command that has changed it, if it was one.
        place: Option<OwnedSemaphorePermit>,
        /// What it has put down for everyone. This world has to hear `Settled` when the character is
        /// saved, and nobody else sees the thing before that.
        dropped: Option<(BagId, u64)>,
    },
    /// `to` is where the world sends the character, if the connection has no other plans for it.
    Left { character: Character, to: WorldKind },
    /// There is no room. The character is as it came, and has not been in this world.
    Full { character: Character },
    Died {
        death: Death,
        /// The name of the killer. By the time of the report, new content may have lost it.
        killer: String,
    },
}

/// A command and, if a client is behind it, one of the places its commands may take in the queue.
pub(crate) type Queued = (Command, Option<OwnedSemaphorePermit>);

#[derive(Clone)]
pub(crate) struct WorldHandle(UnboundedSender<Queued>);

impl WorldHandle {
    /// Of a world that does nothing: what it is told can be read.
    #[cfg(test)]
    pub fn still() -> (Self, UnboundedReceiver<Queued>) {
        let (sender, commands) = unbounded_channel();
        (Self(sender), commands)
    }

    /// For the server's own commands, of which there are only a few at a time.
    pub fn send(&self, command: Command) {
        // A world that is gone has dropped its links, and that is how its players learn of it.
        let _ = self.0.send((command, None));
    }

    /// For what a client may ask for as often as it likes: `place` is taken until the world has
    /// dealt with the command.
    pub fn send_for_client(&self, command: Command, place: OwnedSemaphorePermit) {
        let _ = self.0.send((command, Some(place)));
    }
}

pub(crate) fn spawn(
    kind: WorldKind,
    content: &Arc<LiveContent>,
    stop: Stop,
) -> io::Result<(WorldHandle, JoinHandle<()>)> {
    let (sender, mut commands) = unbounded_channel();
    let mut host = Host::new(kind, content);
    let name = LiveContent::map_name(kind);
    let thread = thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            if catch_unwind(AssertUnwindSafe(|| host.run(&mut commands))).is_err() {
                stop.request(StopReason::Crashed(format!("the {name} thread panicked")));
            }
        })?;
    Ok((WorldHandle(sender), thread))
}

/// Tells how many ticks are due. The schedule is absolute, so late wake-ups do not add up.
struct Pacer {
    epoch: Instant,
    /// Ticks handed out since `epoch`.
    done: u64,
    /// The pauses that were skipped and that the log does not know of yet.
    skipped: Vec<Duration>,
    /// When the log may be told of them.
    tell_at: Instant,
}

impl Pacer {
    fn new(now: Instant) -> Self {
        Self {
            epoch: now,
            done: 0,
            skipped: Vec::new(),
            tell_at: now,
        }
    }

    /// When the next tick is due.
    fn next(&self) -> Instant {
        // Rounded up: at this very moment the tick must already count as due.
        let nanos = ((self.done + 1) * 1_000_000_000).div_ceil(u64::from(TICK_RATE));
        self.epoch + Duration::from_nanos(nanos)
    }

    fn due(&mut self, now: Instant) -> u32 {
        let lag = now.saturating_duration_since(self.next());
        if lag > MAX_LAG {
            self.skipped.push(lag);
            (self.epoch, self.done) = (now, 0);
            return 1;
        }
        let mut ticks = 0;
        while self.next() <= now {
            self.done += 1;
            ticks += 1;
        }
        ticks
    }

    /// The pauses that the log has to be told of now: all since the last time, or none.
    fn news(&mut self, now: Instant) -> Vec<Duration> {
        if self.skipped.is_empty() || now < self.tell_at {
            return Vec::new();
        }
        self.tell_at = now + TOLD_EVERY;
        mem::take(&mut self.skipped)
    }
}

/// What is in the queue at this moment. What comes later has to wait, or a client that sends
/// faster than the world reads would never let it take the next step.
fn waiting<T>(queue: &mut UnboundedReceiver<T>) -> impl Iterator<Item = T> {
    (0..queue.len()).map_while(|_| queue.try_recv().ok())
}

struct Host {
    kind: WorldKind,
    world: World,
    content: Arc<LiveContent>,
    /// Everyone in `world`.
    guests: BTreeMap<EntityId, Guest>,
    /// `None` if this is no measurement.
    ticks: Option<Ticks>,
}

struct Guest {
    link: Link,
    feed: Feed,
}

impl Host {
    fn new(kind: WorldKind, content: &Arc<LiveContent>) -> Self {
        let (map, rules) = (content.map(kind).clone(), content.rules.clone());
        Self {
            kind,
            world: World::new(kind, map, rules, rand::random()),
            content: content.clone(),
            guests: BTreeMap::new(),
            ticks: None,
        }
    }

    fn run(&mut self, commands: &mut UnboundedReceiver<Queued>) {
        let mut pacer = Pacer::new(Instant::now());
        'open: while !commands.is_closed() {
            thread::sleep(pacer.next().saturating_duration_since(Instant::now()));
            let now = Instant::now();
            let ticks = pacer.due(now);
            self.tell_of(&pacer.news(now));
            for _ in 0..ticks {
                let start = Instant::now();
                // Before every step, so that an escape counts on the very tick it comes.
                for (command, _place) in waiting(commands) {
                    if let Command::Stop = command {
                        break 'open;
                    }
                    self.obey(command);
                }
                self.step();
                if let Some(ticks) = &mut self.ticks {
                    ticks.whole.add(start.elapsed());
                }
            }
        }
        // There is no next time for what the log does not know of yet.
        self.tell_of(&pacer.skipped);
    }

    fn tell_of(&self, pauses: &[Duration]) {
        let Some(longest) = pauses.iter().max() else {
            return;
        };
        let total: Duration = pauses.iter().sum();
        tracing::warn!(
            world = LiveContent::map_name(self.kind),
            pause_ms = longest.as_millis(),
            pauses = pauses.len(),
            total_ms = total.as_millis(),
            "fell behind, time skipped"
        );
    }

    fn obey(&mut self, command: Command) {
        match command {
            Command::Join {
                id,
                character,
                link,
            } => self.join(id, *character, link),
            Command::Leave(id) => self.let_go(id, WorldKind::Town),
            Command::EnterPortal(id, closed) => self.enter_portal(id, closed),
            Command::Tell(id, notice) => {
                if let Some(guest) = self.guests.get(&id) {
                    guest.link.client.send(&ServerMsg::Notice(notice));
                }
            }
            Command::Refuses(character, answer) => {
                let _ = answer.send(self.world.refuses(character));
            }
            Command::IsFull(answer) => {
                let _ = answer.send(self.world.is_full());
            }
            Command::Inputs(id, inputs) => self.take_inputs(id, inputs),
            Command::Inv(id, action, place) => self.handle(id, action, place),
            Command::Settled(bag, uid) => self.world.settle(bag, uid),
            #[cfg(feature = "dev")]
            Command::Dev(id, command, place) => self.develop(id, &command, place),
            #[cfg(feature = "dev")]
            Command::Unlock => self.world.unlock(),
            Command::SetContent(content) => {
                let map = content.map(self.kind).clone();
                self.world.set_content(map, content.rules.clone());
                // Now and not when their sessions get to it: whatever this world tells from here on
                // follows the new rules.
                for guest in self.guests.values() {
                    guest.link.client.send_content(&content);
                }
                self.content = content;
            }
            Command::Stop => {}
            Command::Measure => self.ticks = Some(Ticks::default()),
            Command::TellTicks(answer) => {
                if let Some(report) = self.ticks.as_ref().and_then(Ticks::report) {
                    let _ = answer.send(report);
                }
            }
            #[cfg(feature = "test-hooks")]
            Command::Inject(emission, by) => self.world.inject(emission, by),
            #[cfg(feature = "test-hooks")]
            Command::Protect(id) => self.world.protect(id),
        }
    }

    fn join(&mut self, id: EntityId, character: Character, link: Link) {
        match self.world.join(id, character.clone()) {
            Ok(()) => {}
            Err(JoinError::Full) => {
                let _ = link.events.send(WorldEvent::Full { character });
                return;
            }
            Err(error) => {
                tracing::error!(character = character.id, ?error, "cannot join");
                return;
            }
        }
        let map = LiveContent::map_name(self.kind);
        let Some((feed, enter)) = Feed::start(&self.world, id, map) else {
            return;
        };
        link.client.send_content(&self.content);
        link.client.send(&enter);
        self.guests.insert(id, Guest { link, feed });
    }

    fn let_go(&mut self, id: EntityId, to: WorldKind) {
        // Someone who has left or died in the meantime has already had the last word.
        let Some(guest) = self.guests.remove(&id) else {
            return;
        };
        if let Some(character) = self.world.leave(id) {
            let _ = guest.link.events.send(WorldEvent::Left { character, to });
        }
        if self.ticks.is_some() {
            self.world.unlock();
        }
    }

    fn enter_portal(&mut self, id: EntityId, closed: Closed) {
        let (Some(guest), Some(player)) = (self.guests.get(&id), self.world.player(id)) else {
            return;
        };
        let map = self.content.map(self.kind);
        if let Some(portal) = map.portal_at(player.pos, PORTAL_REACH) {
            let to = portal.to;
            let refusal = match to {
                WorldKind::Arena if closed.rug => ServerMsg::Refused(Refusal::ArenaLocked),
                WorldKind::Attic if closed.attic => ServerMsg::Notice(Notice::AtticFull),
                _ => return self.let_go(id, to),
            };
            guest.link.client.send(&refusal);
            return;
        }
        let notice = match map.portals.is_empty() {
            true => Notice::NoPortal,
            false => Notice::PortalTooFar,
        };
        guest.link.client.send(&ServerMsg::Notice(notice));
    }

    fn take_inputs(&mut self, id: EntityId, inputs: Vec<InputFrame>) {
        let Some(guest) = self.guests.get_mut(&id) else {
            return;
        };
        for input in inputs {
            let slack = guest.feed.hear_input(&self.world, input.tick);
            if let Err(reject) = self.world.push_input(id, input) {
                tracing::debug!(player = id.0, ?reject, slack, "input rejected");
            }
        }
    }

    /// What a player does with its things between two steps. It is told of a refusal here, of a new bag
    /// or gear after the next steps, and of its character when that is on disk.
    fn handle(&mut self, id: EntityId, action: InvAction, place: OwnedSemaphorePermit) {
        // Whoever has died or left has none here any more.
        let Some(guest) = self.guests.get(&id) else {
            return;
        };
        let done = match self.world.inventory(id, action) {
            Ok(done) => done,
            Err(reject) => {
                let notice = ServerMsg::Notice(Notice::Inv(reject));
                guest.link.client.send(&notice);
                return;
            }
        };
        self.save(id, Some(place), done.dropped);
    }

    /// Only things are ever saved.
    #[cfg(feature = "dev")]
    fn develop(&mut self, id: EntityId, command: &DevCommand, place: Option<OwnedSemaphorePermit>) {
        let Some(guest) = self.guests.get(&id) else {
            return;
        };
        if let Err(reject) = self.world.dev(id, command) {
            let notice = ServerMsg::Notice(Notice::Dev(reject));
            guest.link.client.send(&notice);
            return;
        }
        if let DevCommand::Give(_) = command {
            self.save(id, place, None);
        }
    }

    /// What an action with things has made of the character. The place is that of the action, and
    /// `dropped` is what `World::inventory` has told of.
    fn save(
        &self,
        id: EntityId,
        place: Option<OwnedSemaphorePermit>,
        dropped: Option<(BagId, u64)>,
    ) {
        if let (Some(guest), Some(character)) = (self.guests.get(&id), self.world.character(id)) {
            let _ = guest.link.events.send(WorldEvent::Changed {
                character: character.clone(),
                place,
                dropped,
            });
        }
    }

    fn step(&mut self) {
        let start = Instant::now();
        let out = self.world.step();
        if let Some(ticks) = &mut self.ticks {
            ticks.step.add(start.elapsed());
            ticks.guests.add(self.guests.len());
        }
        for (id, tick) in out.lost {
            tracing::debug!(player = id.0, tick, "tick lost to the connection");
        }
        for id in out.dirty {
            if let (Some(guest), Some(character)) = (self.guests.get(&id), self.world.character(id))
            {
                let _ = guest.link.events.send(WorldEvent::Changed {
                    character: character.clone(),
                    place: None,
                    dropped: None,
                });
            }
        }
        for death in out.deaths {
            if let Some(guest) = self.guests.remove(&death.id) {
                let killer = self.content.rules.enemies.get(&death.killer);
                let killer = killer.map_or(NAMELESS, |def| &def.name).to_owned();
                let _ = guest.link.events.send(WorldEvent::Died { death, killer });
            }
        }
        for id in out.to_town {
            self.let_go(id, WorldKind::Town);
        }
        for guest in self.guests.values_mut() {
            if let Some(news) = guest.feed.loot(&self.world) {
                guest.link.client.send(&news);
            }
        }
        if self.world.tick().is_multiple_of(SNAPSHOT_EVERY) {
            self.send_snapshots();
        }
    }

    fn send_snapshots(&mut self) {
        for guest in self.guests.values_mut() {
            if let Some(snapshot) = guest.feed.snapshot(&self.world) {
                guest.link.client.send(&ServerMsg::Snapshot(snapshot));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use protocol::{ContentParts, Snapshot, decode};
    use sim::character::Item;
    use sim::defs::{EnemyDefId, ItemDefId, PatternId, Slot};
    use sim::inventory::InvReject;
    use sim::loot::Bag;
    use sim::math::Angle;
    use sim::player::SHOOT;
    use sim::world::CombatEvent;
    use tokio::sync::Semaphore;
    use tokio::sync::mpsc::Receiver;

    use super::*;
    use crate::FIXED;
    use crate::session::{Parcel, newcomer};
    use sim::map::{Map, Portal};

    const ME: EntityId = EntityId(1);
    const OTHER: EntityId = EntityId(2);

    #[test]
    fn world_loop_does_not_burst_after_sleep() {
        let start = Instant::now();
        let tick = |n: u32| start + Duration::from_secs(1) * n / TICK_RATE;
        let mut pacer = Pacer::new(start);
        assert_eq!(pacer.due(start), 0);
        for n in 1..=60 {
            assert_eq!(pacer.due(tick(n) - Duration::from_micros(1)), 0);
            assert_eq!(pacer.due(pacer.next()), 1);
        }
        assert!(pacer.next() - tick(61) < Duration::from_micros(1));

        // A hiccup is made up for, a sleep is not.
        assert_eq!(pacer.due(tick(60 + 15)), 15);
        let awake = start + Duration::from_secs(600);
        assert_eq!(pacer.due(awake), 1);
        assert_eq!(pacer.due(awake), 0);
        assert_eq!(pacer.due(awake + Duration::from_millis(100)), 6);
    }

    #[test]
    fn only_a_lag_above_the_limit_is_dropped() {
        let start = Instant::now();
        let first = Pacer::new(start).next();
        assert_eq!(Pacer::new(start).due(first + MAX_LAG), 16);
        let more = first + MAX_LAG + Duration::from_micros(1);
        assert_eq!(Pacer::new(start).due(more), 1);
    }

    #[test]
    fn skipped_time_is_told_at_once_but_not_all_the_time() {
        const NOTHING: [Duration; 0] = [];
        let start = Instant::now();
        let mut pacer = Pacer::new(start);
        let pause = Duration::from_secs(1);
        let mut now = start;
        let mut hold_up = |pacer: &mut Pacer| {
            now = pacer.next() + pause;
            assert_eq!(pacer.due(now), 1);
            pacer.news(now)
        };
        assert_eq!(hold_up(&mut pacer), [pause]);
        assert_eq!(hold_up(&mut pacer), NOTHING);
        assert_eq!(hold_up(&mut pacer), NOTHING);
        // Nothing is left out, even if the world keeps up from there on.
        assert_eq!(pacer.news(now + TOLD_EVERY), [pause; 2]);
        assert_eq!(pacer.news(now + 3 * TOLD_EVERY), NOTHING);

        // What the world has made up for is no news.
        let hiccup = pacer.next() + MAX_LAG;
        assert_eq!(pacer.due(hiccup), 16);
        assert_eq!(pacer.news(hiccup), NOTHING);
    }

    #[test]
    fn what_comes_during_a_round_waits_for_the_next() {
        let (sender, mut queue) = unbounded_channel();
        sender.send(1).unwrap();
        sender.send(2).unwrap();
        let mut round = || -> Vec<u32> {
            // The limit is for an endless round.
            let commands = waiting(&mut queue).take(10);
            commands.inspect(|n| sender.send(n * 10).unwrap()).collect()
        };
        assert_eq!(round(), [1, 2]);
        assert_eq!(round(), [10, 20]);
    }

    fn host(kind: WorldKind) -> (Host, Arc<LiveContent>) {
        let content = Arc::new(LiveContent::load(FIXED.as_ref()).unwrap());
        (Host::new(kind, &content), content)
    }

    fn join(
        host: &mut Host,
        content: &LiveContent,
        id: EntityId,
    ) -> (Receiver<Parcel>, UnboundedReceiver<WorldEvent>) {
        let (class, def) = content.rules.classes.first_key_value().unwrap();
        let mut character = Box::new(newcomer(class.clone(), def));
        character.id = id.0.into();
        let (client, mut messages) = Outgoing::new();
        client.send_content(content);
        messages.try_recv().unwrap();
        let (events, inbox) = unbounded_channel();
        host.obey(Command::Join {
            id,
            character,
            link: Link { client, events },
        });
        (messages, inbox)
    }

    /// The next message in the queue, with content in one piece.
    fn next(messages: &mut Receiver<Parcel>) -> Option<ServerMsg> {
        let parts = match messages.try_recv().ok()? {
            Parcel::Message(message) => return Some(decode(&message).unwrap()),
            Parcel::Content(parts) => parts,
        };
        let mut together = ContentParts::default();
        let bundle = parts.iter().find_map(|part| match decode(part).unwrap() {
            ServerMsg::Part(part) => together.add(part).unwrap(),
            other => panic!("{other:?}"),
        });
        Some(ServerMsg::Content(bundle.expect("a part is missing")))
    }

    fn snapshots(messages: &mut Receiver<Parcel>) -> Vec<Snapshot> {
        let mut snapshots = Vec::new();
        while let Some(message) = next(messages) {
            if let ServerMsg::Snapshot(snapshot) = message {
                snapshots.push(snapshot);
            }
        }
        snapshots
    }

    fn input(tick: Tick, buttons: u8) -> InputFrame {
        InputFrame {
            tick,
            // The world takes it for the last one there is.
            seen_event: u32::MAX,
            mv: None,
            aim: Angle(0),
            buttons,
        }
    }

    #[test]
    fn a_portal_leads_where_it_says() {
        let town = LiveContent::load(FIXED.as_ref()).unwrap().town;
        let door = |centre, to| Portal {
            centre,
            radius: 1.0,
            to,
            sprite: "portal".to_owned(),
        };
        let (here, far) = (town.spawn, town.spawn + 8.0);
        for (first, second, to) in [
            (here, far, Some(WorldKind::Arena)),
            (far, here, Some(WorldKind::Attic)),
            (far, far, None),
        ] {
            let mut content = LiveContent::load(FIXED.as_ref()).unwrap();
            let mut town = Map::clone(&town);
            town.portals = vec![
                door(first, WorldKind::Arena),
                door(second, WorldKind::Attic),
            ];
            content.town = Arc::new(town);
            let content = Arc::new(content);
            let mut host = Host::new(WorldKind::Town, &content);
            let (mut messages, mut events) = join(&mut host, &content, ME);
            host.obey(Command::EnterPortal(ME, Closed::default()));
            let left = events.try_recv().ok().map(|event| match event {
                WorldEvent::Left { to, .. } => to,
                _ => panic!("only going is expected"),
            });
            assert_eq!(left, to);
            let told = news(&mut messages).1;
            let too_far = to.is_none().then_some(Notice::PortalTooFar);
            assert_eq!(told, Vec::from_iter(too_far));
        }
    }

    #[test]
    fn a_closed_door_closes_no_other() {
        let (rug, attic) = (WorldKind::Arena, WorldKind::Attic);
        for (to, closed) in [rug, attic].into_iter().flat_map(|to| {
            let doors = [(false, false), (true, false), (false, true), (true, true)];
            doors.map(|(rug, attic)| (to, Closed { rug, attic }))
        }) {
            let mut content = LiveContent::load(FIXED.as_ref()).unwrap();
            let mut town = Map::clone(&content.town);
            town.portals = vec![Portal {
                centre: town.spawn,
                radius: 1.0,
                to,
                sprite: "portal".to_owned(),
            }];
            content.town = Arc::new(town);
            let content = Arc::new(content);
            let mut host = Host::new(WorldKind::Town, &content);
            let (mut messages, mut events) = join(&mut host, &content, ME);
            next(&mut messages);
            host.obey(Command::EnterPortal(ME, closed));
            let left = events.try_recv().ok().map(|event| match event {
                WorldEvent::Left { to, .. } => to,
                _ => panic!("only going is expected"),
            });
            let refusal = match to {
                WorldKind::Arena if closed.rug => Some(ServerMsg::Refused(Refusal::ArenaLocked)),
                WorldKind::Attic if closed.attic => Some(ServerMsg::Notice(Notice::AtticFull)),
                _ => None,
            };
            let goes = refusal.is_none().then_some(to);
            assert_eq!(left, goes, "{to:?}, {closed:?}");
            assert_eq!(host.world.player(ME).is_some(), goes.is_none());
            let answers = Vec::from_iter(std::iter::from_fn(|| next(&mut messages)));
            assert_eq!(answers, Vec::from_iter(refusal), "{to:?}, {closed:?}");
        }
    }

    #[test]
    fn one_too_many_in_the_attic_gets_the_character_back() {
        let mut content = LiveContent::load(FIXED.as_ref()).unwrap();
        Arc::make_mut(&mut content.rules).rules.attic.players = 1;
        let content = Arc::new(content);
        let mut host = Host::new(WorldKind::Attic, &content);
        let is_full = |host: &mut Host| {
            let (answer, mut full) = oneshot::channel();
            host.obey(Command::IsFull(answer));
            full.try_recv().unwrap()
        };
        assert!(!is_full(&mut host));
        let (_mine, mut my_events) = join(&mut host, &content, ME);
        assert!(is_full(&mut host));

        let (mut theirs, mut their_events) = join(&mut host, &content, OTHER);
        let Ok(WorldEvent::Full { character }) = their_events.try_recv() else {
            panic!("nobody gives the character back");
        };
        assert_eq!(character.id, CharacterId::from(OTHER.0));
        assert!(their_events.is_closed() && their_events.try_recv().is_err());
        assert!(next(&mut theirs).is_none(), "it has not been there");
        // Like someone who wants home before the answer has come.
        host.obey(Command::Leave(OTHER));
        host.step();
        assert_eq!(host.world.players().count(), 1);
        assert!(my_events.try_recv().is_err());

        host.obey(Command::Leave(ME));
        assert!(!is_full(&mut host));
        let (mut theirs, _their_events) = join(&mut host, &content, OTHER);
        assert!(matches!(next(&mut theirs), Some(ServerMsg::Enter { .. })));
    }

    #[test]
    fn slack_is_that_of_the_least_timely_input() {
        let (mut host, content) = host(WorldKind::Town);
        let (mut messages, _events) = join(&mut host, &content, ME);
        let mut slack = |host: &mut Host, ticks: &[Tick]| {
            let inputs = ticks.iter().map(|&tick| input(tick, 0)).collect();
            host.obey(Command::Inputs(ME, inputs));
            host.step();
            host.step();
            let [snapshot] = &snapshots(&mut messages)[..] else {
                panic!("one snapshot in two ticks expected");
            };
            snapshot.slack
        };
        // The first tick is played right away: just in time.
        assert_eq!(slack(&mut host, &[1, 2, 3]), 0);
        assert_eq!(slack(&mut host, &[6, 7]), 3);
        // Nothing new is known while nothing comes.
        assert_eq!(slack(&mut host, &[]), 3);
        // Tick 7 is next.
        assert_eq!(slack(&mut host, &[8, 5]), -2);
        assert_eq!(slack(&mut host, &[u32::MAX]), i16::MAX);
    }

    #[test]
    fn a_world_that_counts_its_ticks_knows_how_many_were_there() {
        let (mut host, content) = host(WorldKind::Arena);
        host.obey(Command::Measure);
        let _me = join(&mut host, &content, ME);
        let _other = join(&mut host, &content, OTHER);
        let players = |host: &mut Host| {
            host.step();
            let ticks = host.ticks.as_mut().unwrap();
            // Only the loop of the thread knows how long all of a tick has taken.
            ticks.whole.add(Duration::ZERO);
            ticks.report().unwrap().players
        };
        assert_eq!(players(&mut host), 2);
        host.obey(Command::Leave(OTHER));
        assert_eq!(players(&mut host), 1);
    }

    #[test]
    fn everyone_gets_every_event_once() {
        let (mut host, content) = host(WorldKind::Town);
        let (mut mine, _my_events) = join(&mut host, &content, ME);
        host.obey(Command::Inputs(ME, vec![input(1, SHOOT)]));
        host.step();
        // Joins after the first shot and learns of it on entering.
        let (mut theirs, _their_events) = join(&mut host, &content, OTHER);
        let entered = next(&mut theirs);
        let Some(ServerMsg::Enter {
            events,
            seen_event,
            tick,
            ..
        }) = entered
        else {
            panic!("the first message must be `Enter`");
        };
        // Event 1 is that `ME` has come to play. It is over and concerns nobody else.
        assert!(matches!(&events[..], [CombatEvent::PlayerFired(shot)] if shot.owner == ME));
        assert_eq!((seen_event, tick), (2, 1));
        for tick in 2..=60 {
            host.obey(Command::Inputs(ME, vec![input(tick, SHOOT)]));
            host.step();
        }

        let numbers = |snapshots: &[Snapshot]| -> Vec<u32> {
            let events = snapshots.iter().flat_map(|s| &s.events);
            let numbers = events.map(|(number, event)| {
                match event {
                    CombatEvent::PlayerFired(shot) => assert_eq!(shot.owner, ME),
                    CombatEvent::Resumed { player, tick } => assert_eq!((*player, *tick), (ME, 1)),
                    other => panic!("{other:?}"),
                }
                *number
            });
            numbers.collect()
        };
        let (mine, theirs) = (snapshots(&mut mine), snapshots(&mut theirs));
        // Three shots a second.
        assert_eq!(numbers(&mine), [1, 2, 3, 4]);
        assert_eq!(numbers(&theirs), [3, 4]);
        let ticks: Vec<Tick> = mine.iter().map(|s| s.tick).collect();
        assert_eq!(ticks, (1..=30).map(|n| 2 * n).collect::<Vec<Tick>>());
        assert_eq!(theirs[0].others[0].id, ME);
    }

    /// What is in the queue, by kind; of the snapshots, only those with news.
    fn kinds(messages: &mut Receiver<Parcel>) -> Vec<&'static str> {
        let messages = std::iter::from_fn(|| next(messages));
        let kinds = messages.filter_map(|message| match message {
            ServerMsg::Content(_) => Some("content"),
            ServerMsg::Enter { .. } => Some("enter"),
            ServerMsg::Snapshot(s) if s.events.is_empty() => None,
            ServerMsg::Snapshot(_) => Some("events"),
            other => panic!("{other:?}"),
        });
        kinds.collect()
    }

    #[test]
    fn new_content_comes_before_everything_that_follows_it() {
        let (mut host, old) = host(WorldKind::Town);
        let (mut mine, _my_events) = join(&mut host, &old, ME);
        host.obey(Command::Inputs(ME, vec![input(1, 0), input(2, 0)]));
        host.step();
        host.step();
        assert_eq!(kinds(&mut mine), ["enter", "events"]);

        let mut new = LiveContent::load(FIXED.as_ref()).unwrap();
        new.version = 1;
        let new = Arc::new(new);
        host.obey(Command::SetContent(new.clone()));
        // Knows only the old content yet, like everyone whose session has not run since.
        let (mut theirs, _their_events) = join(&mut host, &old, OTHER);
        host.obey(Command::Inputs(ME, vec![input(3, 0), input(4, 0)]));
        host.step();
        host.step();
        // The event is that `ME` has come back to play, now by the new rules.
        assert_eq!(kinds(&mut mine), ["content", "events"]);
        assert_eq!(kinds(&mut theirs), ["content", "enter", "events"]);

        // The session, which may be the second to tell, sends nothing twice and nothing older.
        for guest in host.guests.values() {
            guest.link.client.send_content(&new);
            guest.link.client.send_content(&old);
        }
        assert_eq!((kinds(&mut mine), kinds(&mut theirs)), (vec![], vec![]));
    }

    #[test]
    fn the_last_word_is_said_once() {
        let (mut host, content) = host(WorldKind::Town);
        let (_messages, mut events) = join(&mut host, &content, ME);
        host.obey(Command::Leave(ME));
        host.obey(Command::Leave(ME));
        host.obey(Command::EnterPortal(ME, Closed::default()));
        assert!(matches!(events.try_recv(), Ok(WorldEvent::Left { .. })));
        assert!(events.is_closed() && events.try_recv().is_err());
        assert!(host.world.player(ME).is_none());
    }

    /// `id` does this with its things, and gives `places` back when it is dealt with.
    fn handle(host: &mut Host, places: &Arc<Semaphore>, id: EntityId, action: InvAction) {
        let place = places.clone().try_acquire_owned().unwrap();
        host.obey(Command::Inv(id, action, place));
    }

    /// What the messages say about things: the bags and the notices.
    fn news(messages: &mut Receiver<Parcel>) -> (Vec<Vec<Bag>>, Vec<Notice>) {
        let (mut bags, mut notices) = (Vec::new(), Vec::new());
        while let Some(message) = next(messages) {
            match message {
                ServerMsg::Loot(seen) => bags.push(seen),
                ServerMsg::Notice(notice) => notices.push(notice),
                _ => {}
            }
        }
        (bags, notices)
    }

    /// The characters that have to be saved.
    fn changed(events: &mut UnboundedReceiver<WorldEvent>) -> Vec<Character> {
        let events = std::iter::from_fn(|| events.try_recv().ok());
        let characters = events.map(|event| match event {
            WorldEvent::Changed { character, .. } => character,
            _ => panic!("nobody should go"),
        });
        characters.collect()
    }

    #[test]
    fn a_bag_is_shown_to_its_owner_alone_and_emptied_once() {
        let (mut host, content) = host(WorldKind::Arena);
        // A boss that nobody can miss, and that lets both of them shoot a few times.
        let mut easy = LiveContent::load(FIXED.as_ref()).unwrap();
        let rules = Arc::make_mut(&mut easy.rules);
        let mouse = EnemyDefId("windup_mouse".to_owned());
        let boss = rules.enemies.get_mut(&mouse).unwrap();
        (boss.hp, boss.radius) = (200, 14.0);
        rules.rules.arena.countdown = 0.5;
        rules.rules.arena.loot_pause = 5.0;
        host.obey(Command::SetContent(Arc::new(easy)));

        let (mut mine, mut my_events) = join(&mut host, &content, ME);
        let (mut theirs, mut their_events) = join(&mut host, &content, OTHER);
        let step = |host: &mut Host| {
            let tick = host.world.tick() + 1;
            for id in [ME, OTHER] {
                host.obey(Command::Inputs(id, vec![input(tick, SHOOT)]));
            }
            host.step();
        };
        while host.world.bags_for(ME).is_empty() {
            assert!(host.world.tick() < 600, "the boss does not fall");
            step(&mut host);
        }
        // Both have got through a round, and nothing else has to be saved.
        for events in [&mut my_events, &mut their_events] {
            assert_eq!(changed(events).len(), 1);
        }
        let my_bags = host.world.bags_for(ME);
        let their_bags = host.world.bags_for(OTHER);
        assert_eq!((my_bags.len(), their_bags.len()), (1, 1));
        assert_ne!(my_bags[0].id, their_bags[0].id);
        assert_eq!(news(&mut mine), (vec![my_bags.clone()], vec![]));
        assert_eq!(news(&mut theirs), (vec![their_bags], vec![]));

        // The bag may be far from where they stand.
        let places = Arc::new(Semaphore::new(8));
        let bag = &my_bags[0];
        while host.world.player(ME).unwrap().pos.distance(bag.pos) > 1.0 {
            let (tick, way) = (
                host.world.tick() + 1,
                bag.pos - host.world.player(ME).unwrap().pos,
            );
            let walk = InputFrame {
                mv: Some(Angle::of(way)),
                ..input(tick, 0)
            };
            host.obey(Command::Inputs(ME, vec![walk]));
            host.obey(Command::Inputs(OTHER, vec![input(tick, 0)]));
            host.step();
        }
        news(&mut mine);
        // A quick hand, or two of them: all of it comes between the same two steps.
        for action in [
            InvAction::TakeAll(bag.id),
            InvAction::TakeAll(bag.id),
            InvAction::Take(bag.id, 0),
            InvAction::TakeAll(bag.id),
        ] {
            handle(&mut host, &places, ME, action);
        }
        let saved = changed(&mut my_events);
        let [character] = &saved[..] else {
            panic!("{} saves of one change", saved.len());
        };
        // The tea has gone to the tea.
        let taken = character.bag.iter().flatten().count() + usize::from(character.heals) - 2;
        assert_eq!(taken, bag.items.len());
        step(&mut host);
        let nothing = Notice::Inv(InvReject::Nothing);
        assert_eq!(news(&mut mine), (vec![vec![]], vec![nothing; 3]));

        // When the pause is over, the other one goes as well.
        while !host.world.bags_for(OTHER).is_empty() {
            step(&mut host);
        }
        assert_eq!(news(&mut theirs), (vec![vec![]], vec![]));
        assert_eq!(news(&mut mine), (vec![], vec![]));
        assert_eq!(changed(&mut their_events).len(), 0);
    }

    #[test]
    fn an_action_keeps_its_place_until_it_is_saved() {
        let (mut host, content) = host(WorldKind::Town);
        let (mut messages, mut events) = join(&mut host, &content, ME);
        let places = Arc::new(Semaphore::new(2));
        // Refused, and over with that.
        handle(&mut host, &places, ME, InvAction::Use(0));
        assert_eq!(places.available_permits(), 2);
        handle(&mut host, &places, ME, InvAction::Unequip(Slot::Weapon));
        assert_eq!(places.available_permits(), 1);
        let Ok(WorldEvent::Changed {
            character,
            place,
            dropped: None,
        }) = events.try_recv()
        else {
            panic!("nothing to save, or something was dropped");
        };
        assert!(character.gear[0].is_none() && character.bag[0].is_some());
        assert_eq!(places.available_permits(), 1);
        drop(place);
        assert_eq!(places.available_permits(), 2);
        let nothing = Notice::Inv(InvReject::Nothing);
        assert_eq!(news(&mut messages), (vec![], vec![nothing]));

        // What the player wears now comes with the next snapshot, and only with that.
        for _ in 0..4 {
            host.step();
        }
        let gear: Vec<_> = snapshots(&mut messages)
            .into_iter()
            .map(|s| s.gear)
            .collect();
        assert_eq!(gear, [Some(character.gear), None]);

        // Someone who has left has no things here any more, and there is nobody to tell.
        host.obey(Command::Leave(ME));
        assert!(matches!(events.try_recv(), Ok(WorldEvent::Left { .. })));
        handle(&mut host, &places, ME, InvAction::Equip(0));
        assert_eq!(places.available_permits(), 2);
        assert!(events.try_recv().is_err() && messages.try_recv().is_err());
    }

    /// One that does not fit is none. What was dropped before waits for its own.
    #[test]
    fn a_given_thing_is_one_change_to_save() {
        let (mut host, content) = host(WorldKind::Town);
        let (_messages, mut events) = join(&mut host, &content, ME);
        let places = Arc::new(Semaphore::new(1));
        let musket = host.world.character(ME).unwrap().gear[0].clone().unwrap();
        handle(&mut host, &places, ME, InvAction::Drop(musket.uid));
        let dropped = events.try_recv();
        assert!(matches!(
            dropped,
            Ok(WorldEvent::Changed {
                dropped: Some(_),
                ..
            })
        ));
        drop(dropped);

        let mut give = |host: &mut Host| {
            let place = places.clone().try_acquire_owned().unwrap();
            let tea = DevCommand::Give(ItemDefId("tea".to_owned()));
            host.obey(Command::Dev(ME, tea, Some(place)));
            host.step();
            let change = events.try_recv().ok();
            assert!(events.try_recv().is_err());
            change
        };
        for number in 1..=8 {
            let change = give(&mut host);
            let Some(WorldEvent::Changed {
                character,
                place: Some(_),
                dropped: None,
            }) = change
            else {
                panic!("not one change to save");
            };
            assert_eq!(character.bag.iter().flatten().count(), number);
        }
        assert!(give(&mut host).is_none());
    }

    /// Whoever took it any earlier could have it together with the character that is on disk.
    #[test]
    fn a_dropped_thing_is_for_everyone_once_it_is_settled() {
        let (mut host, content) = host(WorldKind::Town);
        let (mut mine, mut my_events) = join(&mut host, &content, ME);
        let (mut theirs, mut their_events) = join(&mut host, &content, OTHER);
        let places = Arc::new(Semaphore::new(8));
        let gear = host.world.character(ME).unwrap().gear.clone();
        let [Some(first), Some(second), None, None] = gear else {
            panic!("{gear:?} is not what a newcomer has");
        };
        let mut drop_it = |host: &mut Host, thing: &Item| {
            handle(host, &places, ME, InvAction::Drop(thing.uid));
            let Ok(WorldEvent::Changed {
                character, dropped, ..
            }) = my_events.try_recv()
            else {
                panic!("nothing to save");
            };
            assert!(character.items().all(|item| item != thing));
            let (bag, uid) = dropped.expect("nobody is told what to settle");
            assert_eq!(uid, thing.uid);
            bag
        };
        let bag = drop_it(&mut host, &first);
        assert_eq!(drop_it(&mut host, &second), bag);

        // The things in the bag after the next step, place by place. `None` if there is no news.
        let hears = |host: &mut Host, messages: &mut Receiver<Parcel>| {
            host.step();
            let (mut bags, notices) = news(messages);
            assert!(bags.len() <= 1 && notices.is_empty(), "{notices:?}");
            let bag = bags.pop()?.pop();
            Some(bag.map_or(Vec::new(), |bag| bag.items))
        };
        let [one, two] = [&first, &second].map(|thing| Some(thing.clone()));
        let both = Some(vec![one, two.clone()]);
        assert_eq!(hears(&mut host, &mut mine), both);
        assert_eq!(hears(&mut host, &mut theirs), None);
        handle(&mut host, &places, OTHER, InvAction::TakeAll(bag));
        let nothing = Notice::Inv(InvReject::Nothing);
        assert_eq!(news(&mut theirs), (vec![], vec![nothing]));

        // Each of them by itself.
        host.obey(Command::Settled(bag, second.uid));
        assert_eq!(hears(&mut host, &mut theirs), Some(vec![None, two]));
        host.obey(Command::Settled(bag, first.uid));
        assert_eq!(hears(&mut host, &mut theirs), both);
        assert_eq!(hears(&mut host, &mut mine), None);

        handle(&mut host, &places, OTHER, InvAction::TakeAll(bag));
        let saved = changed(&mut their_events);
        let [taker] = &saved[..] else {
            panic!("{} saves of one change", saved.len());
        };
        assert_eq!(taker.bag[..2], [Some(first.clone()), Some(second)]);
        assert_eq!(hears(&mut host, &mut mine), Some(vec![]));
        // It may be gone by the time its write is done.
        host.obey(Command::Settled(bag, first.uid));
        assert_eq!(hears(&mut host, &mut mine), None);
    }

    /// By the time of the report, new content may not know the killer any more.
    #[test]
    fn the_killer_has_the_name_from_the_moment_of_death() {
        for (killer, name) in [("windup_mouse", "Заводная мышь"), ("nobody", "Босс")]
        {
            let (mut host, content) = host(WorldKind::Arena);
            let (_messages, mut events) = join(&mut host, &content, ME);
            host.obey(Command::Inputs(ME, vec![input(1, 0)]));
            host.step();
            // More than anyone can take.
            let ring = Emission {
                seq: 0,
                enemy: EntityId(900_000),
                tick: 2,
                origin: host.world.player(ME).unwrap().pos,
                angle: Angle(0),
                pattern: PatternId("mouse_ring".to_owned()),
                speed_mul: 1.0,
            };
            for _ in 0..10 {
                let killer = EnemyDefId(killer.to_owned());
                host.obey(Command::Inject(ring.clone(), killer));
            }
            host.obey(Command::Inputs(ME, vec![input(2, 0)]));
            host.step();
            let Ok(WorldEvent::Died { killer, .. }) = events.try_recv() else {
                panic!("nobody has died of {killer:?}");
            };
            assert_eq!(killer, name);
        }
    }

    #[tokio::test]
    async fn a_crash_stops_the_server_and_lets_the_players_go() {
        let mut content = LiveContent::load(FIXED.as_ref()).unwrap();
        // The first step of a player looks for a wall that is not there.
        Arc::make_mut(&mut content.town).solid.clear();
        let content = Arc::new(content);
        let stop = Stop::new();
        let (world, thread) = spawn(WorldKind::Town, &content, stop.clone()).unwrap();
        let (class, def) = content.rules.classes.first_key_value().unwrap();
        let (client, _messages) = Outgoing::new();
        let (events, mut inbox) = unbounded_channel();
        world.send(Command::Join {
            id: ME,
            character: Box::new(newcomer(class.clone(), def)),
            link: Link { client, events },
        });
        let walk = |tick| InputFrame {
            mv: Some(Angle(0)),
            ..input(tick, 0)
        };
        world.send(Command::Inputs(ME, (1..30).map(walk).collect()));

        assert!(inbox.recv().await.is_none());
        stop.requested().await;
        let reason = StopReason::Crashed("the town thread panicked".to_owned());
        assert_eq!(stop.reason(), Some(reason));
        thread.join().unwrap();
    }
}
