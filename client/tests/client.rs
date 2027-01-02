//! The client against a real world of `sim`, with every message and every moment set by hand.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::f32::consts::{FRAC_PI_2, PI};
use std::rc::Rc;
use std::sync::{Arc, LazyLock};

use client::{
    Camera, Client, Driver, Intent, NoShelf, OtherView, Screen, ShelfAsk, Socket, SocketEvent,
    ViewState, nearest_bag,
};
use glam::{IVec2, Vec2, ivec2, vec2};
use protocol::{
    ClientMsg, DeathReport, DecodeError, MAX_SERVER_MESSAGE, Notice, OtherPlayer, PROTOCOL_VERSION,
    Pack, PackError, PackHash, PackKind, PackPart, PartError, Refusal, ServerMsg, Snapshot, cut,
    decode, encode,
};
use sim::arena::ArenaPhase;
use sim::bullets::Emission;
use sim::character::{Character, CharacterId, CharacterSummary, Item};
use sim::defs::{
    Action, Bundle, ClassId, EnemyDefId, ItemDefId, ItemKind, PatternDef, PatternId, Phase,
};
use sim::inventory::InvAction;
use sim::loot::{BAG_REACH, Bag, BagId};
use sim::math::{Angle, secs};
use sim::player::{HEAL, InputFrame, PlayerShot, PlayerState, SHOOT, shot_def, shot_pos};
use sim::world::{CombatEvent, DevCommand, FREEZE_AFTER, Switches, World, WorldKind};
use sim::{EntityId, Tick};

const ME: EntityId = EntityId(1);
const OTHER: EntityId = EntityId(2);
const EAST: f32 = 0.0;
/// The starter's way in one tick.
const STRIDE: f32 = 4.0 / 60.0;
const TICK: f64 = 1.0 / 60.0;

const STILL: Intent = Intent {
    mv: None,
    aim: EAST,
    buttons: 0,
};
const WALK: Intent = Intent {
    mv: Some(EAST),
    ..STILL
};

/// What the soldier shoots with.
fn musket() -> ItemDefId {
    ItemDefId("musket_t1".to_owned())
}

/// The content of the tests and two patterns of a single bullet: `dart` flies, `mine` lies still for
/// half a second.
static BUNDLE: LazyLock<Bundle> = LazyLock::new(|| {
    let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../content/tests/data");
    let mut bundle = content::load(data.as_ref()).unwrap();
    let ring = &bundle.content.patterns[&PatternId("mouse_ring".to_owned())];
    let dart = PatternDef {
        count: 1,
        ..ring.clone()
    };
    let mine = PatternDef {
        speed: 0.0,
        life: 0.5,
        ..dart.clone()
    };
    let patterns = &mut bundle.content.patterns;
    patterns.insert(PatternId("dart".to_owned()), dart);
    patterns.insert(PatternId("mine".to_owned()), mine);
    bundle
});

fn bundle() -> Bundle {
    BUNDLE.clone()
}

/// Brings `bundle` to a client without a shelf: the list, and then what it lacks of that. Between two
/// frames, so nobody can see what it asks for.
fn bring(client: &mut Client, now: f64, bundle: &Bundle) {
    let packs = cut(bundle).unwrap();
    let list = encode(&list_of(&packs));
    client.on_message(now, &list).unwrap();
    let lacking = looks(&client.shelf_asks());
    lacking.iter().for_each(|hash| client.on_shelf(*hash, None));
    for pack in in_turn(&packs) {
        if lacking.contains(&pack.info.hash) {
            for part in PackPart::split(pack) {
                let part = encode(&ServerMsg::Part(part));
                client.on_message(now, &part).unwrap();
            }
        }
    }
}

/// In the order in which a client in no world asks for them: the first packs, then all other maps.
fn in_turn(packs: &[Pack]) -> Vec<&Pack> {
    let mut packs = Vec::from_iter(packs);
    packs.sort_by_key(|pack| match &pack.info.kind {
        PackKind::Numbers => 0,
        PackKind::Common => 1,
        PackKind::Map(map) if map == "town" => 2,
        PackKind::Map(_) => 3,
    });
    packs
}

fn list_of(packs: &[Pack]) -> ServerMsg {
    ServerMsg::Packs(packs.iter().map(|pack| pack.info.clone()).collect())
}

fn is_about_packs(message: &ClientMsg) -> bool {
    matches!(message, ClientMsg::Want(_) | ClientMsg::Have(_))
}

fn starter(bundle: &Bundle) -> Character {
    let (class, def) = bundle.content.classes.first_key_value().unwrap();
    Character {
        id: 1,
        class: class.clone(),
        base: def.base,
        gear: def
            .gear
            .clone()
            .map(|slot| slot.map(|def| Item { uid: 1, def })),
        bag: Default::default(),
        heals: def.heals,
        rounds_cleared: 0,
        level: 1,
        xp: 0,
    }
}

fn map_of(kind: WorldKind) -> &'static str {
    match kind {
        WorldKind::Town => "town",
        WorldKind::Arena => "arena",
        WorldKind::Attic => "attic",
    }
}

/// A client in a world. Nothing passes between the two unless a test says so.
struct Game {
    client: Client,
    world: World,
    bundle: Bundle,
    now: f64,
    /// The number of the last event sent to the client.
    told: u32,
    /// What the client knows the character to wear.
    gear: [Option<Item>; 4],
    /// The least since the last snapshot, and what that one said.
    slack: i16,
    last_slack: i16,
}

impl Game {
    fn start(kind: WorldKind) -> Self {
        Self::start_far_away(kind, 0.0)
    }

    /// `trip` is how many seconds a ping takes.
    fn start_far_away(kind: WorldKind, trip: f64) -> Self {
        Self::start_with(bundle(), kind, trip)
    }

    fn start_with(bundle: Bundle, kind: WorldKind, trip: f64) -> Self {
        let map = bundle.maps[map_of(kind)].clone();
        let rules = bundle.content.clone();
        let mut world = World::new(kind, map.into(), rules.into(), 7);
        for _ in 0..100 {
            world.step();
        }

        let mut game = Self {
            client: Client::new("owner".to_owned()),
            world,
            bundle,
            now: 0.0,
            told: 0,
            gear: Default::default(),
            slack: i16::MAX,
            last_slack: 0,
        };
        game.client.on_open();
        game.tell(ServerMsg::Welcome {
            characters: Vec::new(),
        });
        bring(&mut game.client, game.now, &game.bundle);
        game.answer_ping(trip);
        game.enter();
        // Away from the edge of a tick, so that rounding decides nothing.
        assert_eq!(game.frame(TICK / 8.0, &STILL), []);
        game
    }

    fn enter(&mut self) {
        self.enter_as(starter(&self.bundle));
    }

    fn enter_as(&mut self, character: Character) {
        self.world.join(ME, character.clone()).unwrap();
        self.gear = character.gear.clone();
        self.told = self.world.last_event();
        self.tell(ServerMsg::Enter {
            world: self.world.kind(),
            map: map_of(self.world.kind()).to_owned(),
            tick: self.world.tick(),
            you: ME,
            state: self.me().clone(),
            character,
            events: self.world.recap(),
            seen_event: self.told,
        });
    }

    fn me(&self) -> &PlayerState {
        self.world.player(ME).unwrap()
    }

    fn tell(&mut self, message: ServerMsg) {
        self.client.on_message(self.now, &encode(&message)).unwrap();
        find_nothing(&mut self.client);
    }

    /// Lets the client send its next ping and answers it after `trip` seconds.
    fn answer_ping(&mut self, trip: f64) {
        let sent = self.client.frame(self.now, &STILL);
        let ping = sent.iter().find_map(|message| match message {
            ClientMsg::Ping(number) => Some(*number),
            _ => None,
        });
        self.now += trip;
        self.tell(ServerMsg::Pong(ping.expect("no ping")));
    }

    fn frame(&mut self, secs: f64, intent: &Intent) -> Vec<InputFrame> {
        self.now += secs;
        let sent = self.client.frame(self.now, intent);
        let inputs = sent.into_iter().filter_map(|message| match message {
            ClientMsg::Inputs { you, frames } => {
                assert_eq!(you, ME);
                Some(frames)
            }
            _ => None,
        });
        inputs.flatten().collect()
    }

    fn frames(&mut self, count: usize, intent: &Intent) -> Vec<InputFrame> {
        (0..count).flat_map(|_| self.frame(TICK, intent)).collect()
    }

    /// The world gets `inputs` and goes on until it has played the last of them.
    fn play(&mut self, inputs: &[InputFrame]) {
        for input in inputs {
            while self.world.tick() + 1 < input.tick {
                self.world.step();
            }
            self.world.push_input(ME, *input).unwrap();
        }
        self.world.step();
        assert_eq!(self.me().tick, inputs.last().unwrap().tick);
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            tick: self.world.tick(),
            me: self.me().clone(),
            frozen: self.world.frozen(ME),
            slack: 2,
            gear: None,
            others: Vec::new(),
            events: self.world.events_since(self.told).to_vec(),
        }
    }

    /// The client learns what the world is like now.
    fn update(&mut self) {
        let mut snapshot = self.snapshot();
        let gear = &self.world.character(ME).unwrap().gear;
        if *gear != self.gear {
            self.gear = gear.clone();
            snapshot.gear = Some(gear.clone());
        }
        self.told = snapshot.events.last().map_or(self.told, |(n, _)| *n);
        self.tell(ServerMsg::Snapshot(snapshot));
    }

    fn pos(&self) -> Vec2 {
        self.client.view().me.pos
    }

    /// Without the step that has only begun.
    fn whole_steps(&mut self) -> Vec2 {
        self.frame(0.0, &STILL);
        self.pos()
    }
}

#[track_caller]
fn assert_near(actual: Vec2, expected: Vec2) {
    assert!(
        actual.distance(expected) < 1e-3,
        "expected {expected}, got {actual}"
    );
}

// --- Prediction ----------------------------------------------------------------------------------

#[test]
fn press_is_visible_in_the_same_frame() {
    let mut game = Game::start(WorldKind::Arena);
    game.frames(10, &STILL);
    let before = game.pos();
    assert_eq!(before, game.me().pos);
    // Less than a tick, and not a word from the server.
    let sent = game.frame(TICK / 4.0, &WALK);
    assert_eq!(sent, []);
    let part = game.client.view().tick.fract() as f32;
    assert!(part > 0.3, "{part}");
    assert_near(game.pos(), before + vec2(part * STRIDE, 0.0));
    // A released key shows as fast: the step was not taken yet. And whoever stands does not tremble.
    for _ in 0..50 {
        game.frame(TICK / 7.0, &STILL);
        assert_eq!(game.pos(), before);
    }
}

#[test]
fn the_map_is_that_of_the_world_the_player_is_in() {
    for kind in [WorldKind::Town, WorldKind::Arena, WorldKind::Attic] {
        let mut game = Game::start(kind);
        assert_eq!(game.client.map(), Some(&game.bundle.maps[map_of(kind)]));
        assert_eq!(game.client.map_name(), Some(map_of(kind)));
        game.client.on_close();
        assert_eq!(game.client.map(), None);
        assert_eq!(game.client.map_name(), None);
    }
}

#[test]
fn half_tick_moves_half_step() {
    let mut game = Game::start(WorldKind::Arena);
    game.frame(TICK / 2.0, &WALK);
    for _ in 0..40 {
        let before = game.pos();
        game.frame(TICK / 2.0, &WALK);
        assert_near(game.pos(), before + vec2(STRIDE / 2.0, 0.0));
    }
}

#[test]
fn a_partial_step_never_shoots_or_hurts() {
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(2, &STILL);
    game.play(&inputs);
    game.update();
    let inputs = game.frames(1, &STILL);
    game.play(&inputs);
    let next = inputs[0].tick + 1;
    game.fire("mine", next, game.me().pos);

    let fire = Intent {
        buttons: SHOOT,
        ..STILL
    };
    assert_eq!(game.frame(TICK / 2.0, &fire), []);
    assert_eq!(game.client.hits(), []);
    assert_eq!(game.client.view().me.hp, 200.0);
    let sent = game.frame(TICK / 2.0, &fire);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].tick, next);
    assert_eq!(game.client.hits().len(), 1);
    assert!(game.client.view().me.hp < 200.0);
}

#[test]
fn inputs_are_sent_ahead_by_the_way_to_the_server_and_back() {
    for (trip, ticks) in [(0.0, 0), (0.1, 6)] {
        let mut game = Game::start_far_away(WorldKind::Arena, trip);
        // The world needs the tick after its last one, and another has passed by now.
        let needed = game.world.tick() + 2 + ticks;
        assert_eq!(game.frame(TICK, &WALK)[0].tick, needed + 2);
    }
}

#[test]
fn the_clock_follows_the_slack() {
    let mut game = Game::start(WorldKind::Arena);
    let mut jumps = Vec::new();
    for _ in 0..30 {
        let before = game.client.view().tick;
        let inputs = game.frame(TICK, &STILL);
        game.play(&inputs);
        let mut snapshot = game.snapshot();
        // What becomes of a player whose inputs all come too late to count.
        snapshot.slack = -18;
        snapshot.me.tick = snapshot.tick - FREEZE_AFTER;
        snapshot.frozen = true;
        game.tell(ServerMsg::Snapshot(snapshot));
        jumps.push(game.client.view().tick - before);
    }
    jumps.retain(|ticks| *ticks > 2.0);
    // Twenty ticks more than usual, and again when the first jump has not helped.
    assert!(!jumps.is_empty(), "the clock did not jump");
    assert!(jumps.iter().all(|ticks| (20.9..21.1).contains(ticks)));
    game.frame(0.0, &STILL);
    assert_eq!(game.client.view().slack, -18);
}

impl Game {
    /// Plays on until the client sends a ping. Returns its number.
    fn next_ping(&mut self) -> u32 {
        for _ in 0..61 {
            if let Some(number) = self.live_tick(true) {
                return number;
            }
        }
        panic!("no ping in a second");
    }

    /// A tick with a perfect link, or with none at all: what is sent then never arrives. Returns the
    /// number of the ping if one was sent.
    fn live_tick(&mut self, connected: bool) -> Option<u32> {
        self.now += TICK;
        let mut ping = None;
        for message in self.client.frame(self.now, &WALK) {
            match message {
                ClientMsg::Ping(number) => ping = Some(number),
                ClientMsg::Inputs { frames, .. } if connected => self.take_inputs(&frames),
                _ => {}
            }
        }
        self.world.step();
        if connected && self.world.tick().is_multiple_of(2) {
            self.update_with_slack();
        }
        ping
    }

    /// Like the server does it: what the world does not take is lost.
    fn take_inputs(&mut self, inputs: &[InputFrame]) {
        for input in inputs {
            let slack = i64::from(input.tick) - i64::from(self.world.tick()) - 1;
            self.slack = self.slack.min(slack as i16);
            let _ = self.world.push_input(ME, *input);
        }
    }

    fn update_with_slack(&mut self) {
        let mut snapshot = self.snapshot();
        snapshot.slack = std::mem::replace(&mut self.slack, i16::MAX);
        if snapshot.slack == i16::MAX {
            snapshot.slack = self.last_slack;
        }
        self.last_slack = snapshot.slack;
        self.told = snapshot.events.last().map_or(self.told, |(n, _)| *n);
        self.tell(ServerMsg::Snapshot(snapshot));
    }

    /// How many ticks it takes until the inputs count again for a second without a break. Does not
    /// wait longer than ten seconds.
    fn ticks_to_recover(&mut self) -> usize {
        const PATIENCE: usize = 600;
        let mut played = 0;
        for tick in 1..=PATIENCE {
            self.live_tick(true);
            played = if self.world.frozen(ME) { 0 } else { played + 1 };
            if played == 60 {
                return tick - 60;
            }
        }
        PATIENCE
    }
}

#[test]
fn long_pause_does_not_replay_time() {
    let mut slow = Vec::new();
    // The world goes on without the client, or the computer has slept and the world with it.
    for (secs, world_goes_on) in [5, 30, 600]
        .into_iter()
        .flat_map(|s| [(s, true), (s, false)])
    {
        for ping_on_its_way in [false, true] {
            let mut game = Game::start(WorldKind::Town);
            let ping = game.next_ping();
            if !ping_on_its_way {
                game.tell(ServerMsg::Pong(ping));
            }
            let last = game.client.view().tick as Tick;

            // What came in the meantime is read first, as `Driver` does it.
            game.now += f64::from(secs);
            if world_goes_on {
                for _ in 0..secs * 60 {
                    game.world.step();
                }
            }
            if ping_on_its_way {
                game.tell(ServerMsg::Pong(ping));
            }
            let mut sent = game.frame(0.0, &WALK);
            game.update();
            sent.extend(game.frame(0.0, &WALK));
            assert!(sent.len() <= 6, "{} inputs at once", sent.len());
            // No tick is sent twice.
            assert!(sent.iter().all(|input| input.tick > last));
            assert!(sent.is_sorted_by(|a, b| a.tick < b.tick));

            game.take_inputs(&sent);
            let ticks = game.ticks_to_recover();
            if ticks > 60 {
                slow.push((secs, world_goes_on, ping_on_its_way, ticks));
            }
            let ahead = game.client.view().tick - f64::from(game.world.tick());
            assert!((1.0..7.0).contains(&ahead), "{ahead} ticks ahead");
        }
    }
    assert_eq!(slow, [], "ticks until the inputs counted");
}

