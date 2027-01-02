//! A whole run on a real server, in real time. Three players have the client of the game, as the app has
//! it: one wins and takes its loot home, one watches the first, and one dies. In a second test, they meet
//! in the town, and things change hands.

mod common;

use std::fmt::{self, Debug, Formatter};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use client::{Client, Driver, Intent, NoShelf, OtherView, Screen, ViewState, connect, nearest_bag};
use common::{config, on_disk, write_content};
use glam::Vec2;
use protocol::{ClientMsg, DeathReport};
use rusqlite::Connection;
use server::store::Store;
use server::{FIXED, SHIPPED, TestHooks};
use sim::arena::ArenaPhase;
use sim::character::{CharacterSummary, Item};
use sim::defs::{Content, EnemyDefId, ItemKind};
use sim::inventory::InvAction;
use sim::player::{ABILITY, HEAL, SHOOT};
use sim::world::WorldKind;
use sim::{TICK_RATE, Tick};
use tempfile::TempDir;
use tokio::time::sleep;

const WINNER: &str = "winner";
const WATCHER: &str = "watcher";
const LOSER: &str = "loser";
const FRAME: Duration = Duration::from_nanos(1_000_000_000 / TICK_RATE as u64);
/// How near to a place is there, in tiles.
const THERE: f32 = 0.5;
/// For the whole run, which takes less than a minute.
const LONGEST_RUN: Duration = Duration::from_secs(120);
/// How many ticks behind its place on the server the others see a player who walks: they see it 4 ticks
/// before the last snapshot, and the next one comes 2 ticks later.
const BEHIND: f32 = 6.0;
/// The same when snapshots come unevenly. The moment shown is then up to 10 ticks off, and beyond that it
/// jumps to where it should be.
const FAR_BEHIND: f32 = BEHIND + 10.0;
/// How many ticks after one player has heard of something all the others surely have, too.
const SURELY: Tick = 15;

/// What a bot does until it is told otherwise.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Plan {
    /// Stands where it is.
    Wait,
    /// Takes the first character into the town, and makes one if there is none.
    Play,
    ToThePortal,
    Fight,
    /// Runs into the boss and does nothing about it.
    Perish,
    ToTheLoot,
}

struct Bot {
    name: &'static str,
    server: SocketAddr,
    driver: Driver,
    plan: Plan,
}

impl Bot {
    fn new(name: &'static str, server: SocketAddr) -> Self {
        let connect = move || connect(&format!("ws://{server}/ws"), None);
        Self {
            name,
            server,
            driver: Driver::new(
                name.to_owned(),
                Box::new(connect),
                Box::new(NoShelf::default()),
            ),
            plan: Plan::Wait,
        }
    }

    /// Closes the game and opens it again.
    fn start_again(&mut self) {
        *self = Self::new(self.name, self.server);
    }

    fn client(&self) -> &Client {
        &self.driver.client
    }

    fn view(&self) -> &ViewState {
        self.client().view()
    }

    fn is_in(&self, world: WorldKind) -> bool {
        self.view().screen == Screen::World && self.view().world == world
    }

    fn list(&self) -> Option<&[CharacterSummary]> {
        match &self.view().screen {
            Screen::Characters(list) => Some(list),
            _ => None,
        }
    }

    fn report(&self) -> Option<&DeathReport> {
        match &self.view().screen {
            Screen::Dead(report) => Some(report),
            _ => None,
        }
    }

    /// What share of its health it has left.
    fn health(&self) -> f32 {
        let me = &self.view().me;
        me.hp / me.max_hp
    }

    /// How many rounds the character has got through, as it is on disk.
    fn rounds(&self) -> Option<u32> {
        Some(self.client().character()?.rounds_cleared)
    }

    /// Whether the server has it that near to `place`. What the bot sees itself is ahead of that.
    fn is_near(&self, place: Vec2, tiles: f32) -> bool {
        let here = self.client().confirmed();
        here.is_some_and(|(_, pos)| pos.distance(place) < tiles)
    }

    /// The door to the rug.
    fn portal(&self) -> Option<Vec2> {
        let mut doors = self.client().map()?.portals.iter();
        let rug = doors.find(|portal| portal.to == WorldKind::Arena);
        rug.map(|portal| portal.centre)
    }