/// The client goes on all the time, and its pings are answered honestly, but late.
#[test]
fn a_stall_on_the_other_side_does_not_throw_the_clock_out() {
    let mut slow = Vec::new();
    // Only the link stands still, or the server and its world with it.
    for (secs, world_goes_on) in [2, 5, 30].into_iter().flat_map(|s| [(s, true), (s, false)]) {
        for enters_anew in [false, true] {
            // In the arena, too long without an input would be the end of the stay.
            let mut game = Game::start(if world_goes_on {
                WorldKind::Town
            } else {
                WorldKind::Arena
            });
            for _ in 0..5 {
                let ping = game.next_ping();
                game.tell(ServerMsg::Pong(ping));
            }
            let mut pings = Vec::new();
            let mut inputs = Vec::new();
            for _ in 0..secs * 60 {
                game.now += TICK;
                for message in game.client.frame(game.now, &WALK) {
                    match message {
                        ClientMsg::Ping(number) => pings.push(number),
                        ClientMsg::Inputs { frames, .. } => inputs.extend(frames),
                        _ => {}
                    }
                }
                if world_goes_on {
                    game.world.step();
                }
            }
            // Then everything arrives at once.
            for ping in pings {
                game.tell(ServerMsg::Pong(ping));
            }
            game.take_inputs(&inputs);
            game.update_with_slack();
            if enters_anew {
                game.world.leave(ME);
                game.enter();
            }
            // The client goes on for a second before it stops, and then waits for the world.
            let ticks = game.ticks_to_recover();
            if ticks > 66 {
                slow.push((secs, world_goes_on, enters_anew, ticks));
            }
        }
    }
    assert_eq!(slow, [], "ticks until the inputs counted");
}

/// Every input without an answer is kept and played again with every snapshot.
#[test]
fn inputs_do_not_pile_up_while_the_server_is_silent() {
    for kind in [WorldKind::Town, WorldKind::Arena] {
        let mut game = Game::start(kind);
        let mut sent = 0;
        for _ in 0..600 * 60 {
            game.now += TICK;
            for message in game.client.frame(game.now, &WALK) {
                if let ClientMsg::Inputs { frames, .. } = message {
                    sent += frames.len();
                }
            }
        }
        // For about the second that a link may take a rest.
        assert!((30..=90).contains(&sent), "{sent} inputs in ten minutes");
    }
}

#[test]
fn a_gap_in_the_clock_is_replayed_as_a_gap() {
    let mut game = Game::start(WorldKind::Arena);
    let before = game.frames(10, &WALK);
    // Eighteen ticks pass in one frame.
    let after = game.frame(0.3, &WALK);
    assert_eq!(after.len(), 6);
    let gap = after[0].tick - before[before.len() - 1].tick - 1;
    assert_eq!(gap, 12);
    let shown = game.whole_steps();
    let steps = (before.len() + after.len()) as f32;
    assert_near(shown, game.me().pos + vec2(steps * STRIDE, 0.0));

    // The snapshot is from before the gap, so all of it is played again.
    game.play(&before);
    game.update();
    assert_near(game.whole_steps(), shown);
    // The world has the same idea of the gap.
    game.play(&after);
    assert_near(game.me().pos, shown);
    game.update();
    assert_near(game.whole_steps(), shown);
}

#[test]
fn a_correction_fades_in_a_tenth_of_a_second() {
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(10, &STILL);
    game.play(&inputs);
    let from = game.pos();
    let to = from + vec2(0.0, -1.0);
    let mut snapshot = game.snapshot();
    snapshot.me.pos = to;
    game.tell(ServerMsg::Snapshot(snapshot));

    game.frame(0.0, &STILL);
    assert_near(game.pos(), from);
    game.frame(0.05, &STILL);
    assert_near(game.pos(), from.midpoint(to));
    game.frame(0.05, &STILL);
    assert_near(game.pos(), to);
}

#[test]
fn new_content_counts_at_once() {
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(10, &STILL);
    game.play(&inputs);
    // The world may use new content before the client has it.
    game.fire("novelty", inputs[9].tick, vec2(20.0, 20.0));
    game.frame(0.0, &STILL);
    assert_eq!(game.bullets(true), []);
    let mut content = game.bundle.clone();
    content.content.rules.player.speed_base = 2.0;
    let novelty = content.content.patterns[&PatternId("mine".to_owned())].clone();
    let patterns = &mut content.content.patterns;
    patterns.insert(PatternId("novelty".to_owned()), novelty);
    bring(&mut game.client, game.now, &content);
    game.frame(0.0, &STILL);
    assert_eq!(game.bullets(true), [vec2(20.0, 20.0)]);
    let before = game.pos();
    game.frames(30, &WALK);
    let expected = before + vec2(30.0 * STRIDE / 2.0, 0.0);
    assert_near(game.whole_steps(), expected);
    let rules = &game.client.bundle().unwrap().content.rules;
    assert_eq!(rules.player.speed_base, 2.0);
}

/// What the client does not know yet must not hurt the player, and what is still on its way may not
/// be all there will ever be.
#[test]
fn new_content_counts_once_all_of_it_is_there() {
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(3, &STILL);
    game.play(&inputs);
    game.update();
    let seen = game.frame(TICK, &STILL)[0].seen_event;

    let mut newer = game.bundle.clone();
    let novelty = newer.content.patterns[&PatternId("mine".to_owned())].clone();
    let patterns = &mut newer.content.patterns;
    patterns.insert(PatternId("novelty".to_owned()), novelty);
    for map in ["arena", "attic"] {
        newer.maps.get_mut(map).unwrap().spawn += 1.0;
    }
    let packs = cut(&newer).unwrap();
    let old = game.client.bundle().unwrap().clone();
    game.tell(list_of(&packs));
    // The world uses it already.
    game.fire("novelty", game.world.tick() + 1, vec2(20.0, 20.0));
    for pack in [numbers_of(&packs), map_pack(&packs, "arena")] {
        game.update();
        assert!(game.told > seen);
        assert_eq!(game.frame(TICK, &STILL)[0].seen_event, seen);
        assert_eq!(**game.client.bundle().unwrap(), *old);
        for part in PackPart::split(pack) {
            game.tell(ServerMsg::Part(part));
        }
    }
    // The player is still where the old rules have put it, and what hurts there would be a surprise.
    assert_eq!(game.frame(TICK, &STILL)[0].seen_event, seen);
    let known = game.client.bundle().unwrap();
    assert!(known.content == newer.content);
    // Nobody meets the attic here.
    newer.maps.remove("attic");
    assert!(known.maps == newer.maps);
    game.update();
    assert_eq!(game.frame(TICK, &STILL)[0].seen_event, game.told);
}

#[test]
fn a_message_that_is_too_large_is_not_read() {
    let died = |name| {
        encode(&ServerMsg::Died(DeathReport {
            killer: "x".repeat(name),
            ..report()
        }))
    };
    let others = died(MAX_SERVER_MESSAGE).len() - MAX_SERVER_MESSAGE;
    let longest = MAX_SERVER_MESSAGE - others;
    let mut client = Client::new("owner".to_owned());
    client.on_open();
    let refused = client.on_message(0.0, &died(longest + 1));
    let size = MAX_SERVER_MESSAGE + 1;
    assert_eq!(refused, Err(DecodeError::TooLarge(size)));
    assert_eq!(client.view().screen, Screen::Connecting);
    assert_eq!(client.on_message(0.0, &died(longest)), Ok(()));
    assert!(matches!(client.view().screen, Screen::Dead(_)));
}

/// Nobody can play in a world that cannot be shown.
#[test]
fn the_characters_show_when_the_first_packs_are_there() {
    let list = || ServerMsg::Welcome {
        characters: Vec::new(),
    };
    let bundle = bundle();
    let packs = cut(&bundle).unwrap();
    let first = &in_turn(&packs)[..3];
    let mut client = Client::new("owner".to_owned());
    // What is known from the last connection may be out of date.
    for _ in 0..2 {
        client.on_open();
        // No server tells it that early.
        hear(&mut client, list()).unwrap();
        assert_eq!(client.view().screen, Screen::Connecting);
        hear(&mut client, list_of(&packs)).unwrap();
        for pack in first {
            let is_missing = asks(&mut client).contains(&want(pack));
            if is_missing {
                assert_eq!(client.view().screen, Screen::Connecting);
                hear_pack(&mut client, pack);
            }
        }
        assert_eq!(client.view().screen, Screen::Characters(Vec::new()));
        let maps = &client.bundle().unwrap().maps;
        assert!(maps.keys().eq(["town"]));
        // Newer content takes nobody away from the list.
        let mut newer = bundle.clone();
        newer.content.rules.player.speed_base = 2.0;
        hear(&mut client, list_of(&cut(&newer).unwrap())).unwrap();
        hear(&mut client, list()).unwrap();
        assert_eq!(client.view().screen, Screen::Characters(Vec::new()));
        client.on_close();
        assert_eq!(client.view().screen, Screen::ServerDown);
    }
}

/// A connection that has just begun, and what comes over it.
fn open() -> Client {
    let mut client = Client::new("owner".to_owned());
    client.on_open();
    client
}

/// What the client wants done on its shelf stays undone.
fn tell(client: &mut Client, message: ServerMsg) -> Result<(), DecodeError> {
    client.on_message(0.0, &encode(&message))
}

/// The same with a shelf that is empty.
fn hear(client: &mut Client, message: ServerMsg) -> Result<(), DecodeError> {
    let heard = tell(client, message);
    find_nothing(client);
    heard
}

/// Every `Look` finds nothing, and nothing else is done.
fn find_nothing(client: &mut Client) {
    for hash in looks(&client.shelf_asks()) {
        client.on_shelf(hash, None);
    }
}

fn looks(asks: &[ShelfAsk]) -> Vec<PackHash> {
    let looks = asks.iter().filter_map(|ask| match ask {
        ShelfAsk::Look(hash) => Some(*hash),
        _ => None,
    });
    looks.collect()
}

fn hear_pack(client: &mut Client, pack: &Pack) {
    for part in PackPart::split(pack) {
        hear(client, ServerMsg::Part(part)).unwrap();
    }
}

/// Plays a server that has `packs` until the client wants nothing more. Returns what it has sent.
fn serve(client: &mut Client, packs: &[Pack]) -> Vec<ClientMsg> {
    let mut sent = Vec::new();
    loop {
        let asks = asks(client);
        if asks.is_empty() {
            return sent;
        }
        for pack in packs.iter().filter(|pack| asks.contains(&want(pack))) {
            hear_pack(client, pack);
        }
        sent.extend(asks);
    }
}

/// A client without a shelf that has every pack of `packs`, in no world.
fn full(packs: &[Pack]) -> Client {
    let mut client = open();
    hear(&mut client, list_of(packs)).unwrap();
    serve(&mut client, packs);
    client
}

fn numbers_of(packs: &[Pack]) -> &Pack {
    &packs[0]
}

fn map_pack<'a>(packs: &'a [Pack], map: &str) -> &'a Pack {
    let kind = PackKind::Map(map.to_owned());
    packs.iter().find(|pack| pack.info.kind == kind).unwrap()
}

fn go_to(client: &mut Client, world: WorldKind) {
    let SocketEvent::Message(enter) = enter_world(&bundle(), world) else {
        panic!("not a message");
    };
    client.on_message(0.0, &enter).unwrap();
}

/// What the next frame sends for the content.
fn asks(client: &mut Client) -> Vec<ClientMsg> {
    let mut sent = client.frame(0.0, &STILL);
    sent.retain(is_about_packs);
    sent
}

fn want(pack: &Pack) -> ClientMsg {
    ClientMsg::Want(pack.info.hash)
}

fn have(pack: &Pack) -> ClientMsg {
    ClientMsg::Have(pack.info.hash)
}

#[test]
fn the_first_packs_are_wanted_one_after_another() {
    let bundle = bundle();
    let packs = cut(&bundle).unwrap();
    let mut client = open();
    let characters = Vec::new();
    hear(&mut client, ServerMsg::Welcome { characters }).unwrap();
    assert_eq!(asks(&mut client), []);
    hear(&mut client, list_of(&packs)).unwrap();
    let turns = in_turn(&packs);
    assert_eq!(asks(&mut client), [want(turns[0])]);
    for (i, pack) in turns.iter().enumerate() {
        let mut parts = PackPart::split(pack);
        let last = parts.pop().unwrap();
        for part in parts {
            hear(&mut client, ServerMsg::Part(part)).unwrap();
        }
        assert_eq!(asks(&mut client), []);
        assert_eq!(client.view().screen == Screen::Connecting, i < 3);
        hear(&mut client, ServerMsg::Part(last)).unwrap();
        let next = turns.get(i + 1).map(|pack| want(pack));
        let expected: Vec<_> = [have(pack)].into_iter().chain(next).collect();
        assert_eq!(asks(&mut client), expected);
        assert_eq!(client.wanted() as usize, turns.len().min(i + 2));
    }
    assert!(**client.bundle().unwrap() == bundle);
}

/// Whatever the order in which the shelf answers.
#[test]
fn what_the_shelf_has_is_not_wanted() {
    let bundle = bundle();
    let packs = cut(&bundle).unwrap();
    for backwards in [false, true] {
        let mut client = open();
        tell(&mut client, list_of(&packs)).unwrap();
        let shelf_asks = client.shelf_asks();
        let hashes = Vec::from_iter(packs.iter().map(|pack| pack.info.hash));
        assert_eq!(shelf_asks[0], ShelfAsk::Keep(hashes.clone()));
        assert_eq!(looks(&shelf_asks), hashes);
        assert_eq!(client.shelf_asks(), []);
        let mut answers = Vec::from_iter(&packs);
        if backwards {
            answers.reverse();
        }
        for pack in answers {
            // Nobody knows yet whether it is missing.
            client.on_shelf(pack.info.hash, Some(pack.packed.clone()));
        }
        let mut sent = asks(&mut client);
        sent.sort_by_key(|message| packs.iter().position(|pack| *message == have(pack)));
        assert_eq!(sent, Vec::from_iter(packs.iter().map(have)));
        assert_eq!(client.wanted(), 0);
        // What came from there need not go back.
        assert_eq!(client.shelf_asks(), []);
        let characters = Vec::new();
        tell(&mut client, ServerMsg::Welcome { characters }).unwrap();
        assert_eq!(client.view().screen, Screen::Characters(Vec::new()));
        assert!(**client.bundle().unwrap() == bundle);
    }
}

/// Regression guard: the shelf forgot what only the last list names, and looked for packs of the first.
#[test]
fn of_two_lists_at_once_the_shelf_hears_only_of_the_last() {
    let old = cut(&small_bundle()).unwrap();
    let mut newer = small_bundle();
    newer.content.rules.player.speed_base = 2.0;
    let new = cut(&newer).unwrap();
    let turns = in_turn(&old);
    let mut client = open();
    hear(&mut client, list_of(&old)).unwrap();
    hear_pack(&mut client, turns[0]);
    hear_pack(&mut client, turns[1]);
    for part in PackPart::split(turns[2]) {
        tell(&mut client, ServerMsg::Part(part)).unwrap();
    }
    tell(&mut client, list_of(&old)).unwrap();
    tell(&mut client, list_of(&new)).unwrap();
    // Only the numbers differ. What has come from the server is not lost for that.
    let hashes = new.iter().map(|pack| pack.info.hash).collect();
    let put = ShelfAsk::Put(turns[2].info.hash, turns[2].packed.clone());
    let look = |pack: &Pack| ShelfAsk::Look(pack.info.hash);
    let [arena, attic] = ["arena", "attic"].map(|map| look(map_pack(&new, map)));
    let expected = [
        put,
        ShelfAsk::Keep(hashes),
        look(numbers_of(&new)),
        arena,
        attic,
    ];
    assert_eq!(client.shelf_asks(), expected);
}

/// A slow shelf would otherwise cost a download, and what comes first must not wait for a pack that
/// could have come later.
#[test]
fn nothing_is_wanted_before_the_shelf_has_answered() {
    let packs = cut(&small_bundle()).unwrap();
    let turns = in_turn(&packs);
    let mut client = open();
    tell(&mut client, list_of(&packs)).unwrap();
    for pack in turns[1..].iter().rev() {
        client.on_shelf(pack.info.hash, None);
        assert_eq!(asks(&mut client), []);
    }
    client.on_shelf(turns[0].info.hash, None);
    assert_eq!(asks(&mut client), [want(turns[0])]);
    // Nobody has asked for these answers.
    client.on_shelf(turns[1].info.hash, Some(turns[1].packed.clone()));
    client.on_shelf(PackHash([7; 32]), Some(vec![1, 2, 3]));
    assert_eq!(asks(&mut client), []);
}

#[test]
fn a_damaged_pack_of_the_shelf_is_wanted_again() {
    let packs = cut(&small_bundle()).unwrap();
    let town = map_pack(&packs, "town");
    let mut damaged = town.packed.clone();
    *damaged.last_mut().unwrap() ^= 1;
    let other = map_pack(&packs, "attic").packed.clone();
    for wrong in [damaged, other, Vec::new()] {
        let mut client = open();
        tell(&mut client, list_of(&packs)).unwrap();
        for pack in &packs {
            let right = pack.info != town.info;
            let found = if right { &pack.packed } else { &wrong };
            client.on_shelf(pack.info.hash, Some(found.clone()));
        }
        let sent = asks(&mut client);
        assert!(sent.contains(&want(town)) && !sent.contains(&have(town)));
        assert_eq!(client.wanted(), 1);
        client.shelf_asks();
        for part in PackPart::split(town) {
            tell(&mut client, ServerMsg::Part(part)).unwrap();
        }
        assert_eq!(asks(&mut client), [have(town)]);
        // The good one takes the place of the other.
        let put = ShelfAsk::Put(town.info.hash, town.packed.clone());
        assert_eq!(client.shelf_asks(), [put]);
        assert!(**client.bundle().unwrap() == small_bundle());
    }
}

#[test]
fn a_pack_from_the_server_goes_to_the_shelf() {
    let packs = cut(&bundle()).unwrap();
    let mut client = open();
    hear(&mut client, list_of(&packs)).unwrap();
    for pack in in_turn(&packs) {
        let mut put = Vec::new();
        for part in PackPart::split(pack) {
            assert_eq!(put, []);
            tell(&mut client, ServerMsg::Part(part)).unwrap();
            put = client.shelf_asks();
        }
        let [ShelfAsk::Put(hash, packed)] = &put[..] else {
            panic!("{} asks", put.len());
        };
        assert_eq!(*hash, pack.info.hash);
        assert_eq!(PackHash::of(packed), *hash);
    }
}

#[test]
fn the_other_maps_come_in_the_background_in_town() {
    let packs = cut(&small_bundle()).unwrap();
    let mut client = open();
    hear(&mut client, list_of(&packs)).unwrap();
    for pack in &in_turn(&packs)[..3] {
        hear_pack(&mut client, pack);
    }
    let [arena, attic] = ["arena", "attic"].map(|map| map_pack(&packs, map));
    // It need not go to town for that.
    assert_eq!(asks(&mut client).last(), Some(&want(arena)));
    go_to(&mut client, WorldKind::Town);
    assert_eq!(asks(&mut client), []);
    hear_pack(&mut client, arena);
    assert_eq!(asks(&mut client), [have(arena), want(attic)]);
    hear_pack(&mut client, attic);
    assert_eq!(asks(&mut client), [have(attic)]);
    assert!(**client.bundle().unwrap() == small_bundle());
}

#[test]
fn outside_the_town_nothing_is_wanted_in_the_background() {
    let mut newer = small_bundle();
    newer.content.rules.player.speed_base = 2.0;
    for map in newer.maps.values_mut() {
        map.spawn += 1.0;
    }
    let (old, new) = (cut(&small_bundle()).unwrap(), cut(&newer).unwrap());
    let [town, arena, attic] = ["town", "arena", "attic"].map(|map| map_pack(&new, map));
    let mut client = full(&old);
    go_to(&mut client, WorldKind::Arena);
    hear(&mut client, list_of(&new)).unwrap();
    let sent = serve(&mut client, &new);
    let wants = sent.iter().filter(|m| matches!(m, ClientMsg::Want(_)));
    // Where the character is comes before where it will go next.
    let expected = [want(numbers_of(&new)), want(arena), want(town)];
    assert!(wants.eq(&expected), "{sent:?}");
    assert!(!client.bundle().unwrap().maps.contains_key("attic"));
    go_to(&mut client, WorldKind::Town);
    assert_eq!(asks(&mut client), [want(attic)]);
}

fn awaited(map: &str) -> ServerMsg {
    ServerMsg::Awaited {
        map: map.to_owned(),
    }
}

fn loading(map: &str, percent: u8) -> Screen {
    Screen::Loading {
        map: map.to_owned(),
        percent,
    }
}

/// Two parts that are equally long.
fn halves(pack: &Pack) -> [ServerMsg; 2] {
    let middle = pack.packed.len().div_ceil(2);
    let part = |start: usize, bytes: &[u8]| {
        ServerMsg::Part(PackPart {
            pack: pack.info.hash,
            total: pack.info.bytes,
            start: start as u32,
            bytes: bytes.to_vec(),
        })
    };
    let (first, second) = pack.packed.split_at(middle);
    [part(0, first), part(middle, second)]
}

#[test]
fn an_awaited_map_is_wanted_first_and_shows_its_progress() {
    let packs = cut(&small_bundle()).unwrap();
    let [arena, attic] = ["arena", "attic"].map(|map| map_pack(&packs, map));
    let mut client = open();
    hear(&mut client, list_of(&packs)).unwrap();
    for pack in &in_turn(&packs)[..3] {
        hear_pack(&mut client, pack);
    }
    go_to(&mut client, WorldKind::Town);
    assert_eq!(asks(&mut client).last(), Some(&want(arena)));

    hear(&mut client, awaited("attic")).unwrap();
    assert_eq!(client.view().screen, loading("attic", 0));
    assert_eq!(asks(&mut client), [want(attic)]);
    let [first, second] = halves(attic);
    hear(&mut client, first).unwrap();
    assert_eq!(client.view().screen, loading("attic", 50));
    // It may be told again. The server has been asked already.
    hear(&mut client, awaited("attic")).unwrap();
    assert_eq!(client.view().screen, loading("attic", 50));
    assert_eq!(asks(&mut client), []);
    hear(&mut client, second).unwrap();
    assert_eq!(client.view().screen, loading("attic", 100));
    assert_eq!(asks(&mut client), [have(attic)]);
    go_to(&mut client, WorldKind::Attic);
    assert_eq!(client.view().screen, Screen::World);
    assert!(client.map().is_some());
}

#[test]
fn an_awaited_map_that_is_there_is_confirmed_again() {
    let packs = cut(&small_bundle()).unwrap();
    let mut client = full(&packs);
    go_to(&mut client, WorldKind::Town);
    hear(&mut client, awaited("arena")).unwrap();
    let arena = map_pack(&packs, "arena");
    assert_eq!(asks(&mut client), [have(arena)]);
    assert_eq!(client.view().screen, loading("arena", 100));
}

/// Nothing can hurt the character between two worlds, and it can do nothing there.
#[test]
fn whoever_waits_for_a_map_is_in_no_world() {
    let mut game = Game::start(WorldKind::Town);
    game.tell(awaited("arena"));
    assert_eq!(game.frames(10, &WALK), []);
    assert_eq!(game.client.view().screen, loading("arena", 100));
    assert_eq!((game.client.you(), game.client.map()), (None, None));
    // The player may think better of it.
    assert!(game.client.on_ask(game.now, &ClientMsg::ToMenu));
    game.tell(ServerMsg::Welcome {
        characters: Vec::new(),
    });
    assert_eq!(game.client.view().screen, Screen::Characters(Vec::new()));
}

/// The content has changed while the characters were shown, and somebody plays before the new town is
/// there.
#[test]
fn a_map_may_be_awaited_from_the_list_of_characters() {
    let (old, mut newer) = (cut(&small_bundle()).unwrap(), small_bundle());
    newer.maps.get_mut("town").unwrap().spawn += 1.0;
    let new = cut(&newer).unwrap();
    let town = map_pack(&new, "town");
    let mut client = full(&old);
    let characters = Vec::new();
    hear(&mut client, ServerMsg::Welcome { characters }).unwrap();
    hear(&mut client, list_of(&new)).unwrap();
    assert!(client.on_ask(0.0, &ClientMsg::Play { id: 1 }));
    hear(&mut client, awaited("town")).unwrap();
    assert_eq!(client.view().screen, loading("town", 0));
    assert_eq!(asks(&mut client).last(), Some(&want(town)));
    let [first, _] = halves(town);
    hear(&mut client, first).unwrap();
    assert_eq!(client.view().screen, loading("town", 50));

    // And once more. What is left of the pack does not come any more.
    newer.content.rules.player.speed_base = 2.0;
    let newest = cut(&newer).unwrap();
    hear(&mut client, list_of(&newest)).unwrap();
    hear(&mut client, awaited("town")).unwrap();
    assert_eq!(client.view().screen, loading("town", 0));
    serve(&mut client, &newest);
    assert_eq!(client.view().screen, loading("town", 100));
    assert!(**client.bundle().unwrap() == newer);
}

/// Half of the arena, all of the attic, the rest of the arena.
#[test]
fn an_urgent_pack_interrupts_one_of_the_background_and_both_end_whole() {
    let packs = cut(&small_bundle()).unwrap();
    let [arena, attic] = ["arena", "attic"].map(|map| map_pack(&packs, map));
    for other_is_urgent_too in [false, true] {
        let mut client = open();
        hear(&mut client, list_of(&packs)).unwrap();
        for pack in &in_turn(&packs)[..3] {
            hear_pack(&mut client, pack);
        }
        go_to(&mut client, WorldKind::Town);
        if other_is_urgent_too {
            hear(&mut client, awaited("arena")).unwrap();
        }
        assert_eq!(asks(&mut client).last(), Some(&want(arena)));
        let [first, second] = halves(arena);
        hear(&mut client, first).unwrap();
        if other_is_urgent_too {
            // The player has turned back.
            go_to(&mut client, WorldKind::Town);
        }
        hear(&mut client, awaited("attic")).unwrap();
        assert_eq!(asks(&mut client), [want(attic)]);
        hear_pack(&mut client, attic);
        assert_eq!(asks(&mut client), [have(attic)]);
        go_to(&mut client, WorldKind::Attic);
        go_to(&mut client, WorldKind::Town);
        // It is still on its way, and goes on from where it stopped.
        assert_eq!(asks(&mut client), []);
        hear(&mut client, second).unwrap();
        assert_eq!(asks(&mut client), [have(arena)]);
        assert!(**client.bundle().unwrap() == small_bundle());
    }
}

/// The server sends it because of a wish that has crossed the list, and stops when it hears that the
/// client has the pack. What is on its way by then still comes.
#[test]
fn a_pack_that_the_shelf_has_after_all_may_come_by_halves() {
    let old = cut(&small_bundle()).unwrap();
    let mut newer = small_bundle();
    newer.content.rules.player.speed_base = 2.0;
    let new = cut(&newer).unwrap();
    let common = &old[1];
    assert_eq!(common.info, new[1].info);
    for rest_comes in [false, true] {
        let mut client = open();
        hear(&mut client, list_of(&old)).unwrap();
        hear_pack(&mut client, &old[0]);
        assert_eq!(asks(&mut client).last(), Some(&want(common)));
        tell(&mut client, list_of(&new)).unwrap();
        let [first, second] = halves(common);
        tell(&mut client, first).unwrap();
        for hash in looks(&client.shelf_asks()) {
            let found = (hash == common.info.hash).then(|| common.packed.clone());
            client.on_shelf(hash, found);
        }
        if rest_comes {
            tell(&mut client, second).unwrap();
        }
        let sent = serve(&mut client, &new);
        let about_it = |m: &&ClientMsg| **m == have(common) || **m == want(common);
        assert!(sent.iter().filter(about_it).eq([&have(common)]));
        assert!(**client.bundle().unwrap() == newer);
    }
}

#[test]
fn after_one_map_has_changed_only_it_and_the_numbers_are_wanted() {
    let (old, mut newer) = (cut(&bundle()).unwrap(), bundle());
    newer.content.rules.player.speed_base = 2.0;
    newer.maps.get_mut("attic").unwrap().spawn += 1.0;
    let new = cut(&newer).unwrap();
    let [numbers, attic] = [numbers_of(&new), map_pack(&new, "attic")];
    for again in [false, true] {
        let mut client = full(&old);
        if again {
            // What the last connection has brought counts on this one.
            client.on_close();
            client.on_open();
        }
        tell(&mut client, list_of(&new)).unwrap();
        // Nor does the shelf have to be asked for the rest.
        let sought = looks(&client.shelf_asks());
        assert_eq!(sought, [numbers.info.hash, attic.info.hash]);
        sought.iter().for_each(|hash| client.on_shelf(*hash, None));
        let sent = serve(&mut client, &new);
        let wants = sent.iter().filter(|m| matches!(m, ClientMsg::Want(_)));
        assert!(wants.eq(&[want(numbers), want(attic)]), "{sent:?}");
        // With a new list, the server has forgotten what was there.
        for pack in &new {
            let times = sent.iter().filter(|m| **m == have(pack)).count();
            assert_eq!(times, 1);
        }
        assert!(**client.bundle().unwrap() == newer);
    }
}

#[test]
fn nothing_is_brought_twice_by_the_next_connection() {
    let packs = cut(&small_bundle()).unwrap();
    let mut client = full(&packs);
    let bundle = client.bundle().unwrap().clone();
    client.on_close();
    client.on_open();
    // It may all be out of date, so nobody can play yet.
    let characters = Vec::new();
    hear(&mut client, ServerMsg::Welcome { characters }).unwrap();
    assert_eq!(client.view().screen, Screen::Connecting);
    assert_eq!(asks(&mut client), []);
    hear(&mut client, list_of(&packs)).unwrap();
    assert_eq!(client.view().screen, Screen::Characters(Vec::new()));
    assert_eq!(asks(&mut client), Vec::from_iter(packs.iter().map(have)));
    assert_eq!(client.wanted(), 0);
    // Whoever draws it need not load it again.
    assert!(Arc::ptr_eq(client.bundle().unwrap(), &bundle));
}

#[test]
fn a_part_nobody_asked_for_ends_the_connection() {
    let packs = cut(&small_bundle()).unwrap();
    let first_of = |pack| ServerMsg::Part(PackPart::split(pack).remove(0));
    let error = Err(PartError::OtherPack.into());
    assert_eq!(hear(&mut open(), first_of(&packs[0])), error);
    let mut client = open();
    hear(&mut client, list_of(&packs)).unwrap();
    // It is on the list, but its turn has not come.
    assert_eq!(hear(&mut client, first_of(&packs[1])), error);
}

/// Nobody has to hold more than the list has promised.
#[test]
fn a_pack_is_as_long_as_the_list_says() {
    let packs = cut(&small_bundle()).unwrap();
    let mut client = open();
    hear(&mut client, list_of(&packs)).unwrap();
    let mut part = PackPart::split(&packs[0]).remove(0);
    let listed = part.total;
    part.total += 1;
    let total = part.total;
    let error = PartError::NotAsListed { total, listed };
    assert_eq!(hear(&mut client, ServerMsg::Part(part)), Err(error.into()));
}

#[test]
fn content_that_is_not_sound_is_an_error() {
    let packs = cut(&small_bundle()).unwrap();
    let bad_list = hear(&mut open(), list_of(&packs[1..]));
    assert_eq!(bad_list, Err(PackError::BadList.into()));

    let mut bundle = small_bundle();
    bundle.maps.get_mut("town").unwrap().tiles.clear();
    let packs = cut(&bundle).unwrap();
    let mut client = open();
    hear(&mut client, list_of(&packs)).unwrap();
    hear_pack(&mut client, &packs[0]);
    hear_pack(&mut client, &packs[1]);
    let mut parts = PackPart::split(map_pack(&packs, "town")).into_iter();
    let heard = parts.try_for_each(|part| hear(&mut client, ServerMsg::Part(part)));
    let unsound = PackError::Unsound("a map has unsound tiles");
    assert_eq!(heard, Err(unsound.into()));
}

/// The client has asked for a pack just before it hears of newer content.
#[test]
fn a_pack_of_an_old_list_does_not_reach_the_bundle() {
    let old = cut(&small_bundle()).unwrap();
    let mut newer = small_bundle();
    newer.content.rules.player.speed_base = 2.0;
    newer.maps.get_mut("town").unwrap().spawn += 1.0;
    let new = cut(&newer).unwrap();
    assert_ne!(old[0].info.hash, new[0].info.hash);

    // At every step of the first download.
    for (there, late) in in_turn(&old).into_iter().enumerate() {
        let mut client = open();
        hear(&mut client, list_of(&old)).unwrap();
        for pack in &in_turn(&old)[..there] {
            hear_pack(&mut client, pack);
        }
        let [first, second] = halves(late);
        hear(&mut client, first).unwrap();
        asks(&mut client);
        hear(&mut client, list_of(&new)).unwrap();
        let is_listed = new.iter().any(|pack| pack.info == late.info);
        if !is_listed {
            tell(&mut client, second).unwrap();
            assert_eq!(client.shelf_asks(), []);
        }
        let sent = serve(&mut client, &new);
        assert_eq!(sent.contains(&have(late)), is_listed);
        assert!(**client.bundle().unwrap() == newer);
        if !is_listed {
            // Or all of it comes only now.
            hear_pack(&mut client, late);
            assert_eq!(asks(&mut client), []);
            assert!(**client.bundle().unwrap() == newer);
        }
    }
}

/// The server hears of the wish only after it has told of the new list, so the pack comes without being
/// asked for again. At whatever moment that is, and even if it then comes twice.
#[test]
fn a_want_that_crosses_a_new_list_naming_the_same_pack_does_no_harm() {
    let old = cut(&small_bundle()).unwrap();
    let mut newer = small_bundle();
    newer.content.rules.player.speed_base = 2.0;
    let new = cut(&newer).unwrap();
    let turns = in_turn(&new);
    for (there, crossing) in turns.iter().enumerate().skip(1) {
        assert!(old.iter().any(|pack| pack.info == crossing.info));
        // The shelf may answer before all parts, between them and after them.
        for answered in 0..3 {
            let mut client = open();
            hear(&mut client, list_of(&old)).unwrap();
            for pack in &in_turn(&old)[..there] {
                hear_pack(&mut client, pack);
            }
            assert_eq!(asks(&mut client).last(), Some(&want(crossing)));
            tell(&mut client, list_of(&new)).unwrap();
            for (i, half) in halves(crossing).into_iter().enumerate() {
                if i == answered {
                    find_nothing(&mut client);
                }
                tell(&mut client, half).unwrap();
            }
            find_nothing(&mut client);
            let sent = serve(&mut client, &new);
            assert!(sent.contains(&have(crossing)));
            assert!(!sent.contains(&want(crossing)));
            hear_pack(&mut client, crossing);
            assert_eq!(asks(&mut client), []);
            assert!(**client.bundle().unwrap() == newer);
        }
    }
}

/// What comes between two frames is heard before anything is sent. By then the server has other packs,
/// and what the client has of the old ones, it asks for again.
#[test]
fn what_was_not_sent_before_a_new_list_is_not_sent_at_all() {
    let old = cut(&small_bundle()).unwrap();
    let mut newer = small_bundle();
    newer.content.rules.player.speed_base = 2.0;
    let new = cut(&newer).unwrap();
    assert_ne!(old[0].info, new[0].info);
    assert_eq!(old[1].info, new[1].info);

    // From two lists in a row to a download that was over.
    for there in 0..=old.len() {
        let mut client = open();
        hear(&mut client, list_of(&old)).unwrap();
        for pack in &in_turn(&old)[..there] {
            hear_pack(&mut client, pack);
        }
        hear(&mut client, list_of(&new)).unwrap();
        // What is there has to be looked at with the new numbers first.
        assert_eq!(asks(&mut client), [want(&new[0])], "{there} packs");
        hear_pack(&mut client, &new[0]);
        let sent = serve(&mut client, &new);
        for pack in &new {
            let times = sent.iter().filter(|m| **m == have(pack)).count();
            assert_eq!(times, 1, "{there} packs");
        }
        assert!(**client.bundle().unwrap() == newer);
    }
}