    fn is_at_the_portal(&self) -> bool {
        self.portal().is_some_and(|place| self.is_near(place, 1.0))
    }

    /// What it sees of `other`.
    fn sees(&self, other: &Self) -> Option<&OtherView> {
        let you = other.client().you()?;
        self.view().others.iter().find(|seen| seen.id == you)
    }

    /// Whether it sees what `other` is and how well it is.
    fn knows(&self, other: &Self) -> bool {
        self.sees(other).is_some_and(|seen| {
            let class = &other.view().me.class;
            seen.class == *class && (seen.hp - other.health()).abs() < 0.01
        })
    }

    /// The first piece of gear in the bag that it reaches into, and how to take it.
    fn finds_gear(&self) -> Option<(InvAction, Item)> {
        let items = &self.client().bundle()?.content.items;
        let is_gear = |item: &Item| matches!(items[&item.def].kind, ItemKind::Gear { .. });
        let bag = nearest_bag(self.view())?;
        let mut places = (0..).zip(&bag.items);
        places.find_map(|(place, item)| {
            let gear = item.clone().filter(is_gear)?;
            Some((InvAction::Take(bag.id, place), gear))
        })
    }

    /// Whether it sees `thing` on the floor.
    fn sees_lying(&self, thing: &Item) -> bool {
        let mut things = self.view().loot.iter().flat_map(|bag| &bag.items);
        things.any(|item| item.as_ref() == Some(thing))
    }

    /// Whether the server has told it that it is on disk with `thing`.
    fn has(&self, thing: &Item) -> bool {
        let character = self.client().character();
        character.is_some_and(|character| character.items().any(|item| item == thing))
    }

    fn handle(&mut self, action: InvAction) {
        let request = self.client().handle(action);
        self.driver.send(request.expect("not in the world"));
    }

    fn go_on(&mut self, now: f64) {
        let intent = self.intent();
        self.driver.pump(now, &intent);
        if self.plan == Plan::Play
            && !self.view().waiting
            && let Some(request) = self.request()
        {
            self.driver.send(request);
        }
    }

    /// What it asks for at the list of characters.
    fn request(&self) -> Option<ClientMsg> {
        if let Some(character) = self.list()?.first() {
            return Some(ClientMsg::Play { id: character.id });
        }
        let classes = &self.client().bundle()?.content.classes;
        let class = classes.keys().next()?.clone();
        Some(ClientMsg::Create { class })
    }

    fn intent(&self) -> Intent {
        let view = self.view();
        if view.screen != Screen::World {
            return Intent::NOTHING;
        }
        let boss = view.enemies.iter().find(|enemy| enemy.boss);
        let goal = match self.plan {
            Plan::Wait | Plan::Play => None,
            Plan::ToThePortal => self.portal(),
            Plan::Fight | Plan::Perish => boss.map(|boss| boss.pos).or(view.mark()),
            Plan::ToTheLoot => view.loot.first().map(|bag| bag.pos),
        };
        let way = goal.map_or(Vec2::ZERO, |goal| goal - view.me.pos);
        let mut buttons = 0;
        if self.plan == Plan::Fight && boss.is_some() {
            buttons |= SHOOT | ABILITY;
        }
        if self.plan != Plan::Perish && self.health() < 0.5 {
            buttons |= HEAL;
        }
        Intent {
            mv: (way.length() > THERE).then(|| way.to_angle()),
            aim: way.to_angle(),
            buttons,
        }
    }
}

/// What matters when something does not come.
impl Debug for Bot {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        let view = self.view();
        write!(f, "{}, {:?}: ", self.name, self.plan)?;
        if view.screen == Screen::World {
            write!(f, "{:?} at {:?}, ", view.world, self.client().confirmed())?;
            write!(
                f,
                "{} health, {:?}, ",
                view.me.hp,
                self.client().character()
            )?;
            write!(
                f,
                "lap {}, {:?}, {:?}, ",
                view.lap, view.phase, view.enemies
            )?;
            write!(f, "others {:?}, loot {:?}, ", view.others, view.loot)?;
        } else {
            write!(f, "{:?}, waiting {}, ", view.screen, view.waiting)?;
        }
        write!(f, "notice {:?}", view.notice)
    }
}