/// With a new list, the server drops what is left of a pack. If the pack is on that list too, it comes
/// again from its beginning.
#[test]
fn a_pack_that_a_new_list_has_broken_off_begins_again() {
    let old = cut(&bundle()).unwrap();
    let mut newer = bundle();
    newer.content.rules.player.speed_base = 2.0;
    let new = cut(&newer).unwrap();
    assert_eq!(old[1].info, new[1].info);
    let parts = PackPart::split(&old[1]);
    assert!(parts.len() > 1);

    let mut client = open();
    hear(&mut client, list_of(&old)).unwrap();
    hear_pack(&mut client, &old[0]);
    hear(&mut client, ServerMsg::Part(parts[0].clone())).unwrap();
    hear(&mut client, list_of(&new)).unwrap();
    assert!(serve(&mut client, &new).contains(&want(&new[1])));
    assert!(**client.bundle().unwrap() == newer);
}

#[test]
fn half_a_pack_is_forgotten_with_its_connection() {
    let packs = cut(&small_bundle()).unwrap();
    let town = map_pack(&packs, "town");
    let mut client = open();
    hear(&mut client, list_of(&packs)).unwrap();
    for pack in &in_turn(&packs)[..2] {
        hear_pack(&mut client, pack);
    }
    let [first, second] = halves(town);
    hear(&mut client, first).unwrap();
    client.on_close();
    client.on_open();
    tell(&mut client, list_of(&packs)).unwrap();
    let shelf_asks = client.shelf_asks();
    assert!(
        !shelf_asks
            .iter()
            .any(|ask| matches!(ask, ShelfAsk::Put(..)))
    );
    looks(&shelf_asks)
        .iter()
        .for_each(|hash| client.on_shelf(*hash, None));
    let whole = Vec::from_iter(packs[..2].iter().map(have));
    assert_eq!(asks(&mut client), [whole, vec![want(town)]].concat());
    // Its end does not fit the half of the last connection.
    let middle = town.packed.len().div_ceil(2) as u32;
    let error = PartError::OutOfOrder {
        start: middle,
        known: 0,
    };
    assert_eq!(tell(&mut client, second), Err(error.into()));
    assert_eq!(client.shelf_asks(), []);
}

#[test]
fn what_was_to_be_asked_for_ends_with_the_connection() {
    let packs = cut(&small_bundle()).unwrap();
    let mut client = open();
    hear(&mut client, list_of(&packs)).unwrap();
    client.on_close();
    assert_eq!(asks(&mut client), []);
    client.on_open();
    assert_eq!(asks(&mut client), []);
    // Nor has the new connection asked for anything.
    let part = ServerMsg::Part(PackPart::split(&packs[0]).remove(0));
    assert_eq!(hear(&mut client, part), Err(PartError::OtherPack.into()));
}

// --- Bullets -------------------------------------------------------------------------------------

impl Game {
    /// An event as if an enemy had fired: `World::inject` is only for the tests of the bot.
    fn fire(&mut self, pattern: &str, tick: Tick, origin: Vec2) {
        let shot = shot(self.told + 1, pattern, tick, origin);
        self.announce(CombatEvent::Fire(shot));
    }

    fn announce(&mut self, event: CombatEvent) {
        self.told += 1;
        let mut snapshot = self.snapshot();
        snapshot.events = vec![(self.told, event)];
        // The way into the game is over for this player.
        snapshot.me.resumed_event = 0;
        self.tell(ServerMsg::Snapshot(snapshot));
    }

    fn bullets(&self, hostile: bool) -> Vec<Vec2> {
        let bullets = self.client.view().bullets.iter();
        let bullets = bullets.filter(|b| b.hostile == hostile);
        bullets.map(|b| b.pos).collect()
    }
}

const ENEMY: EntityId = EntityId(900);

fn shot(seq: u32, pattern: &str, tick: Tick, origin: Vec2) -> Emission {
    Emission {
        seq,
        enemy: ENEMY,
        tick,
        origin,
        angle: Angle(0),
        pattern: PatternId(pattern.to_owned()),
        speed_mul: 1.0,
    }
}

#[test]
fn a_newcomer_sees_what_is_in_the_air() {
    let mut game = Game::start(WorldKind::Arena);
    let (now, me) = (game.world.tick(), game.me().clone());
    let shot = shot(40, "mouse_ring", now - 30, me.pos + vec2(0.0, -8.0));
    game.tell(ServerMsg::Enter {
        world: WorldKind::Arena,
        map: map_of(WorldKind::Arena).to_owned(),
        tick: now,
        you: ME,
        state: me,
        character: starter(&game.bundle),
        events: vec![CombatEvent::Fire(shot)],
        // The rest is over.
        seen_event: 57,
    });
    let inputs = game.frame(TICK, &STILL);
    assert_eq!(game.bullets(true).len(), 16);
    assert!(inputs.iter().all(|input| input.seen_event == 57));
}

#[test]
fn a_dead_enemy_takes_its_bullets_along() {
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(5, &STILL);
    game.play(&inputs);
    let (tick, origin) = (game.world.tick(), game.me().pos + vec2(0.0, -8.0));
    game.fire("mouse_ring", tick, origin);
    game.frame(TICK, &STILL);
    assert_eq!(game.bullets(true).len(), 16);
    // Another one lives on.
    let died = |enemy| CombatEvent::EnemyDied { enemy, tick };
    game.announce(died(EntityId(901)));
    game.frame(TICK, &STILL);
    assert_eq!(game.bullets(true).len(), 16);
    game.announce(died(ENEMY));
    game.frame(TICK, &STILL);
    assert_eq!(game.bullets(true), []);
}

#[test]
fn enemy_bullets_fly_on_the_tick_of_the_client() {
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(5, &STILL);
    game.play(&inputs);
    let origin = game.me().pos + vec2(0.0, -8.0);
    let start = inputs[inputs.len() - 1].tick + 3;
    game.fire("mouse_ring", start, origin);
    for _ in 0..12 {
        game.frame(TICK / 4.0, &STILL);
        let tick = game.client.view().tick;
        let bullets = game.bullets(true);
        if tick < f64::from(start) {
            assert_eq!(bullets, []);
        } else {
            assert_eq!(bullets.len(), 16);
            let flown = 4.0 * (tick - f64::from(start)) as f32 / 60.0;
            assert_near(bullets[0], origin + vec2(flown, 0.0));
        }
    }
    assert!(game.client.view().tick >= f64::from(start));
}

#[test]
fn a_hit_is_told_once_and_only_as_first_predicted() {
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(5, &STILL);
    game.play(&inputs);
    let start = inputs[inputs.len() - 1].tick + 2;
    game.fire("dart", start, game.me().pos + vec2(-0.6, 0.0));
    let mut hits = Vec::new();
    for _ in 0..20 {
        let inputs = game.frame(TICK, &STILL);
        assert_eq!(inputs[0].seen_event, 1);
        let news = game.client.hits().to_vec();
        // Everything since the shot is played again, and none of it is news.
        let mut snapshot = game.snapshot();
        snapshot.me.resumed_event = 0;
        snapshot.events.clear();
        game.tell(ServerMsg::Snapshot(snapshot));
        assert_eq!(game.client.hits(), news);
        hits.extend(news);
    }
    let [(tick, hit)] = hits[..] else {
        panic!("one hit expected, got {hits:?}");
    };
    // The gap of 0.1 closes at 4 tiles a second.
    assert_eq!((tick, hit.emission, hit.index), (start + 2, 1, 0));
    assert_eq!(game.client.view().me.hp.floor(), 175.0);
    assert_eq!(game.bullets(true), [], "a bullet that has hit is gone");
}

#[test]
fn a_replay_judges_inputs_by_what_was_known_when_they_were_sent() {
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(5, &STILL);
    game.play(&inputs);
    let later = game.frames(20, &STILL);
    // News of a bullet that has flown over the player in the meantime.
    game.fire("dart", later[0].tick, game.me().pos + vec2(-0.6, 0.0));
    game.frame(0.0, &STILL);
    assert_eq!(game.client.view().me.hp, 200.0);
    assert_eq!(game.bullets(true).len(), 1);
}

#[test]
fn a_bullet_can_hit_until_the_last_tick_of_its_life() {
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(5, &STILL);
    game.play(&inputs);
    let last = inputs[4].tick + 10;
    // In reach after ten steps and not before.
    let mine = game.me().pos + vec2(10.0 * STRIDE + 0.47, 0.0);
    game.fire("mine", last - 30, mine);
    let mut hits = Vec::new();
    for _ in 0..12 {
        let inputs = game.frame(TICK, &WALK);
        hits.extend(game.client.hits().iter().map(|(tick, _)| *tick));
        game.play(&inputs);
        let mut snapshot = game.snapshot();
        snapshot.me.resumed_event = 0;
        snapshot.events.clear();
        game.tell(ServerMsg::Snapshot(snapshot));
    }
    assert_eq!(hits, [last]);
}

/// The client knows when the world will shield its player, so it shows no hits that do not count.
#[test]
fn nothing_hurts_between_lost_ticks_and_the_correction() {
    for by_the_clock in [true, false] {
        let mut game = Game::start(WorldKind::Arena);
        let inputs = game.frames(5, &STILL);
        game.play(&inputs);
        let last = inputs[4].tick;
        game.fire("mine", last + 13, game.me().pos);
        if by_the_clock {
            // The clock skips twelve ticks.
            assert_eq!(game.frame(0.3, &STILL)[0].tick, last + 13);
        } else {
            game.frames(12, &STILL);
            // The world has got none of them.
            let mut snapshot = game.snapshot();
            snapshot.me.resumed_event = 0;
            snapshot.me.tick = last + 12;
            snapshot.frozen = true;
            snapshot.events.clear();
            game.tell(ServerMsg::Snapshot(snapshot));
            game.frame(TICK, &STILL);
        }
        assert_eq!(game.client.hits(), []);

        let mut snapshot = game.snapshot();
        snapshot.me.tick = last + 13;
        snapshot.me.resumed_event = 2;
        let resumed = CombatEvent::Resumed {
            player: ME,
            tick: last + 13,
        };
        snapshot.events = vec![(2, resumed)];
        game.tell(ServerMsg::Snapshot(snapshot));
        game.frame(TICK, &STILL);
        assert_eq!(game.client.hits().len(), 1);
    }
}

#[test]
fn own_shots_appear_at_once_and_are_not_doubled() {
    let fire = Intent {
        buttons: SHOOT,
        ..WALK
    };
    let mut game = Game::start(WorldKind::Arena);
    game.frames(5, &STILL);
    let mut waiting: VecDeque<InputFrame> = game.frame(TICK, &fire).into();
    assert_eq!(game.bullets(false).len(), 1);
    assert!(game.client.view().bullets[0].mine);

    // The world answers eight ticks later: shots come back and are played again and again.
    let mut most = 0;
    for _ in 0..120 {
        waiting.extend(game.frame(TICK, &fire));
        if waiting.len() > 8 {
            let input = waiting.pop_front().unwrap();
            game.play(&[input]);
            game.update();
        }
        let shown = game.bullets(false);
        most = most.max(shown.len());
        for (i, a) in shown.iter().enumerate() {
            assert!(shown[..i].iter().all(|b| b.distance(*a) > 1.0), "{shown:?}");
        }
    }
    let rest: Vec<InputFrame> = waiting.into();
    game.play(&rest);

    // Exactly the shots of the world.
    let def = match &game.bundle.content.items[&musket()].kind {
        ItemKind::Gear { shot, .. } => shot.clone().unwrap(),
        other => panic!("{other:?}"),
    };
    let tick = game.client.view().tick;
    let fired = game
        .world
        .events_since(0)
        .iter()
        .filter_map(|(_, e)| match e {
            CombatEvent::PlayerFired(shot) => shot_pos(shot, &def, tick),
            _ => None,
        });
    let (fired, shown) = (Vec::from_iter(fired), game.bullets(false));
    assert_eq!(shown.len(), fired.len());
    for (a, b) in shown.iter().zip(&fired) {
        assert_near(*a, *b);
    }
    assert!(most >= 2, "never more than {most} shots in the air");
}

/// Whoever makes a shot heard must not hear of it twice.
#[test]
fn a_shot_is_told_once_and_only_as_first_predicted() {
    let fire = Intent {
        buttons: SHOOT,
        ..WALK
    };
    let mut game = Game::start(WorldKind::Arena);
    game.frames(5, &STILL);
    assert_eq!(game.client.shots(), []);
    let mut told = Vec::new();
    let mut waiting = VecDeque::new();
    for _ in 0..120 {
        waiting.extend(game.frame(TICK, &fire));
        let news = game.client.shots().to_vec();
        // The world answers eight ticks later: shots come back and are played again and again.
        if waiting.len() > 8 {
            let input = waiting.pop_front().unwrap();
            game.play(&[input]);
            game.update();
        }
        assert_eq!(game.client.shots(), news);
        told.extend(news);
    }
    let rest: Vec<InputFrame> = waiting.into();
    game.play(&rest);

    let events = game.world.events_since(0).iter();
    let fired = events.filter_map(|(_, event)| match event {
        CombatEvent::PlayerFired(shot) => Some(shot.clone()),
        _ => None,
    });
    assert!(told.len() > 4, "{told:?}");
    assert_eq!(told, Vec::from_iter(fired));
}

#[test]
fn neither_a_correction_nor_another_player_makes_a_new_shot() {
    let fire = Intent {
        buttons: SHOOT,
        ..STILL
    };
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(5, &STILL);
    game.play(&inputs);
    game.frames(10, &fire);
    assert_eq!(game.bullets(false).len(), 1);

    // The server knew of another weapon all the time, so the shot is taken back and fired again.
    let mut snapshot = game.snapshot();
    let mut gear = game.gear.clone();
    gear[0].as_mut().unwrap().def = ItemDefId("musket_spring".to_owned());
    snapshot.gear = Some(gear);
    let other = PlayerShot {
        seq: 0,
        owner: OTHER,
        tick: game.client.view().tick as Tick,
        origin: game.me().pos,
        angle: Angle(0),
        item: musket(),
        index: 0,
    };
    snapshot.events = vec![(99, CombatEvent::PlayerFired(other))];
    game.tell(ServerMsg::Snapshot(snapshot));
    assert_eq!(game.client.shots(), []);
    game.frame(0.0, &STILL);
    assert_eq!(game.client.shots(), []);
    assert_eq!(
        game.bullets(false).len(),
        4,
        "three of the new one and one of the other"
    );
}

impl Game {
    /// The own bullets that are in the air for the world at the moment that the client shows, with
    /// their pictures.
    fn fired(&self) -> Vec<(String, Vec2)> {
        let tick = self.client.view().tick;
        let events = self.world.events_since(0).iter();
        let bullets = events.filter_map(|(_, event)| {
            let CombatEvent::PlayerFired(shot) = event else {
                return None;
            };
            let def = shot_def(&shot.item, &self.bundle.content).unwrap();
            shot_pos(shot, def, tick).map(|pos| (def.sprite.clone(), pos))
        });
        bullets.collect()
    }

    fn shown(&self) -> Vec<(String, Vec2)> {
        let bullets = self.client.view().bullets.iter();
        let own = bullets.filter(|bullet| bullet.mine);
        own.map(|b| (b.sprite.clone(), b.pos)).collect()
    }
}

/// The client is ahead of the world, so it has shot with the old things already when it hears of
/// the new ones. From then on it shows what the world has made of it.
#[test]
fn shots_are_those_of_what_was_worn_on_their_tick() {
    let fire = Intent {
        buttons: SHOOT,
        ..WALK
    };
    // Of nothing but `def`.
    let bag = |def: &str| {
        let def = ItemDefId(def.to_owned());
        [(); 8].map(|()| {
            Some(Item {
                uid: 9,
                def: def.clone(),
            })
        })
    };
    let put_on: fn(&mut World) = |world| {
        world.inventory(ME, InvAction::Equip(0)).unwrap();
    };
    let drink: fn(&mut World) = |world| {
        // Until the stat is at its limit.
        let mut places = 0..8;
        let drunk = places.position(|place| world.inventory(ME, InvAction::Use(place)).is_err());
        assert!(drunk.is_none_or(|count| count > 1));
    };
    for (bag, change) in [(bag("pot_dex"), drink), (bag("musket_spring"), put_on)] {
        let mut game = Game::start(WorldKind::Arena);
        game.world.leave(ME);
        // Enough of a difference for the eye.
        game.bundle.content.rules.player.pot_points = 6;
        let (map, content) = (game.world.map().clone(), game.bundle.content.clone());
        game.world.set_content(map, content.into());
        bring(&mut game.client, game.now, &game.bundle);
        let character = Character {
            bag,
            ..starter(&game.bundle)
        };
        game.enter_as(character);
        game.frame(TICK / 8.0, &STILL);

        let inputs = game.frames(17, &fire);
        game.play(&inputs);
        game.update();
        // Almost as far ahead as a link can be without losing ticks.
        let inputs = game.frames(28, &fire);
        game.play(&inputs[..1]);
        game.update();
        game.play(&inputs[1..2]);
        change(&mut game.world);
        // With that, the world fires before the client hears of it.
        game.play(&inputs[2..22]);
        let guessed = game.shown();
        game.update();
        // The clock may have moved a little.
        let more = game.frame(0.0, &fire);
        // The world catches up with what is on the screen.
        game.play(&[&inputs[22..], &more].concat());
        assert_eq!(game.shown(), game.fired());
        assert_ne!(game.shown(), guessed);

        // And nothing changes when it says so.
        game.update();
        let inputs = game.frames(20, &fire);
        game.play(&inputs);
        assert_eq!(game.shown(), game.fired());
        assert!(!game.shown().is_empty());
    }
}

// --- Things --------------------------------------------------------------------------------------

#[test]
fn the_bag_is_shown_until_it_is_gone_or_left_behind() {
    let bags = vec![
        bag(1, vec2(20.0, 21.0), Some(7), None),
        bag(2, vec2(3.0, 4.0), None, Some(900)),
    ];
    let mut game = Game::start(WorldKind::Arena);
    assert_eq!(game.client.view().loot, []);
    game.tell(ServerMsg::Loot(bags.clone()));
    game.frame(TICK, &STILL);
    assert_eq!(game.client.view().loot, bags);
    game.tell(ServerMsg::Loot(Vec::new()));
    game.frame(TICK, &STILL);
    assert_eq!(game.client.view().loot, []);

    game.tell(ServerMsg::Loot(bags));
    game.frame(TICK, &STILL);
    game.world.leave(ME);
    game.enter();
    assert_eq!(game.client.view().loot, []);
}

/// With one thing in it.
fn bag(id: u32, pos: Vec2, owner: Option<CharacterId>, until: Option<Tick>) -> Bag {
    Bag {
        id: BagId(id),
        pos,
        items: vec![None, starter(&bundle()).gear[0].clone()],
        owner,
        until,
        pending: Vec::new(),
    }
}

/// What a player has put down lies there as well, but it is no news for the ear.
#[test]
fn a_bag_of_loot_is_told_once_when_it_falls() {
    let mut game = Game::start(WorldKind::Arena);
    let mut told = |bags: &[&Bag]| {
        let bags = bags.iter().map(|&bag| bag.clone()).collect();
        game.tell(ServerMsg::Loot(bags));
        [(); 2].map(|()| {
            game.frame(TICK, &STILL);
            game.client.bags()
        })
    };
    let at = vec2(20.0, 21.0);
    let (loot, next) = (bag(3, at, Some(7), None), bag(5, at, Some(7), None));
    let dropped = bag(4, at, Some(7), Some(900));
    assert_eq!(told(&[&loot]), [1, 0]);
    assert_eq!(told(&[&loot, &dropped]), [0, 0]);
    let mut lighter = loot.clone();
    lighter.items[1] = None;
    assert_eq!(told(&[&lighter, &dropped]), [0, 0], "something was taken");
    assert_eq!(told(&[&dropped]), [0, 0]);
    assert_eq!(told(&[&dropped, &next]), [1, 0], "of the next boss");
}

/// What the boss has left comes before what the player has put down, and that before what is for
/// everyone, however near.
#[test]
fn the_best_bag_in_reach_is_the_nearest() {
    let me = vec2(20.0, 21.0);
    let at = |id, share: f32, owner, until| {
        bag(id, me + vec2(0.6, 0.8) * BAG_REACH * share, owner, until)
    };
    let (mine, late) = (Some(7), Some(900));
    let mut view = ViewState::default();
    view.me.pos = me;
    view.loot = vec![
        at(1, 0.1, None, late),
        at(2, 0.5, mine, late),
        at(3, 0.9, mine, None),
    ];
    for expected in [3, 2, 1] {
        assert_eq!(nearest_bag(&view).map(|bag| bag.id), Some(BagId(expected)));
        view.loot.pop();
    }
    assert_eq!(nearest_bag(&view), None);

    // Of a kind, the nearest, and of those the one with the lower number.
    for (mut bags, expected) in [
        (vec![at(1, 0.9, None, late), at(2, 0.2, None, late)], 2),
        (vec![at(4, 0.5, mine, late), at(5, 0.5, mine, late)], 4),
        // It is out of reach, whatever it is.
        (vec![at(1, 1.01, mine, None), at(2, 0.99, None, late)], 2),
    ] {
        for _ in 0..2 {
            bags.reverse();
            view.loot.clone_from(&bags);
            let found = nearest_bag(&view).map(|bag| bag.id);
            assert_eq!(found, Some(BagId(expected)), "{bags:?}");
        }
    }
    // Neither is one that is empty.
    let mut empty = at(1, 0.0, mine, None);
    empty.items.fill(None);
    view.loot = vec![empty];
    assert_eq!(nearest_bag(&view), None);
}

#[test]
fn a_character_has_what_is_on_disk() {
    let mut game = Game::start(WorldKind::Town);
    let mut character = starter(&game.bundle);
    assert_eq!(game.client.character(), Some(&character));
    let take = InvAction::Take(BagId(0), 0);
    let request = game.client.handle(take);
    let expected = ClientMsg::Inv {
        you: ME,
        action: take,
    };
    assert_eq!(request, Some(expected));

    character.bag[3] = character.gear[1].take();
    game.tell(ServerMsg::Character(character.clone()));
    assert_eq!(game.client.character(), Some(&character));
    game.client.on_close();
    assert_eq!(game.client.character(), None);
    assert_eq!(game.client.handle(take), None);
}

// --- The boss ------------------------------------------------------------------------------------

fn mouse() -> EnemyDefId {
    EnemyDefId("windup_mouse".to_owned())
}

/// The shipped content with a boss that stands where it has appeared, so large that it can be shot
/// from everywhere, and comes after a second.
fn target() -> Bundle {
    let mut bundle = bundle();
    bundle.content.rules.arena.countdown = 1.0;
    let boss = bundle.content.enemies.get_mut(&mouse()).unwrap();
    boss.radius = 8.0;
    boss.hp = 400;
    boss.phases = vec![Phase {
        until_hp: 0.0,
        actions: vec![Action::Wait(60.0)],
    }];
    bundle
}

impl Game {
    /// Plays a tick with a snapshot at the end of it. Shoots at the boss, if there is one.
    fn fight(&mut self) {
        let boss = self.client.view().enemies.first().map(|boss| boss.pos);
        let intent = match boss {
            Some(boss) => Intent {
                aim: (boss - self.pos()).to_angle(),
                buttons: SHOOT,
                ..STILL
            },
            None => STILL,
        };
        let inputs = self.frame(TICK, &intent);
        self.play(&inputs);
        self.update();
        self.frame(0.0, &intent);
    }

    /// The health of all enemies, as the world knows it.
    fn health(&self) -> Vec<f32> {
        let recap = self.world.recap().into_iter();
        let health = recap.filter_map(|event| match event {
            CombatEvent::Spawn { hp, max_hp, .. } => Some(hp as f32 / max_hp as f32),
            _ => None,
        });
        health.collect()
    }

    fn spawn(&mut self, enemy: EntityId, tick: Tick, pos: Vec2) {
        self.announce(CombatEvent::Spawn {
            enemy,
            def: mouse(),
            tick,
            pos,
            hp: 100,
            max_hp: 100,
        });
    }

    fn numbers(&self) -> Vec<(&str, bool)> {
        let numbers = self.client.view().numbers.iter();
        let numbers = numbers.map(|n| (n.text.as_str(), n.enemy.is_some()));
        numbers.collect()
    }
}

fn shown_health(client: &Client) -> Vec<f32> {
    let enemies = client.view().enemies.iter();
    enemies.map(|enemy| enemy.hp).collect()
}

#[test]
fn health_bar_follows_the_hits() {
    let mut game = Game::start_with(target(), WorldKind::Arena, 0.0);
    for _ in 0..120 {
        game.fight();
        if !game.client.view().enemies.is_empty() {
            break;
        }
    }
    assert_eq!(shown_health(&game.client), [1.0]);
    while game.health()[0] > 0.6 {
        game.fight();
        assert_eq!(shown_health(&game.client), game.health());
    }

    // Another one comes in, and more hits follow.
    let mut late = Client::new("late".to_owned());
    let tell = |late: &mut Client, now, message: ServerMsg| {
        late.on_message(now, &encode(&message)).unwrap();
    };
    late.on_open();
    bring(&mut late, game.now, &game.bundle);
    let character = Character {
        id: 2,
        ..starter(&game.bundle)
    };
    game.world.join(OTHER, character.clone()).unwrap();
    let mut told = game.world.last_event();
    let enter = ServerMsg::Enter {
        world: WorldKind::Arena,
        map: map_of(WorldKind::Arena).to_owned(),
        tick: game.world.tick(),
        you: OTHER,
        state: game.world.player(OTHER).unwrap().clone(),
        character,
        events: game.world.recap(),
        seen_event: told,
    };
    tell(&mut late, game.now, enter);
    late.frame(game.now, &STILL);
    assert_eq!(shown_health(&late), game.health());
    while game.health()[0] > 0.2 {
        game.fight();
        let snapshot = Snapshot {
            me: game.world.player(OTHER).unwrap().clone(),
            events: game.world.events_since(told).to_vec(),
            ..game.snapshot()
        };
        told = game.world.last_event();
        tell(&mut late, game.now, ServerMsg::Snapshot(snapshot));
        late.frame(game.now, &STILL);
        assert_eq!(shown_health(&late), game.health());
        assert_eq!(shown_health(&game.client), game.health());
    }
    while !game.health().is_empty() {
        game.fight();
    }
    assert_eq!(shown_health(&game.client), []);
}