struct Party {
    start: Instant,
    /// How many tiles a newcomer walks in a tick.
    step: f32,
    winner: Bot,
    watcher: Bot,
    loser: Bot,
}

impl Party {
    fn new(server: SocketAddr, content: &Content) -> Self {
        let rules = &content.rules.player;
        let (_, class) = content.classes.first_key_value().unwrap();
        let extra = class.base.spd as f32 - rules.stat_origin as f32;
        let speed = rules.speed_base + rules.speed_per_point * extra;
        Self {
            start: Instant::now(),
            step: speed.min(rules.speed_max) / TICK_RATE as f32,
            winner: Bot::new(WINNER, server),
            watcher: Bot::new(WATCHER, server),
            loser: Bot::new(LOSER, server),
        }
    }

    fn all(&mut self) -> [&mut Bot; 3] {
        [&mut self.winner, &mut self.watcher, &mut self.loser]
    }

    fn are_all(&self, what: impl Fn(&Bot) -> bool) -> bool {
        what(&self.winner) && what(&self.watcher) && what(&self.loser)
    }

    fn plan(&mut self, plan: Plan) {
        for bot in self.all() {
            bot.plan = plan;
        }
    }

    /// Everyone goes on until `done`.
    async fn until(&mut self, what: &str, mut done: impl FnMut(&Self) -> bool) {
        let start = Instant::now();
        while !done(self) {
            if self.start.elapsed() > LONGEST_RUN {
                let bots = [&self.winner, &self.watcher, &self.loser];
                panic!("waits too long for {what}: {bots:#?}");
            }
            let (frame, now) = (Instant::now(), self.start.elapsed().as_secs_f64());
            for bot in self.all() {
                bot.go_on(now);
            }
            sleep(FRAME.saturating_sub(frame.elapsed())).await;
        }
        let (now, took) = (self.start.elapsed(), start.elapsed());
        println!("{now:5.1?}: {what}, after {took:.1?}");
    }

    /// How many tiles the watcher sees the winner from where the server has it. What the winner sees of
    /// itself is ahead of that, by as much as its way to the server takes.
    fn behind(&self) -> Option<f32> {
        let seen = self.watcher.sees(&self.winner)?;
        let (_, pos) = self.winner.client().confirmed()?;
        Some(seen.pos.distance(pos))
    }

    /// The same, but only while the winner walks. To see someone who stands is no art.
    fn behind_on_the_way(&self) -> Option<f32> {
        self.winner.intent().mv.and(self.behind())
    }

    async fn gather_in_the_town(&mut self) {
        self.plan(Plan::Play);
        self.until("everyone in the town", |party| {
            party.are_all(|bot| bot.is_in(WorldKind::Town))
        })
        .await;
    }

    /// Goes on until the server has told everyone what one of them knows by now, and checks all of that
    /// time who sees what.
    async fn until_all_know(&mut self, what: &str, check: impl Fn(&Self)) {
        let now = self.winner.view().tick as Tick;
        let heard = |bot: &Bot| {
            let last = bot.client().confirmed();
            last.is_some_and(|(tick, _)| tick > now + SURELY)
        };
        self.until(what, |party| {
            check(party);
            party.are_all(heard)
        })
        .await;
    }

    fn assert_others_see_nothing(&self) {
        for bot in [&self.watcher, &self.loser] {
            assert_eq!(bot.view().loot, [], "{} sees too much", bot.name);
        }
    }

    async fn go_to_the_portal(&mut self) {
        self.winner.plan = Plan::ToThePortal;
        // The others stay behind for a while, or the watcher would see the winner where it is itself.
        let mut behind = Vec::new();
        let ahead = |party: &Self| {
            behind.extend(party.behind_on_the_way());
            let others = party.watcher.view().me.pos;
            party.winner.view().me.pos.distance(others) > 7.0
        };
        self.until("the winner to be ahead", ahead).await;
        assert_near(behind, self.step);
        self.plan(Plan::ToThePortal);
        let there = |party: &Self| {
            party.winner.is_at_the_portal()
                && party.watcher.knows(&party.winner)
                && party.behind() == Some(0.0)
        };
        self.until("the watcher to see the winner at the portal", there)
            .await;
        self.until("everyone at the portal", |party| {
            party.are_all(Bot::is_at_the_portal)
        })
        .await;
    }