#[test]
fn a_boss_is_awaited_until_it_is_there() {
    let mut game = Game::start_with(target(), WorldKind::Arena, 0.0);
    let mut counted = Vec::new();
    let mut marked = None;
    let mut seen = 0;
    for _ in 0..100 {
        game.fight();
        let view = game.client.view();
        match (view.phase, &view.enemies[..]) {
            // Before the first word of the arena.
            (ArenaPhase::Empty, []) => assert_eq!(view.mark(), None),
            (ArenaPhase::Countdown { round: 1, .. }, []) => {
                marked = view.mark();
                assert!(marked.is_some());
                counted.extend(view.countdown());
            }
            // In every frame there is one of the two and never both.
            (_, [boss]) => {
                assert_eq!((view.mark(), Some(boss.pos)), (None, marked));
                assert!(boss.boss);
                seen += 1;
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(seen > 20, "seen for {seen} ticks");
    counted.dedup();
    assert_eq!(counted, [1]);
    let view = game.client.view();
    assert!(matches!(view.phase, ArenaPhase::Fight { round: 1, .. }));
    assert_eq!((view.countdown(), view.lap), (None, 0));

    let until = view.tick as Tick + 90;
    let phase = ArenaPhase::Loot { round: 1, until };
    game.announce(CombatEvent::Arena { phase, lap: 3 });
    game.frame(0.0, &STILL);
    let view = game.client.view();
    assert_eq!((view.phase, view.lap), (phase, 3));
    assert_eq!((view.countdown(), view.mark()), (Some(2), None));
}

/// Regression guard: before the news of the fight, everyone who was there was the boss.
#[test]
fn those_whom_the_boss_summons_are_no_bosses() {
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(5, &STILL);
    game.play(&inputs);
    let tick = inputs[4].tick;
    let bosses = |game: &Game| {
        let enemies = game.client.view().enemies.iter();
        enemies.map(|enemy| enemy.boss).collect::<Vec<_>>()
    };
    let round = 3;
    let countdown = ArenaPhase::Countdown {
        round,
        boss_at: vec2(20.0, 20.0),
        until: tick,
    };
    let boss = ENEMY;
    let until = tick + 600;
    game.spawn(boss, tick, vec2(20.0, 20.0));
    for id in 901..904 {
        game.spawn(EntityId(id), tick, vec2(17.0, 20.0));
    }
    for (phase, expected) in [
        (countdown, [true, false, false, false]),
        (
            ArenaPhase::Fight { round, boss },
            [true, false, false, false],
        ),
        (ArenaPhase::Loot { round, until }, [false; 4]),
    ] {
        game.announce(CombatEvent::Arena { phase, lap: 0 });
        game.frame(TICK, &STILL);
        assert_eq!(bosses(&game), expected, "{phase:?}");
    }
}

#[test]
fn a_boss_is_shown_with_its_pose_and_its_warning() {
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(5, &STILL);
    game.play(&inputs);
    let tick = inputs[4].tick;
    let (from, to) = (vec2(15.0, 15.0), vec2(18.0, 15.0));
    game.spawn(ENEMY, tick, from);
    game.spawn(EntityId(901), tick, vec2(20.0, 20.0));
    let phase = ArenaPhase::Fight {
        round: 1,
        boss: ENEMY,
    };
    game.announce(CombatEvent::Arena { phase, lap: 0 });
    game.announce(CombatEvent::Telegraph {
        enemy: ENEMY,
        from_tick: tick + 10,
        to_tick: tick + 40,
        pattern: PatternId("mouse_ring".to_owned()),
        angle: Angle(0),
    });
    game.announce(CombatEvent::Move {
        enemy: ENEMY,
        from_tick: tick + 40,
        to_tick: tick + 100,
        from,
        to,
    });
    game.announce(CombatEvent::State {
        enemy: ENEMY,
        tick: tick + 40,
        invulnerable: false,
        pose: "still".to_owned(),
    });
    for _ in 0..240 {
        game.frame(TICK / 2.0, &STILL);
        let passed = (game.client.view().tick - f64::from(tick)) as f32;
        let [boss, other] = &game.client.view().enemies[..] else {
            panic!("{:?}", game.client.view().enemies);
        };
        assert_eq!((&boss.kind, boss.boss, other.boss), (&mouse(), true, false));
        assert_eq!((boss.id, other.id), (ENEMY, EntityId(901)));
        assert_eq!((&*other.pose, other.warning), ("", false));
        let warned = (10.0..40.0).contains(&passed);
        assert_eq!(boss.warning, warned, "after {passed}");
        assert_eq!(boss.pose, if passed < 40.0 { "" } else { "still" });
        let way = ((passed - 40.0) / 60.0).clamp(0.0, 1.0);
        assert_near(boss.pos, from.lerp(to, way));
    }
}

#[test]
fn a_death_is_told_once() {
    let mut game = Game::start(WorldKind::Arena);
    assert!(!game.client.died());
    game.tell(ServerMsg::Died(report()));
    let told: Vec<_> = (0..5)
        .map(|_| {
            game.frame(TICK, &STILL);
            game.client.died()
        })
        .collect();
    assert_eq!(told, [true, false, false, false, false]);
}

/// The server needs a moment to say that the character is dead, and the bullets fly on.
#[test]
fn what_hits_the_dead_does_not_hurt() {
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(2, &STILL);
    game.play(&inputs);
    let (next, pos) = (inputs[1].tick + 1, game.me().pos);
    game.fire("mine", next + 2, pos);
    game.fire("mine", next + 10, pos);
    // After the others, for they tell of the whole health.
    let mut weak = game.snapshot();
    weak.me.hp = 1.0;
    weak.me.resumed_event = 0;
    weak.events.clear();
    game.tell(ServerMsg::Snapshot(weak));
    let (mut hits, mut hurt) = (0, Vec::new());
    for frame in 1..=20 {
        game.frame(TICK, &STILL);
        hits += usize::from(!game.client.hits().is_empty());
        hurt.extend(game.client.hurt().then_some(frame));
    }
    assert_eq!(hits, 2);
    assert_eq!(hurt.len(), 1, "{hurt:?}");
    assert_eq!(game.client.view().me.hp, 0.0);
}

#[test]
fn a_cup_of_tea_is_told_once_when_it_is_drunk() {
    let thirsty = Intent {
        buttons: HEAL,
        ..STILL
    };
    let mut game = Game::start(WorldKind::Arena);
    for _ in 0..5 {
        game.frame(TICK, &thirsty);
        assert_eq!(game.client.teas(), 0, "nothing is to be healed");
    }
    game.frame(TICK, &STILL);
    let mut hurt = game.snapshot();
    hurt.tick = game.client.view().tick as Tick;
    hurt.me.tick = hurt.tick;
    hurt.me.hp = 10.0;
    game.tell(ServerMsg::Snapshot(hurt.clone()));
    let mut told = Vec::new();
    for frame in 1..=45 {
        game.frame(TICK, &thirsty);
        told.extend(vec![frame; game.client.teas()]);
        if frame == 5 {
            // For the server, the first two inputs came too late. The client drinks the cup again on
            // the third tick, but that has been told.
            hurt.tick += 2;
            hurt.me.tick += 2;
            game.tell(ServerMsg::Snapshot(hurt.clone()));
        }
    }
    // The next cup has to wait for half a second.
    assert_eq!(told, [1, 33]);
}

/// The attack of `ENEMY` that lasts from `from_tick` for half a second and comes `lump_range` far.
fn warning(from_tick: Tick) -> CombatEvent {
    CombatEvent::Telegraph {
        enemy: ENEMY,
        from_tick,
        to_tick: from_tick + 30,
        pattern: PatternId("lump_ring".to_owned()),
        angle: Angle(0),
    }
}

impl Game {
    /// `speed_mul` is how much faster the bullets of the lap are.
    fn lump_range(&self, speed_mul: f32) -> f32 {
        let content = &self.bundle.content;
        let pattern = &content.patterns[&PatternId("lump_ring".to_owned())];
        let way = pattern.speed * speed_mul * pattern.life;
        way + pattern.radius + content.rules.player.radius
    }

    /// The numbers of the frames, out of the next 60, that tell of a warning.
    fn warned_on(&mut self) -> Vec<usize> {
        let mut told = Vec::new();
        for frame in 1..=60 {
            let inputs = self.frame(TICK, &STILL);
            told.extend(vec![frame; self.client.warnings()]);
            if !inputs.is_empty() {
                self.play(&inputs);
                self.update();
            }
        }
        told
    }

    /// The frames that tell of an attack whose last shot comes `last` ticks after the next one, if the enemy
    /// is far away for the first `after` of them.
    fn warned_if_near_after(
        &mut self,
        (def, pattern): (&EnemyDefId, &PatternId),
        last: Tick,
        after: Tick,
    ) -> Vec<usize> {
        let (now, me) = (self.client.view().tick as Tick, self.pos());
        let far = me + vec2(1000.0, 0.0);
        self.announce(CombatEvent::Spawn {
            enemy: ENEMY,
            def: def.clone(),
            tick: 1,
            pos: far,
            hp: 1,
            max_hp: 1,
        });
        self.announce(CombatEvent::Telegraph {
            enemy: ENEMY,
            from_tick: now + 1,
            to_tick: now + 1 + last,
            pattern: pattern.clone(),
            angle: Angle(0),
        });
        self.announce(CombatEvent::Move {
            enemy: ENEMY,
            from_tick: now + 1 + after,
            to_tick: now + 1 + after,
            from: far,
            to: me + vec2(1.0, 0.0),
        });
        self.warned_on()
    }
}

#[test]
fn a_warning_is_told_once_when_it_begins() {
    let mut game = Game::start(WorldKind::Arena);
    let (now, me) = (game.client.view().tick as Tick, game.pos());
    game.spawn(ENEMY, 1, me + vec2(1.0, 0.0));
    // The server tells of it a little sooner.
    game.announce(warning(now + 10));
    assert_eq!(game.warned_on(), [10]);
    // The next attack is another one.
    let now = game.client.view().tick as Tick;
    game.announce(warning(now + 5));
    assert_eq!(game.warned_on(), [5]);
}

/// Of a salvo cut short, the warning is still under way.
#[test]
fn a_warning_that_replaces_another_is_told_too() {
    let mut game = Game::start(WorldKind::Arena);
    let (now, me) = (game.client.view().tick as Tick, game.pos());
    game.spawn(ENEMY, 1, me + vec2(1.0, 0.0));
    game.announce(warning(now + 5));
    game.announce(warning(now + 15));
    assert_eq!(game.warned_on(), [5, 15]);
}

/// Later than that, its sound would go on after the first shot.
#[test]
fn a_warning_that_comes_to_reach_the_player_is_told_in_its_first_half() {
    for (after, expected) in [(None, None), (Some(10), Some(11)), (Some(20), None)] {
        let mut game = Game::start(WorldKind::Arena);
        let (now, me) = (game.client.view().tick as Tick, game.pos());
        let far = me + vec2(game.lump_range(1.0) + 0.1, 0.0);
        game.spawn(ENEMY, 1, far);
        game.announce(warning(now + 1));
        if let Some(after) = after {
            game.announce(CombatEvent::Move {
                enemy: ENEMY,
                from_tick: now + 1 + after,
                to_tick: now + 1 + after,
                from: far,
                to: me + vec2(1.0, 0.0),
            });
        }
        assert_eq!(game.warned_on(), Vec::from_iter(expected), "{after:?}");
    }
}

/// A warning of shots that end before the player would say nothing. Later laps have faster ones.
#[test]
fn a_warning_is_told_as_far_as_its_shots_come() {
    let mut game = Game::start(WorldKind::Arena);
    let arena = game.bundle.content.rules.arena.clone();
    let faster = arena.bullet_speed_per_lap;
    for (lap, speed_mul) in [(0, 1.0), (2, faster * faster), (99, arena.bullet_speed_cap)] {
        for (off, told) in [(-0.1, 1), (0.1, 0)] {
            let (now, me) = (game.client.view().tick as Tick, game.pos());
            let away = game.lump_range(speed_mul) + off;
            let phase = ArenaPhase::Empty;
            game.announce(CombatEvent::Arena { phase, lap });
            game.spawn(ENEMY, 1, me + Vec2::from_angle(2.0) * away);
            game.announce(warning(now));
            game.frame(TICK, &STILL);
            assert_eq!(game.client.warnings(), told, "{away} tiles in lap {lap}");
        }
    }
}

/// By the first shot the player has to be gone, however many follow. The message tells only of the last.
#[test]
fn a_warning_of_a_salvo_counts_to_its_first_shot() {
    // No boss of the world itself comes there.
    let mut game = Game::start(WorldKind::Town);
    let content = game.bundle.content.clone();
    let mut salvos = 0;
    for (def, enemy) in &content.enemies {
        for action in enemy.phases.iter().flat_map(|phase| &phase.actions) {
            let Action::Attack {
                telegraph,
                pattern,
                times: times @ 2..,
                every,
                ..
            } = action
            else {
                continue;
            };
            salvos += 1;
            let first = secs(*telegraph);
            let last = first + secs(*every) * (times - 1);
            let late = first.div_ceil(2);
            let mut told = |after| game.warned_if_near_after((def, pattern), last, after);
            let what = format!("{} with {}", def.0, pattern.0);
            assert_eq!(told(late - 1), [late as usize], "{what}");
            assert_eq!(told(late), [], "{what}");
        }
    }
    assert!(salvos > 3, "{salvos}");
}

/// Perhaps it is newer than the content. Then only its last shot is known, and not how far it comes.
#[test]
fn a_warning_of_an_unknown_attack_is_told_wherever_the_player_is() {
    let mut game = Game::start(WorldKind::Town);
    let mut told = |pattern: &str, after| {
        let attack = (&mouse(), &PatternId(pattern.to_owned()));
        game.warned_if_near_after(attack, 90, after)
    };
    assert_eq!(told("mouse_ring", 44), [45]);
    assert_eq!(told("mouse_ring", 45), []);
    assert_eq!(told("newer", 44), [1]);
}

/// Or a newcomer would hear everything at once.
#[test]
fn of_the_warnings_before_the_player_came_only_those_to_come_are_told() {
    // How long after the player has come they begin.
    for (after, expected) in [(-5, 0), (20, 1)] {
        let mut game = Game::start(WorldKind::Arena);
        let (now, me) = (game.client.view().tick as Tick, game.me().clone());
        let spawn = CombatEvent::Spawn {
            enemy: ENEMY,
            def: mouse(),
            tick: 1,
            pos: me.pos + vec2(1.0, 0.0),
            hp: 100,
            max_hp: 100,
        };
        game.tell(ServerMsg::Enter {
            world: WorldKind::Arena,
            map: map_of(WorldKind::Arena).to_owned(),
            tick: game.world.tick(),
            you: ME,
            state: me,
            character: starter(&game.bundle),
            events: vec![spawn, warning(now.saturating_add_signed(after))],
            seen_event: game.told,
        });
        let mut shown = 0;
        let mut told = 0;
        for _ in 0..30 {
            game.frame(TICK, &STILL);
            shown += usize::from(game.client.view().enemies[0].warning);
            told += game.client.warnings();
        }
        assert!(shown > 5, "{after}: {shown}");
        assert_eq!(told, expected, "{after}");
    }
}

#[test]
fn a_hit_on_an_enemy_is_told_once_and_only_to_whoever_has_dealt_it() {
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(5, &STILL);
    game.play(&inputs);
    let hit = |by| CombatEvent::EnemyHit {
        enemy: ENEMY,
        by,
        damage: 13,
        tick: inputs[4].tick,
    };
    game.announce(hit(OTHER));
    game.frame(TICK, &STILL);
    assert_eq!(game.client.dealt(), 0);

    // In two messages before the same frame.
    game.announce(hit(ME));
    game.announce(hit(ME));
    game.frame(TICK, &STILL);
    assert_eq!(game.client.dealt(), 2);
    game.frame(0.0, &STILL);
    assert_eq!(game.client.dealt(), 0);

    // Whoever comes back is told what has happened before. That is no news.
    game.tell(ServerMsg::Enter {
        world: WorldKind::Arena,
        map: map_of(WorldKind::Arena).to_owned(),
        tick: game.world.tick(),
        you: ME,
        state: game.me().clone(),
        character: starter(&game.bundle),
        events: vec![hit(ME)],
        seen_event: 57,
    });
    game.frame(TICK, &STILL);
    assert_eq!(game.client.dealt(), 0);
}

#[test]
fn numbers_tell_what_was_dealt_and_taken() {
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(5, &STILL);
    game.play(&inputs);
    let tick = inputs[4].tick;
    let from = game.pos() + vec2(6.0, 0.0);
    game.spawn(ENEMY, tick - 1, from);
    game.announce(CombatEvent::Move {
        enemy: ENEMY,
        from_tick: tick,
        to_tick: tick + 60,
        from,
        to: from + vec2(0.0, 6.0),
    });
    let hit = |by, damage| CombatEvent::EnemyHit {
        enemy: ENEMY,
        by,
        damage,
        tick,
    };
    // Those of the others are not the player's business.
    game.announce(hit(OTHER, 13));
    game.frame(0.0, &STILL);
    assert_eq!(game.numbers(), []);
    // What comes at once is one blow.
    game.announce(hit(ME, 24));
    game.announce(hit(ME, 30));
    game.frame(TICK, &STILL);
    assert_eq!(game.numbers(), [("54", true)]);
    let first = game.client.view().numbers[0].clone();
    // So is what would cover the first number.
    game.frame(0.2, &STILL);
    game.announce(hit(ME, 6));
    game.frame(0.0, &STILL);
    assert_eq!(game.numbers(), [("60", true)]);
    game.frame(0.15, &STILL);
    game.announce(hit(ME, 7));
    game.frame(0.0, &STILL);
    assert_eq!(game.numbers(), [("60", true), ("7", true)]);
    let later = &game.client.view().numbers[0];
    assert!((later.age - first.age - 0.35).abs() < 1e-3);
    // They stay above the head, wherever that goes.
    let boss = game.client.view().enemies[0].pos;
    assert!(boss.distance(first.pos) > 1.0);
    assert_eq!(later.pos, boss);
    // The blow that kills it is shown where that was.
    game.announce(hit(ME, 26));
    game.announce(CombatEvent::EnemyDied { enemy: ENEMY, tick });
    game.frame(0.1, &STILL);
    assert_eq!(game.client.view().enemies, []);
    assert_eq!(game.numbers().last(), Some(&("33", true)));
    game.frame(1.0, &STILL);
    assert_eq!(game.numbers(), []);

    // On the player, from the first prediction on.
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(5, &STILL);
    game.play(&inputs);
    let next = game.client.view().tick as Tick + 1;
    game.fire("mine", next, game.pos());
    game.frame(TICK, &STILL);
    let damage = game.client.hits()[0].1.damage;
    assert_eq!(game.numbers(), [(damage.to_string().as_str(), false)]);
    game.frame(0.1, &WALK);
    let view = game.client.view();
    assert_eq!(view.numbers[0].pos, view.me.pos);
}

// --- Others --------------------------------------------------------------------------------------

#[test]
fn others_move_smoothly_behind_the_last_snapshot() {
    let mut game = Game::start(WorldKind::Arena);
    let class = ClassId("soldier".to_owned());
    let start = vec2(15.0, 20.0);
    let mut last: Option<Vec2> = None;
    for tick in 1..=60 {
        let inputs = game.frame(TICK, &STILL);
        // Between the snapshots too.
        let seen = game.client.view().others.first().map(|other| other.pos);
        if let (Some(before), Some(now), 20..) = (last, seen, tick) {
            assert_near(now, before + vec2(1.0 / 60.0, 0.0));
        }
        last = seen;
        game.play(&inputs);
        if tick % 2 != 0 {
            continue;
        }
        let mut snapshot = game.snapshot();
        // One tile a second, by the clock of the other player.
        let steps = (snapshot.tick - 103) as f32;
        snapshot.others = vec![OtherPlayer {
            id: OTHER,
            class: class.clone(),
            tick: snapshot.tick,
            pos: start + vec2(steps / 60.0, 0.0),
            hp: 0.5,
        }];
        let newest = snapshot.others[0].pos;
        game.tell(ServerMsg::Snapshot(snapshot));
        game.frame(0.0, &STILL);
        let [
            OtherView {
                id,
                class: c,
                pos,
                hp,
                shooting: None,
            },
        ] = &game.client.view().others[..]
        else {
            panic!("one other player expected");
        };
        assert_eq!((*id, c, *hp), (OTHER, &class, 0.5));
        if tick >= 20 {
            assert_near(*pos, newest - vec2(4.0 / 60.0, 0.0));
        }
    }
    assert!(last.is_some());

    let shot = PlayerShot {
        seq: 0,
        owner: OTHER,
        tick: game.client.view().tick as Tick - 6,
        origin: start,
        angle: Angle(0),
        item: musket(),
        index: 0,
    };
    let mut snapshot = game.snapshot();
    snapshot.events = vec![(99, CombatEvent::PlayerFired(shot))];
    game.tell(ServerMsg::Snapshot(snapshot));
    game.frame(0.0, &STILL);
    assert_eq!(game.bullets(false).len(), 1);
    assert!(!game.client.view().bullets[0].mine);
    assert_eq!(game.client.view().others, [], "gone from the snapshot");
}

// --- The pose of a shot ---------------------------------------------------------------------------

const WEST: Angle = Angle(1 << 15);
/// How long a hero is shown shooting after its shot, in ticks.
const POSE_HOLD: f64 = 27.0;

/// Where the player is shown shooting to, in the world.
fn shooting(game: &Game) -> Option<Angle> {
    game.client.view().me.shooting
}

#[test]
fn the_player_stands_in_the_pose_while_it_shoots() {
    let fire = Intent {
        buttons: SHOOT,
        aim: PI,
        ..STILL
    };
    let mut game = Game::start(WorldKind::Arena);
    game.frames(5, &STILL);
    assert_eq!(shooting(&game), None);
    let mut last = 0;
    for _ in 0..60 {
        let inputs = game.frame(TICK, &fire);
        last = game.client.shots().last().map_or(last, |shot| shot.tick);
        // Between the shots too.
        assert_eq!(shooting(&game), Some(WEST));
        // A silent server would stop the clock.
        game.play(&inputs);
        game.update();
    }
    // The aim of the shot counts, not where the player looks since.
    let mut seen = Vec::new();
    for _ in 0..40 {
        let inputs = game.frame(TICK, &STILL);
        assert_eq!(game.client.shots(), []);
        let held = game.client.view().tick - f64::from(last) <= POSE_HOLD;
        assert_eq!(shooting(&game), held.then_some(WEST));
        seen.push(held);
        game.play(&inputs);
        game.update();
    }
    assert_eq!((seen[0], seen[39]), (true, false));
}

#[test]
fn a_correction_does_not_restart_the_pose() {
    let fire = Intent {
        buttons: SHOOT,
        ..STILL
    };
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(5, &STILL);
    game.play(&inputs);
    game.frame(TICK, &fire);
    let fired_at = f64::from(game.client.shots()[0].tick);
    game.frames(9, &STILL);

    // The server knew of another weapon all the time, so the shot is taken back and fired again.
    let mut snapshot = game.snapshot();
    let mut gear = game.gear.clone();
    gear[0].as_mut().unwrap().def = ItemDefId("musket_spring".to_owned());
    snapshot.gear = Some(gear);
    game.tell(ServerMsg::Snapshot(snapshot));
    let mut seen = Vec::new();
    for _ in 0..30 {
        let inputs = game.frame(TICK, &STILL);
        let held = game.client.view().tick - fired_at <= POSE_HOLD;
        assert_eq!(shooting(&game), held.then_some(Angle(0)));
        seen.push(held);
        game.play(&inputs);
        game.update();
    }
    assert_eq!((seen[0], seen[29]), (true, false));
}

#[test]
fn another_player_shows_its_pose() {
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(5, &STILL);
    game.play(&inputs);
    let other = |id, x| OtherPlayer {
        id,
        class: ClassId("soldier".to_owned()),
        tick: 0,
        pos: vec2(x, 20.0),
        hp: 1.0,
    };
    // The shot is some ticks old when it is heard, and its pose counts from then.
    let fired_at = game.client.view().tick as Tick;
    let shot = PlayerShot {
        seq: 0,
        owner: OTHER,
        tick: fired_at - 6,
        origin: vec2(15.0, 20.0),
        angle: Angle(32768),
        item: musket(),
        index: 0,
    };
    let mut events = vec![(99, CombatEvent::PlayerFired(shot))];
    let mut seen = Vec::new();
    for _ in 0..40 {
        let mut snapshot = game.snapshot();
        snapshot.others = vec![other(OTHER, 15.0), other(EntityId(3), 17.0)];
        snapshot.events = std::mem::take(&mut events);
        game.tell(ServerMsg::Snapshot(snapshot));
        let inputs = game.frame(TICK, &STILL);
        let held = game.client.view().tick - f64::from(fired_at) <= POSE_HOLD;
        let others = game.client.view().others.iter();
        assert_eq!(
            Vec::from_iter(others.map(|other| (other.id, other.shooting))),
            [(OTHER, held.then_some(WEST)), (EntityId(3), None)]
        );
        assert_eq!(shooting(&game), None);
        seen.push(held);
        game.play(&inputs);
    }
    assert_eq!((seen[0], seen[39]), (true, false));
}

/// Regression guard: the shot of another player is some ticks old when it is heard, the more the
/// longer its way. Counted from its own tick, the pose was over before the next shot was heard,
/// and a hero that held the button flickered.
#[test]
fn the_pose_of_another_player_does_not_flicker_over_a_slow_link() {
    // The slowest hero, and a way of a third of a second.
    const EVERY: Tick = 24;
    const OLD: Tick = 19;
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(5, &STILL);
    game.play(&inputs);
    let other = OtherPlayer {
        id: OTHER,
        class: ClassId("soldier".to_owned()),
        tick: 0,
        pos: vec2(15.0, 20.0),
        hp: 1.0,
    };
    let first = game.client.view().tick as Tick - OLD;
    let mut seen = Vec::new();
    for frame in 0..4 * EVERY {
        let mut snapshot = game.snapshot();
        snapshot.others = vec![other.clone()];
        if frame % EVERY == 0 {
            let shot = PlayerShot {
                seq: frame,
                owner: OTHER,
                tick: first + frame,
                origin: other.pos,
                angle: WEST,
                item: musket(),
                index: 0,
            };
            snapshot.events = vec![(99 + frame, CombatEvent::PlayerFired(shot))];
        }
        game.tell(ServerMsg::Snapshot(snapshot));
        let inputs = game.frame(TICK, &STILL);
        seen.push(game.client.view().others[0].shooting);
        game.play(&inputs);
    }
    assert_eq!(seen, vec![Some(WEST); seen.len()]);
}

/// What was in the air when the player came is not fired anew: its pose is as old as the shot.
#[test]
fn a_shot_from_before_the_player_came_is_as_old_as_it_is() {
    let mut game = Game::start(WorldKind::Arena);
    game.frames(5, &STILL);
    let fired_at = game.world.tick() - 30;
    let shot = PlayerShot {
        seq: 0,
        owner: OTHER,
        tick: fired_at,
        origin: vec2(15.0, 20.0),
        angle: WEST,
        item: musket(),
        index: 0,
    };
    let character = starter(&game.bundle);
    game.tell(ServerMsg::Enter {
        world: WorldKind::Arena,
        map: map_of(WorldKind::Arena).to_owned(),
        tick: game.world.tick(),
        you: ME,
        state: game.me().clone(),
        character,
        events: vec![CombatEvent::PlayerFired(shot)],
        seen_event: game.told,
    });
    let mut snapshot = game.snapshot();
    snapshot.others = vec![OtherPlayer {
        id: OTHER,
        class: ClassId("soldier".to_owned()),
        tick: 0,
        pos: vec2(15.0, 20.0),
        hp: 1.0,
    }];
    game.tell(ServerMsg::Snapshot(snapshot));
    game.frame(TICK, &STILL);
    let others = &game.client.view().others;
    assert_eq!(Vec::from_iter(others.iter().map(|o| o.shooting)), [None]);
}

#[test]
fn a_new_world_begins_without_poses() {
    let fire = Intent {
        buttons: SHOOT,
        ..STILL
    };
    let mut game = Game::start(WorldKind::Arena);
    game.frames(5, &fire);
    assert_eq!(shooting(&game), Some(Angle(0)));
    let town = Game::start(WorldKind::Town);
    game.world = town.world;
    game.world.leave(ME);
    game.enter();
    game.frame(TICK, &STILL);
    assert_eq!(game.client.view().world, WorldKind::Town);
    assert_eq!(shooting(&game), None);
}

// --- Camera --------------------------------------------------------------------------------------

#[test]
fn screen_works_at_any_camera_angle() {
    let center = vec2(12.5, 7.25);
    // At both places of the player and on the way between them.
    let places = [Vec2::ZERO, vec2(0.0, 60.0), vec2(0.0, 13.7)];
    for (step, player) in (-8..=8).flat_map(|step| places.map(|player| (step, player))) {
        let camera = Camera {
            center,
            angle: step as f32 * PI / 5.0,
            player,
        };
        assert_near(camera.to_view(center), player);
        for p in [vec2(0.0, 0.0), vec2(13.0, 7.0), vec2(30.5, -4.0)] {
            assert_near(camera.to_world(camera.to_view(p)), p);
            let points = camera.to_view(p).distance(player);
            assert!((points - p.distance(center) * 24.0).abs() < 1e-2);
        }
        // Every direction key leads where it points on the screen.
        for keys in [ivec2(0, -1), ivec2(1, 0), ivec2(-1, 1)] {
            let angle = camera.move_angle(keys).unwrap();
            let there = camera.to_view(center + Vec2::from_angle(angle));
            assert_near((there - player) / 24.0, keys.as_vec2().normalize());
        }
        assert_eq!(camera.move_angle(IVec2::ZERO), None);
        // And whoever aims at something on the screen hits it.
        for cursor in [vec2(100.0, 40.0), vec2(-30.0, -90.0), vec2(5.0, 170.0)] {
            let way = Vec2::from_angle(camera.aim_angle(cursor));
            let there = center + way * camera.to_world(cursor).distance(center);
            assert_near(camera.to_view(there), cursor);
        }
    }
    // A quarter turn of the camera to the right: up on the screen is right in the world.
    let camera = Camera {
        center,
        angle: FRAC_PI_2,
        player: Vec2::ZERO,
    };
    assert_near(camera.to_world(vec2(0.0, -24.0)), center + vec2(1.0, 0.0));
}

// --- Screens -------------------------------------------------------------------------------------

#[test]
fn bad_link_warning_above_150_ms() {
    // The average of the last five counts.
    for (trip, last, average, bad) in [
        (0.14, 0.14, 140.0, false),
        (0.16, 0.16, 160.0, true),
        (0.1, 0.3, 140.0, false),
        (0.1, 0.4, 160.0, true),
    ] {
        let mut game = Game::start(WorldKind::Town);
        for trip in [trip, trip, trip, trip, trip, last] {
            game.now += 1.0;
            game.answer_ping(trip);
            // Not the reason for the warning.
            game.update();
            game.frame(0.0, &STILL);
        }
        let view = game.client.view();
        assert!((view.rtt_ms - average).abs() < 1.0, "{} ms", view.rtt_ms);
        assert_eq!(view.bad_link, bad, "{average}");
    }
}

#[test]
fn bad_link_warning_when_snapshots_stop() {
    let mut game = Game::start(WorldKind::Arena);
    game.frame(0.2, &STILL);
    assert!(!game.client.view().bad_link);
    game.frame(0.1, &STILL);
    assert!(game.client.view().bad_link);
    game.update();
    game.frame(0.0, &STILL);
    assert!(!game.client.view().bad_link);
}

#[test]
fn refusals_and_notices_are_shown_for_a_while() {
    let mut game = Game::start(WorldKind::Town);
    game.tell(ServerMsg::Refused(Refusal::ArenaLocked));
    assert_eq!(game.client.view().screen, Screen::World);
    let text = |game: &Game| game.client.view().notice.clone();
    assert_eq!(text(&game).as_deref(), Some(Refusal::ArenaLocked.text()));
    game.frame(2.0, &STILL);
    game.tell(ServerMsg::Notice(Notice::NoPortal));
    game.frame(4.0, &STILL);
    assert_eq!(text(&game).as_deref(), Some(Notice::NoPortal.text()));
    game.frame(2.0, &STILL);
    assert_eq!(text(&game), None);
}

#[test]
fn a_new_level_of_the_player_is_told_for_three_seconds() {
    let mut game = Game::start(WorldKind::Town);
    let level_up = |game: &Game, who| {
        let (tick, level) = (game.world.tick(), 8);
        let mut snapshot = game.snapshot();
        snapshot.events = vec![(game.told + 1, CombatEvent::LevelUp { who, level, tick })];
        ServerMsg::Snapshot(snapshot)
    };
    let text = |game: &Game| game.client.view().notice.clone();

    let message = level_up(&game, OTHER);
    game.tell(message);
    game.frame(0.0, &STILL);
    assert_eq!(text(&game), None);

    let message = level_up(&game, ME);
    game.tell(message);
    game.frame(2.9, &STILL);
    assert_eq!(text(&game).as_deref(), Some("Новый уровень: 8"));
    game.frame(0.2, &STILL);
    assert_eq!(text(&game), None);
}

#[test]
fn what_the_server_has_confirmed_is_not_what_is_predicted() {
    let mut game = Game::start(WorldKind::Town);
    assert_eq!(game.client.confirmed(), None, "nothing has come yet");

    let inputs = game.frames(30, &WALK);
    game.play(&inputs);
    game.update();
    let confirmed = (game.me().tick, game.me().pos);
    assert_eq!(game.client.confirmed(), Some(confirmed));

    // The client walks on alone.
    game.frames(5, &WALK);
    assert!(game.pos().x > confirmed.1.x);
    assert_eq!(game.client.confirmed(), Some(confirmed));

    game.client.on_close();
    assert_eq!(game.client.confirmed(), None);
}

/// Regression guard: «Подойдите ближе к дверце» was still there after the way through it.
#[test]
fn what_was_said_in_one_world_is_not_shown_in_the_next() {
    let list = || ServerMsg::Welcome {
        characters: Vec::new(),
    };
    let noticed = || {
        let mut game = Game::start(WorldKind::Town);
        game.tell(ServerMsg::Notice(Notice::PortalTooFar));
        assert!(game.client.view().notice.is_some());
        game
    };
    let mut game = noticed();
    let arena = Game::start(WorldKind::Arena);
    game.world = arena.world;
    game.world.leave(ME);
    game.enter();
    assert_eq!(game.client.view().world, WorldKind::Arena);
    assert_eq!(game.client.view().notice, None);

    let mut game = noticed();
    game.tell(list());
    assert_eq!(game.client.view().screen, Screen::Characters(Vec::new()));
    assert_eq!(game.client.view().notice, None);

    let mut game = noticed();
    game.tell(ServerMsg::Died(report()));
    assert_eq!(game.client.view().notice, None);

    // What is said at the list stays there when the list comes anew.
    game.tell(ServerMsg::Refused(Refusal::InUse));
    game.tell(list());
    let notice = game.client.view().notice.as_deref();
    assert_eq!(notice, Some(Refusal::InUse.text()));

    // With the connection, all of it is over but for one thing: why the server has stopped.
    for (said, stays) in [
        (ServerMsg::Notice(Notice::SaveFailed), true),
        (ServerMsg::Notice(Notice::PortalTooFar), false),
        (ServerMsg::Refused(Refusal::ArenaLocked), false),
    ] {
        let mut game = Game::start(WorldKind::Town);
        game.tell(said);
        let before = game.client.view().notice.clone();
        assert!(before.is_some());
        game.client.on_close();
        assert_eq!(game.client.view().notice, before.filter(|_| stays));
    }
}

fn report() -> DeathReport {
    DeathReport {
        killer: "Заводная мышь".to_owned(),
        rounds: 0,
        level: 1,
        gear: Default::default(),
    }
}

#[test]
fn the_report_of_a_death_stays_until_the_player_goes_on() {
    let mut game = Game::start(WorldKind::Arena);
    let report = report();
    let list = || ServerMsg::Welcome {
        characters: Vec::new(),
    };
    game.tell(ServerMsg::Died(report.clone()));
    // The server sends the list along.
    game.tell(list());
    assert_eq!(game.frame(TICK, &WALK), []);
    assert_eq!(game.client.view().screen, Screen::Dead(report));
    assert!(game.client.on_ask(game.now, &ClientMsg::ToMenu));
    game.tell(list());
    assert_eq!(game.client.view().screen, Screen::Characters(Vec::new()));
}

// --- Driver --------------------------------------------------------------------------------------

/// The far end of the sockets that a driver opens.
#[derive(Default)]
struct Line {
    attempts: usize,
    /// What the next poll brings.
    events: Vec<SocketEvent>,
    sent: Vec<ClientMsg>,
    /// What the server sends parts of when it is asked to.
    packs: Vec<Pack>,
    /// Whether the server refuses connections.
    down: bool,
    /// Whether nobody answers at all.
    silent: bool,
}

struct FakeSocket(Rc<RefCell<Line>>);

impl Socket for FakeSocket {
    fn send(&mut self, bytes: Vec<u8>) {
        let Line {
            events,
            sent,
            packs,
            ..
        } = &mut *self.0.borrow_mut();
        let asked: ClientMsg = decode(&bytes).unwrap();
        let wanted = packs.iter().find(|pack| asked == want(pack));
        let parts = wanted.into_iter().flat_map(PackPart::split);
        events.extend(parts.map(|part| message(ServerMsg::Part(part))));
        sent.push(asked);
    }

    fn poll(&mut self) -> Vec<SocketEvent> {
        std::mem::take(&mut self.0.borrow_mut().events)
    }
}

/// Without the pictures, which are nearly all of it.
fn small_bundle() -> Bundle {
    Bundle {
        pages: Vec::new(),
        sprites: BTreeMap::new(),
        ..bundle()
    }
}

/// Whoever gets a connection gets the content.
fn driver() -> (Driver, Rc<RefCell<Line>>) {
    let line = Rc::new(RefCell::new(Line::default()));
    line.borrow_mut().packs = cut(&small_bundle()).unwrap();
    let far_end = line.clone();
    let connect = move || -> Box<dyn Socket> {
        let mut line = far_end.borrow_mut();
        line.attempts += 1;
        line.events = match (line.silent, line.down) {
            (true, _) => Vec::new(),
            (false, true) => vec![SocketEvent::Closed],
            (false, false) => vec![SocketEvent::Open, message(list_of(&line.packs))],
        };
        Box::new(FakeSocket(far_end.clone()))
    };
    let shelf = Box::new(NoShelf::default());
    let driver = Driver::new("owner".to_owned(), Box::new(connect), shelf);
    (driver, line)
}

fn pump(driver: &mut Driver, now: &mut f64, secs: f64) {
    for _ in 0..(secs * 60.0).round() as usize {
        *now += TICK;
        driver.pump(*now, &STILL);
    }
}

fn hello() -> ClientMsg {
    ClientMsg::Hello {
        version: PROTOCOL_VERSION,
        profile: "owner".to_owned(),
    }
}

#[test]
fn server_loss_and_return() {
    let (mut driver, line) = driver();
    let mut now = 100.0;
    assert_eq!(driver.client.view().screen, Screen::Connecting);
    pump(&mut driver, &mut now, 0.5);
    let sent = std::mem::take(&mut line.borrow_mut().sent);
    let (content, sent): (Vec<_>, Vec<_>) = sent.into_iter().partition(is_about_packs);
    assert_eq!(sent, [hello(), ClientMsg::Ping(1)]);
    let packs = cut(&small_bundle()).unwrap();
    let turns = in_turn(&packs).into_iter();
    let expected = turns.flat_map(|pack| [want(pack), have(pack)]);
    assert_eq!(content, Vec::from_iter(expected));
    let bundle = bundle();
    let character = starter(&bundle);
    let summary = CharacterSummary {
        id: character.id,
        class: character.class,
        base: character.base,
        gear: character.gear,
        rounds_cleared: 3,
        level: 1,
    };
    let list = ServerMsg::Welcome {
        characters: vec![summary.clone()],
    };
    let message = SocketEvent::Message(encode(&list));
    line.borrow_mut().events.push(message.clone());
    pump(&mut driver, &mut now, 1.0);
    let characters = Screen::Characters(vec![summary]);
    assert_eq!(driver.client.view().screen, characters);

    // The server stops: one attempt at once, then one every second.
    line.borrow_mut().down = true;
    line.borrow_mut().events.push(SocketEvent::Closed);
    line.borrow_mut().sent.clear();
    pump(&mut driver, &mut now, 0.5);
    assert_eq!(driver.client.view().screen, Screen::ServerDown);
    assert_eq!(line.borrow().attempts, 2);
    for attempts in 3..=6 {
        pump(&mut driver, &mut now, 1.0);
        assert_eq!(driver.client.view().screen, Screen::ServerDown);
        assert_eq!(line.borrow().attempts, attempts);
    }
    // Nobody is there to hear a click.
    driver.send(ClientMsg::ToMenu);
    assert_eq!(line.borrow().sent, []);

    // It is back.
    line.borrow_mut().down = false;
    pump(&mut driver, &mut now, 1.0);
    assert_eq!(line.borrow().attempts, 7);
    assert_eq!(line.borrow().sent[0], hello());
    line.borrow_mut().events.push(message);
    pump(&mut driver, &mut now, 3.0);
    assert_eq!(driver.client.view().screen, characters);
    assert_eq!(line.borrow().attempts, 7);
    driver.send(ClientMsg::ToMenu);
    assert_eq!(line.borrow().sent.last(), Some(&ClientMsg::ToMenu));
}

#[test]
fn an_attempt_without_an_answer_is_given_up() {
    let (mut driver, line) = driver();
    line.borrow_mut().silent = true;
    let (mut now, nobody) = (100.0, Rc::strong_count(&line));
    pump(&mut driver, &mut now, 4.9);
    assert_eq!(driver.client.view().screen, Screen::Connecting);
    assert_eq!(line.borrow().attempts, 1);
    pump(&mut driver, &mut now, 0.1);
    while driver.client.view().screen == Screen::Connecting {
        assert!(now < 105.1, "still waiting");
        pump(&mut driver, &mut now, TICK);
    }
    assert_eq!(driver.client.view().screen, Screen::ServerDown);
    assert_eq!(Rc::strong_count(&line), nobody, "the attempt goes on");
    pump(&mut driver, &mut now, 10.0);
    assert_eq!(line.borrow().attempts, 3);

    // Whoever is answered stays, whether anything else comes or not.
    line.borrow_mut().events.push(SocketEvent::Open);
    pump(&mut driver, &mut now, 20.0);
    assert_eq!(line.borrow().attempts, 3);
    assert_eq!(line.borrow().sent[0], hello());
}

/// A browser may wake a hidden page so seldom that the answer has long been there.
#[test]
fn an_attempt_is_not_given_up_for_a_page_that_has_slept() {
    for told_late in [false, true] {
        let (mut driver, line) = driver();
        line.borrow_mut().silent = true;
        driver.pump(100.0, &STILL);
        if told_late {
            // The page goes on first, and only then the browser tells it.
            driver.pump(130.0, &STILL);
        }
        line.borrow_mut().events.push(SocketEvent::Open);
        driver.pump(130.1, &STILL);
        assert_eq!(line.borrow().attempts, 1);
        assert_eq!(line.borrow().sent[0], hello());
    }
}

fn message(message: ServerMsg) -> SocketEvent {
    SocketEvent::Message(encode(&message))
}

fn no_characters() -> SocketEvent {
    message(ServerMsg::Welcome {
        characters: Vec::new(),
    })
}

/// A driver whose character has just died, and the time.
fn dead() -> (Driver, Rc<RefCell<Line>>, f64) {
    let (mut driver, line) = driver();
    let mut now = 0.0;
    pump(&mut driver, &mut now, 0.5);
    let died = message(ServerMsg::Died(report()));
    line.borrow_mut().events = vec![died, no_characters()];
    pump(&mut driver, &mut now, 0.5);
    assert_eq!(driver.client.view().screen, Screen::Dead(report()));
    line.borrow_mut().sent.clear();
    (driver, line, now)
}

fn asked_for_the_list(line: &RefCell<Line>) -> usize {
    let sent = &line.borrow().sent;
    sent.iter().filter(|m| **m == ClientMsg::ToMenu).count()
}

/// Regression guard: «Сервер остановлен» took the place of the report.
#[test]
fn the_report_of_a_death_outlives_the_connection() {
    let (mut driver, line, mut now) = dead();
    let dead = Screen::Dead(report());
    line.borrow_mut().down = true;
    line.borrow_mut().events.push(SocketEvent::Closed);
    pump(&mut driver, &mut now, 3.0);
    assert_eq!(driver.client.view().screen, dead);
    assert!(line.borrow().attempts >= 3, "nobody tries again");

    // The server is back, and its list does not cover the report either.
    line.borrow_mut().down = false;
    pump(&mut driver, &mut now, 1.0);
    assert_eq!(line.borrow().sent[0], hello());
    assert_eq!(driver.client.view().screen, dead);
    line.borrow_mut().events.push(no_characters());
    pump(&mut driver, &mut now, 0.5);
    assert_eq!(driver.client.view().screen, dead);
    driver.send(ClientMsg::ToMenu);
    assert_eq!(asked_for_the_list(&line), 1);
    line.borrow_mut().events.push(no_characters());
    pump(&mut driver, &mut now, 0.5);
    let list = Screen::Characters(Vec::new());
    assert_eq!(driver.client.view().screen, list);
}

#[test]
fn from_the_report_of_a_death_there_is_a_way_on_without_a_connection() {
    let (mut driver, line, mut now) = dead();
    line.borrow_mut().down = true;
    line.borrow_mut().events.push(SocketEvent::Closed);
    pump(&mut driver, &mut now, 0.5);
    driver.send(ClientMsg::ToMenu);
    assert_eq!(asked_for_the_list(&line), 0);
    // At once, and not only after the next attempt.
    assert_eq!(driver.client.view().screen, Screen::ServerDown);
    let attempts = line.borrow().attempts;
    pump(&mut driver, &mut now, 2.0);
    assert_eq!(driver.client.view().screen, Screen::ServerDown);
    assert_eq!(line.borrow().attempts, attempts + 2);
    line.borrow_mut().down = false;
    pump(&mut driver, &mut now, 1.0);
    line.borrow_mut().events.push(no_characters());
    pump(&mut driver, &mut now, 0.5);
    let list = Screen::Characters(Vec::new());
    assert_eq!(driver.client.view().screen, list);

    // The connection ends between the click and the answer.
    let (mut driver, line, mut now) = dead();
    driver.send(ClientMsg::ToMenu);
    assert_eq!(asked_for_the_list(&line), 1);
    line.borrow_mut().down = true;
    line.borrow_mut().events.push(SocketEvent::Closed);
    pump(&mut driver, &mut now, 0.5);
    assert_eq!(driver.client.view().screen, Screen::ServerDown);
}

/// Nobody can be deleted, so a second click must not make a second character.
#[test]
fn nothing_more_is_asked_for_before_the_answer() {
    let create = || ClientMsg::Create {
        class: ClassId("soldier".to_owned()),
    };
    let play = || ClientMsg::Play { id: 1 };
    let (mut driver, line) = driver();
    let mut now = 0.0;
    pump(&mut driver, &mut now, 0.5);
    line.borrow_mut().events.push(no_characters());
    pump(&mut driver, &mut now, 0.5);
    let asked = |line: &RefCell<Line>| {
        let sent = std::mem::take(&mut line.borrow_mut().sent);
        let mut asked = sent.into_iter();
        asked.find(|m| {
            !matches!(m, ClientMsg::Ping(_) | ClientMsg::Hello { .. }) && !is_about_packs(m)
        })
    };
    assert_eq!(asked(&line), None);

    let refusal = |refusal| Some(message(ServerMsg::Refused(refusal)));
    for (request, answer) in [
        (create(), Some(no_characters())),
        (create(), refusal(Refusal::Limit)),
        (play(), refusal(Refusal::InUse)),
        (create(), Some(SocketEvent::Closed)),
        // There is none at all.
        (play(), None),
        (create(), None),
    ] {
        assert!(!driver.client.view().waiting);
        driver.send(request.clone());
        assert_eq!(asked(&line), Some(request));
        // These want no answer.
        for other in [ClientMsg::Hidden, ClientMsg::Escape] {
            driver.send(other.clone());
            assert_eq!(asked(&line), Some(other));
        }
        for _ in 0..3 {
            pump(&mut driver, &mut now, 0.5);
            assert!(driver.client.view().waiting);
            driver.send(create());
            driver.send(play());
        }
        assert_eq!(asked(&line), None);
        let wait = if answer.is_some() { 1.5 } else { 4.0 };
        line.borrow_mut().events.extend(answer);
        pump(&mut driver, &mut now, wait);
        asked(&line);
    }

    // The server answers nothing to someone who is in a world by then.
    driver.send(create());
    let bundle = bundle();
    let enter = enter(&bundle);
    line.borrow_mut().packs = cut(&bundle).unwrap();
    let list = message(list_of(&line.borrow().packs));
    line.borrow_mut().events = vec![list, enter];
    pump(&mut driver, &mut now, 0.1);
    assert_eq!(driver.client.view().screen, Screen::World);
    assert!(!driver.client.view().waiting);
    for _ in 0..2 {
        driver.send(ClientMsg::ToMenu);
    }
    assert_eq!(asked_for_the_list(&line), 1);
}

/// The player has asked for the list, so it may take the place of the report whenever it comes.
#[test]
fn a_late_answer_still_counts() {
    let (mut driver, line, mut now) = dead();
    driver.send(ClientMsg::ToMenu);
    pump(&mut driver, &mut now, 10.0);
    assert_eq!(driver.client.view().screen, Screen::Dead(report()));
    line.borrow_mut().events.push(no_characters());
    pump(&mut driver, &mut now, 0.5);
    let list = Screen::Characters(Vec::new());
    assert_eq!(driver.client.view().screen, list);
}

/// Into the town.
fn enter(bundle: &Bundle) -> SocketEvent {
    enter_world(bundle, WorldKind::Town)
}

fn enter_world(bundle: &Bundle, world: WorldKind) -> SocketEvent {
    let character = starter(bundle);
    message(ServerMsg::Enter {
        world,
        map: map_of(world).to_owned(),
        tick: 100,
        you: ME,
        state: PlayerState::enter(&character, &bundle.content, vec2(5.0, 5.0), 100),
        character,
        events: Vec::new(),
        seen_event: 0,
    })
}

#[test]
fn a_connection_that_is_given_up_begins_anew_when_the_player_is_back() {
    let (mut driver, line) = driver();
    let mut now = 0.0;
    pump(&mut driver, &mut now, 0.5);
    let bundle = bundle();
    let enter = enter(&bundle);
    line.borrow_mut().packs = cut(&bundle).unwrap();
    let list = message(list_of(&line.borrow().packs));
    line.borrow_mut().events = vec![list, enter];
    pump(&mut driver, &mut now, 0.1);
    assert_eq!(driver.client.view().screen, Screen::World);
    let sockets = Rc::strong_count(&line);

    driver.leave();
    // The server is not to blame, so nothing says that it is down.
    assert_eq!(driver.client.view().screen, Screen::Connecting);
    assert_eq!(Rc::strong_count(&line), sockets - 1, "the socket is open");
    line.borrow_mut().sent.clear();
    driver.send(ClientMsg::ToMenu);
    assert_eq!(line.borrow().sent, []);
    assert_eq!(line.borrow().attempts, 1);

    // At once, however short the time since the last attempt is.
    pump(&mut driver, &mut now, TICK);
    assert_eq!(line.borrow().attempts, 2);
    assert_eq!(line.borrow().sent[0], hello());
}

#[test]
fn a_wrong_version_stops_reconnecting() {
    let refused = || {
        let refusal = message(ServerMsg::Refused(Refusal::Version { server: 99 }));
        vec![refusal, SocketEvent::Closed]
    };
    let (mut driver, line) = driver();
    let mut now = 0.0;
    pump(&mut driver, &mut now, 0.5);
    line.borrow_mut().events = refused();
    pump(&mut driver, &mut now, 10.0);
    assert_eq!(driver.client.view().screen, Screen::WrongVersion);
    assert_eq!(line.borrow().attempts, 1);
    // A page that was hidden for long leaves. That mends nothing.
    driver.leave();
    pump(&mut driver, &mut now, 10.0);
    assert_eq!(driver.client.view().screen, Screen::WrongVersion);
    assert_eq!(line.borrow().attempts, 1);

    // The report of a death comes first.
    let (mut driver, line, mut now) = dead();
    line.borrow_mut().events = refused();
    pump(&mut driver, &mut now, 10.0);
    assert_eq!(driver.client.view().screen, Screen::Dead(report()));
    assert_eq!(line.borrow().attempts, 1);
    driver.send(ClientMsg::ToMenu);
    pump(&mut driver, &mut now, 10.0);
    assert_eq!(driver.client.view().screen, Screen::WrongVersion);
    assert_eq!(line.borrow().attempts, 1);
}

#[test]
fn a_message_that_makes_no_sense_ends_the_connection() {
    let (mut driver, line) = driver();
    let mut now = 0.0;
    pump(&mut driver, &mut now, 0.5);
    line.borrow_mut().down = true;
    // What has come after it is not heard any more.
    let nonsense = SocketEvent::Message(vec![200, 1, 2]);
    line.borrow_mut().events = vec![nonsense, no_characters()];
    pump(&mut driver, &mut now, TICK);
    assert_eq!(driver.client.view().screen, Screen::ServerDown);
    let notice = |driver: &Driver| driver.client.view().notice.clone();
    let unclear = notice(&driver).expect("the player is not told why");
    // Attempts that fail say nothing new.
    pump(&mut driver, &mut now, 4.5);
    assert_eq!(line.borrow().attempts, 5);
    assert_eq!(notice(&driver), Some(unclear.clone()));

    // Nor is there a way on when a part of the content is missing.
    line.borrow_mut().down = false;
    pump(&mut driver, &mut now, 6.0);
    assert_eq!(notice(&driver), None);
    line.borrow_mut().down = true;
    let packs = cut(&bundle()).unwrap();
    line.borrow_mut().events = vec![message(list_of(&packs))];
    pump(&mut driver, &mut now, TICK);
    assert_eq!(line.borrow().sent.last(), Some(&want(&packs[0])));
    let [_, second] = halves(&packs[0]);
    line.borrow_mut().events = vec![message(second)];
    pump(&mut driver, &mut now, TICK);
    assert_eq!(driver.client.view().screen, Screen::ServerDown);
    assert_ne!(
        notice(&driver).expect("the player is not told why"),
        unclear
    );
}

/// Nothing is wrong with the pack but that it does not come in parts, which makes it too large for one
/// message. The socket of the browser leaves such a message empty.
#[test]
fn a_pack_in_one_message_ends_the_connection_in_the_same_way() {
    let end = |bytes| {
        let (mut driver, line) = driver();
        let mut now = 0.0;
        pump(&mut driver, &mut now, 0.5);
        line.borrow_mut().down = true;
        line.borrow_mut().events = vec![SocketEvent::Message(bytes)];
        pump(&mut driver, &mut now, TICK);
        let view = driver.client.view();
        (view.screen.clone(), view.notice.clone())
    };
    let unclear = end(vec![200, 1, 2]);
    assert!(matches!(unclear, (Screen::ServerDown, Some(_))));
    let packs = cut(&bundle()).unwrap();
    let largest = packs
        .into_iter()
        .max_by_key(|pack| pack.info.bytes)
        .unwrap();
    let whole = encode(&ServerMsg::Part(PackPart {
        pack: largest.info.hash,
        total: largest.info.bytes,
        start: 0,
        bytes: largest.packed,
    }));
    assert!(whole.len() > MAX_SERVER_MESSAGE);
    for bytes in [whole, Vec::new()] {
        assert_eq!(end(bytes), unclear);
    }
}

// --- The developer panel -------------------------------------------------------------------------

/// Both sides agree at once on the place, the health and the shots in the air, and nothing looks like
/// a bad link.
#[test]
fn whoever_is_moved_goes_on_from_there() {
    let fire = Intent {
        buttons: SHOOT,
        ..WALK
    };
    let mut game = Game::start(WorldKind::Arena);
    let inputs = game.frames(10, &fire);
    game.play(&inputs);
    game.update();
    // The next shot is due in the middle of these, and the client fires it from where it is.
    let inputs = game.frames(20, &fire);
    game.play(&inputs[..4]);
    let to = game.me().pos + vec2(-3.0, -6.0);
    game.world.dev(ME, &DevCommand::Move(to)).unwrap();
    game.world.dev(ME, &DevCommand::OwnHealth(50)).unwrap();
    game.play(&inputs[4..6]);
    game.update();
    assert_near(game.me().pos, to + vec2(2.0 * STRIDE, 0.0));

    // The rest of what the player was doing is done from there, a moment later also on the screen.
    let more = game.frames(6, &fire);
    assert_near(game.whole_steps(), to + vec2(22.0 * STRIDE, 0.0));
    game.play(&[&inputs[6..], &more].concat());
    assert_near(game.whole_steps(), game.me().pos);
    assert_eq!(game.shown(), game.fired());
    assert!(!game.shown().is_empty());
    for _ in 0..30 {
        game.update();
        let inputs = game.frames(4, &fire);
        game.play(&inputs);
        assert_near(game.whole_steps(), game.me().pos);
        assert_eq!(game.client.view().me.hp, game.me().hp);
        assert_eq!(game.shown(), game.fired());
        assert!(!game.client.view().bad_link);
    }
    assert!(game.me().hp < 110.0, "{}", game.me().hp);
}

impl Game {
    /// What the client asks for of its own accord right before the next inputs.
    fn wishes(&mut self) -> Vec<DevCommand> {
        self.now += 1.5 * TICK;
        let mut sent = self.client.frame(self.now, &STILL);
        sent.retain(|message| !matches!(message, ClientMsg::Ping(_)) && !is_about_packs(message));
        let inputs = matches!(sent.pop(), Some(ClientMsg::Inputs { .. }));
        assert!(inputs, "{sent:?}");
        let wishes = sent.into_iter().map(|message| match message {
            ClientMsg::Dev { you, command } => {
                assert_eq!(you, ME);
                command
            }
            other => panic!("{other:?}"),
        });
        wishes.collect()
    }

    fn switch(&mut self, switches: Switches) {
        let message = self.client.develop(DevCommand::Switches(switches)).unwrap();
        assert!(self.client.on_ask(self.now, &message));
    }
}

const SAFE: Switches = Switches {
    safe: true,
    still: false,
};

/// Nothing hurts the player on the screen either, or its health would jump back all the time.
#[test]
fn a_switch_holds_from_one_stay_to_the_next() {
    let mut game = Game::start(WorldKind::Arena);
    let hurt = |game: &mut Game| {
        let inputs = game.frames(4, &STILL);
        game.play(&inputs);
        game.update();
        let (tick, pos) = (inputs[3].tick + 2, game.me().pos);
        game.fire("mine", tick, pos);
        let before = game.client.view().me.hp;
        let inputs = game.frames(4, &STILL);
        let hurt = game.client.view().me.hp < before;
        game.play(&inputs);
        hurt
    };
    assert!(hurt(&mut game));
    game.switch(SAFE);
    assert_eq!(game.client.switches(), SAFE);
    assert!(!hurt(&mut game));

    // The world of the next stay does not know of it, so it is told once, before anything is played.
    for lost in [false, true] {
        game.world.leave(ME);
        if lost {
            game.client.on_close();
            game.client.on_open();
            bring(&mut game.client, game.now, &game.bundle);
        }
        game.enter();
        assert_eq!(game.wishes(), [DevCommand::Switches(SAFE)], "{lost}");
        assert_eq!(game.wishes(), []);
        assert!(!hurt(&mut game));
    }

    game.switch(Switches::default());
    assert!(hurt(&mut game));
    game.world.leave(ME);
    game.enter();
    assert_eq!(game.wishes(), []);
}

/// One that is not started for developers says so and plays on. One that is built for players does
/// not understand and closes the connection, again and again if it were asked again and again.
#[test]
fn a_server_for_players_is_asked_only_once() {
    for (refusal, closes) in [(Refusal::NoDev, false), (Refusal::Malformed, true)] {
        let mut game = Game::start(WorldKind::Arena);
        game.switch(SAFE);
        game.tell(ServerMsg::Refused(refusal));
        assert_eq!(game.client.switches(), Switches::default());
        if closes {
            game.client.on_close();
            game.client.on_open();
            bring(&mut game.client, game.now, &game.bundle);
            game.tell(ServerMsg::Welcome {
                characters: Vec::new(),
            });
        }
        game.frame(1.0, &STILL);
        let notice = game.client.view().notice.as_deref();
        assert_eq!(notice, Some(Refusal::NoDev.text()));
        game.world.leave(ME);
        game.enter();
        assert_eq!(game.wishes(), []);
    }

    // Nobody has asked for anything of the kind.
    let mut game = Game::start(WorldKind::Arena);
    game.tell(ServerMsg::Refused(Refusal::Malformed));
    let notice = game.client.view().notice.as_deref();
    assert_eq!(notice, Some(Refusal::Malformed.text()));
}