    async fn win_the_first_round(&mut self) {
        (self.winner.plan, self.watcher.plan) = (Plan::Fight, Plan::Fight);
        let mut behind = Vec::new();
        let mut seen = false;
        self.until("the first victory", |party| {
            behind.extend(party.behind_on_the_way());
            seen |= party.watcher.knows(&party.winner);
            party.are_all(|bot| bot.rounds() == Some(1))
        })
        .await;
        assert_near(behind, self.step);
        assert!(seen, "the watcher has not seen the winner as it is");
    }

    /// The loser dies of `boss`.
    async fn lose(&mut self, boss: &str) {
        self.plan(Plan::Wait);
        self.loser.plan = Plan::Perish;
        // The watcher sees every wound later than the loser does, and by then the next one may be there.
        // One volley cannot kill, so there are some.
        let mut had = Vec::new();
        let mut hurt = false;
        self.until("the death of the loser", |party| {
            had.push(party.loser.health());
            let seen = party.watcher.sees(&party.loser).map(|seen| seen.hp);
            hurt |= seen
                .is_some_and(|seen| seen < 1.0 && had.iter().any(|had| (had - seen).abs() < 0.01));
            party.loser.report().is_some()
        })
        .await;
        assert!(hurt, "the watcher has not seen that the loser was hurt");
        let report = self.loser.report().unwrap();
        assert_eq!((&*report.killer, report.rounds), (boss, 1));

        let nobody = |party: &Self| party.loser.list() == Some(&[]);
        self.loser.driver.send(ClientMsg::ToMenu);
        self.until("the list without the dead", nobody).await;
        self.loser.start_again();
        self.until("the same list after a new start", nobody).await;
    }

    /// The winner takes a piece of gear out of its bag and puts it on. That takes no luck: content in which
    /// a boss may leave none is refused.
    async fn wear_what_is_found(&mut self) -> Item {
        // Nobody goes on to the next round.
        self.plan(Plan::Wait);
        self.winner.plan = Plan::ToTheLoot;
        self.until("gear within reach", |party| {
            party.winner.finds_gear().is_some()
        })
        .await;
        let (take, gear) = self.winner.finds_gear().unwrap();
        self.winner.handle(take);
        let place = |party: &Self| {
            let bag = &party.winner.client().character()?.bag;
            bag.iter().position(|item| item.as_ref() == Some(&gear))
        };
        self.until("the gear in the backpack", |party| place(party).is_some())
            .await;
        let place = place(self).unwrap();
        self.winner.handle(InvAction::Equip(place as u8));
        self.until("the gear on the winner", |party| {
            let character = party.winner.client().character();
            character.is_some_and(|character| character.gear.contains(&Some(gear.clone())))
        })
        .await;
        gear
    }

    /// Everyone who is still on the rug goes home, and that is the end of the run.
    async fn escape(&mut self, gear: &Item) {
        self.plan(Plan::Wait);
        self.winner.driver.send(ClientMsg::Escape);
        self.until("the winner at home", |party| {
            party.winner.is_in(WorldKind::Town)
        })
        .await;
        let character = self.winner.client().character().unwrap();
        assert!(character.gear.contains(&Some(gear.clone())));
        self.watcher.driver.send(ClientMsg::Escape);
        self.until("the watcher at home", |party| {
            party.watcher.is_in(WorldKind::Town)
        })
        .await;
    }

    async fn start_the_winner_again(&mut self, gear: &Item) {
        self.winner.start_again();
        self.until("the list of the winner", |party| {
            party.winner.list().is_some()
        })
        .await;
        let [character] = self.winner.list().unwrap() else {
            panic!("{:?}", self.winner);
        };
        assert_eq!(character.rounds_cleared, 3);
        assert!(character.gear.contains(&Some(gear.clone())));
        self.winner.plan = Plan::Play;
        self.until("the winner in the town again", |party| {
            party.winner.is_in(WorldKind::Town)
        })
        .await;
    }

    /// The winner goes to the rug alone, where all begins anew with `boss`.
    async fn begin_anew(&mut self, boss: &EnemyDefId) {
        self.winner.plan = Plan::ToThePortal;
        self.until("the winner at the portal", |party| {
            party.winner.is_at_the_portal()
        })
        .await;
        self.winner.driver.send(ClientMsg::EnterPortal);
        self.until("a new run", |party| {
            let view = party.winner.view();
            view.world == WorldKind::Arena && view.phase != ArenaPhase::Empty
        })
        .await;
        let view = self.winner.view();
        let first = matches!(view.phase, ArenaPhase::Countdown { round: 1, .. });
        assert!(first && view.lap == 0, "{:?}", self.winner);
        self.until("the first boss", |party| {
            let mut enemies = party.winner.view().enemies.iter();
            enemies.any(|enemy| enemy.boss && enemy.kind == *boss)
        })
        .await;
    }
}

/// `behind` tells for every frame how many tiles behind a player was seen. When the computer is busy, the
/// picture may stop for a moment, so some of them may be worse.
#[track_caller]
fn assert_near(mut behind: Vec<f32>, step: f32) {
    let frames = behind.len();
    assert!(frames > 30, "only {frames} frames");
    behind.sort_unstable_by(f32::total_cmp);
    let (half, most) = (behind[frames / 2], behind[frames * 9 / 10]);
    println!("half of the time {half} tiles behind, mostly {most}");
    assert!(
        half <= BEHIND * step,
        "half of the time {half} tiles behind"
    );
    assert!(
        most <= FAR_BEHIND * step,
        "a tenth of the time {most} tiles behind"
    );
}

fn hooks() -> TestHooks {
    TestHooks {
        invulnerable: [WINNER, WATCHER].map(str::to_owned).into(),
        hp_mul: 0.1,
        pause_mul: 0.2,
        ..TestHooks::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn full_run() {
    let dir = TempDir::new().unwrap();
    write_content(SHIPPED, dir.path(), &[]);
    let content = content::load(&dir.path().join("content")).unwrap().content;
    let Content { rules, enemies, .. } = &content;
    let bosses = &rules.arena.rounds;
    let server = server::start(config(dir.path(), hooks())).await.unwrap();

    let mut party = Party::new(server.addr, &content);
    party.gather_in_the_town().await;
    party.go_to_the_portal().await;
    party.plan(Plan::Wait);
    for bot in party.all() {
        bot.driver.send(ClientMsg::EnterPortal);
    }
    party
        .until("everyone on the rug", |party| {
            party.are_all(|bot| bot.is_in(WorldKind::Arena))
        })
        .await;

    party.win_the_first_round().await;
    party.lose(&enemies[&bosses[1]].name).await;
    (party.winner.plan, party.watcher.plan) = (Plan::Fight, Plan::Fight);
    for (victory, rounds) in [("the second victory", 2), ("the third victory", 3)] {
        party
            .until(victory, |party| party.winner.rounds() == Some(rounds))
            .await;
    }

    let gear = party.wear_what_is_found().await;
    party.escape(&gear).await;
    party.start_the_winner_again(&gear).await;
    party.begin_anew(&bosses[0]).await;
    server.shutdown().await;
}

/// The 24 comes from `data/`: the mouse is a prize worth 120, a newcomer's level costs 60
/// (`xp_first`), and a prize gives at most `prize_share` = 0.4 of it. Whoever changes these numbers
/// updates the one here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_soldier_gets_experience_for_the_mouse() {
    let dir = TempDir::new().unwrap();
    write_content(SHIPPED, dir.path(), &[]);
    let content = content::load(&dir.path().join("content")).unwrap().content;
    let server = server::start(config(dir.path(), hooks())).await.unwrap();
    let mut party = Party::new(server.addr, &content);
    party.gather_in_the_town().await;
    party.plan(Plan::Wait);
    party.winner.plan = Plan::ToThePortal;
    party
        .until("the winner at the portal", |party| {
            party.winner.is_at_the_portal()
        })
        .await;
    party.winner.driver.send(ClientMsg::EnterPortal);
    party.winner.plan = Plan::Fight;
    let learned = |party: &Party| {
        let character = party.winner.client().character();
        character.is_some_and(|character| character.xp > 0)
    };
    party.until("experience", learned).await;
    let character = party.winner.client().character().unwrap();
    assert_eq!(character.class.0, "soldier");
    assert_eq!((character.level, character.xp), (1, 24));
    server.shutdown().await;
}

/// What one player puts down is for the others as soon as it is on disk without it. Whoever takes it is
/// the only one to have it, and what is unique is for nobody else.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_one_drops_another_takes() {
    let dir = TempDir::new().unwrap();
    // Everyone has a unique weapon and an ordinary ability.
    let weapon = [r#"Some("musket_t1")"#, r#"Some("musket_spring")"#];
    write_content(FIXED, dir.path(), &[("classes.ron", weapon[0], weapon[1])]);
    let content = content::load(&dir.path().join("content")).unwrap().content;
    let test = TestHooks::default();
    let server = server::start(config(dir.path(), test)).await.unwrap();
    let mut party = Party::new(server.addr, &content);
    party.gather_in_the_town().await;
    party.plan(Plan::Wait);
    let character = party.winner.client().character().unwrap();
    let [Some(keepsake), Some(gift), ..] = character.gear.clone() else {
        panic!("{character:?}");
    };

    let data = dir.path().join("data");
    let disk = Connection::open(data.join("forgotten-toys.sqlite")).unwrap();
    // How many characters there have the thing.
    let owners = |thing: &Item| -> u32 {
        let query = "SELECT count(*) FROM characters WHERE instr(state, ?1)";
        let number = thing.uid.to_string();
        disk.query_row(query, [number], |row| row.get(0)).unwrap()
    };
    // The disk is busy until the transaction ends.
    // A write that waits too long stops the server: then a `SaveFailed` notice comes instead of an
    // answer.
    disk.execute_batch("BEGIN IMMEDIATE").unwrap();
    party.winner.handle(InvAction::Drop(gift.uid));
    let lies = |party: &Party| party.winner.sees_lying(&gift);
    party.until("the gift on the floor", lies).await;
    let what = "nobody else hearing of a gift that is not on disk";
    party
        .until_all_know(what, Party::assert_others_see_nothing)
        .await;
    assert!(party.winner.has(&gift), "told of a write before it is done");
    assert_eq!(owners(&gift), 1);
    disk.execute_batch("COMMIT").unwrap();

    party
        .until("the gift in sight of the watcher", |party| {
            party.watcher.finds_gear().is_some()
        })
        .await;
    assert_eq!(owners(&gift), 0);
    let (take, found) = party.watcher.finds_gear().unwrap();
    assert_eq!(found, gift);
    party.watcher.handle(take);
    let given = |party: &Party| party.watcher.has(&gift);
    party.until("the gift with the watcher", given).await;
    party
        .until_all_know("the news that it is taken", |_| ())
        .await;
    assert!(!party.winner.has(&gift));
    let sees_nothing = |bot: &Bot| bot.view().loot.is_empty();
    assert!(party.are_all(sees_nothing), "there is a second one");

    party.winner.handle(InvAction::Drop(keepsake.uid));
    party
        .until("the keepsake on the floor", |party| {
            party.winner.sees_lying(&keepsake) && !party.winner.has(&keepsake)
        })
        .await;
    let what = "nobody else hearing of the keepsake";
    party
        .until_all_know(what, Party::assert_others_see_nothing)
        .await;
    assert!(party.winner.sees_lying(&keepsake));

    server.shutdown().await;
    assert_eq!((owners(&gift), owners(&keepsake)), (1, 0));
    let store = Store::open(&data).unwrap();
    let [watcher] = &on_disk(&store, WATCHER)[..] else {
        panic!("the watcher has lost its character");
    };
    assert!(watcher.items().any(|item| *item == gift), "{watcher:?}");
}
