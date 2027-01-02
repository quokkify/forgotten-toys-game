//! The packs of the content on their way to the client of the game, on a real server and in real time:
//! from the first connection to a door that is taken before the map behind it is there.

mod common;

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use client::{Client, DiskShelf, Driver, Intent, Screen, Socket, SocketEvent, connect};
use common::{CLOSE_AND_DEADLY, config, write_content};
use protocol::{ClientMsg, PackHash, PackInfo, PackKind, ServerMsg, cut, decode};
use server::{FIXED, RunningServer, TestHooks};
use sim::world::WorldKind;
use sim::{TICK_RATE, Tick};
use tempfile::TempDir;
use tokio::time::sleep;

const FRAME: Duration = Duration::from_nanos(1_000_000_000 / TICK_RATE as u64);
/// For one thing that a bot waits for, which takes less than a second.
const LONGEST_WAIT: Duration = Duration::from_secs(20);

/// What matters of a connection.
#[derive(Debug, PartialEq)]
enum Step {
    Want(PackKind),
    Have(PackKind),
    Characters,
}

/// What a test sees of a connection, and what it may hold up there.
#[derive(Default)]
struct Link {
    /// In the order in which the bot has said and heard them.
    steps: Vec<Step>,
    /// The maps that the server does not hear of yet when the bot wants them. However fast the computer
    /// is, they are not there, as if the bot had asked that late.
    late: BTreeSet<&'static str>,
}

/// The connection of a bot, with everything that goes over it in sight.
struct Watched {
    socket: Box<dyn Socket>,
    list: Vec<PackInfo>,
    link: Rc<RefCell<Link>>,
    /// What the server has still to hear, and of which map.
    waiting: Vec<(String, Vec<u8>)>,
}

impl Watched {
    fn kind(&self, hash: PackHash) -> PackKind {
        let info = self.list.iter().find(|info| info.hash == hash);
        info.expect("the pack is on the list").kind.clone()
    }
}

impl Socket for Watched {
    fn send(&mut self, bytes: Vec<u8>) {
        let mut link = self.link.borrow_mut();
        match decode(&bytes).unwrap() {
            ClientMsg::Want(hash) => {
                let kind = self.kind(hash);
                link.steps.push(Step::Want(kind.clone()));
                if let PackKind::Map(map) = kind
                    && link.late.contains(&*map)
                {
                    self.waiting.push((map, bytes));
                    return;
                }
            }
            ClientMsg::Have(hash) => link.steps.push(Step::Have(self.kind(hash))),
            _ => {}
        }
        self.socket.send(bytes);
    }

    fn poll(&mut self) -> Vec<SocketEvent> {
        let mut link = self.link.borrow_mut();
        let in_time = |(map, _): &mut (String, _)| !link.late.contains(&**map);
        for (_, bytes) in self.waiting.extract_if(.., in_time) {
            self.socket.send(bytes);
        }
        let events = self.socket.poll();
        for event in &events {
            let SocketEvent::Message(bytes) = event else {
                continue;
            };
            match decode(bytes).unwrap() {
                ServerMsg::Packs(list) => self.list = list,
                ServerMsg::Welcome { .. } => link.steps.push(Step::Characters),
                _ => {}
            }
        }
        events
    }
}

/// A server whose town has the door to the rug right where a newcomer comes in.
struct Stage {
    dir: TempDir,
    server: RunningServer,
    /// How many there are to download.
    packs: u32,
}

impl Stage {
    async fn new() -> Self {
        let dir = TempDir::new().unwrap();
        write_content(FIXED, dir.path(), &CLOSE_AND_DEADLY[..1]);
        let content = content::load(&dir.path().join("content")).unwrap();
        let config = config(dir.path(), TestHooks::default());
        Self {
            server: server::start(config).await.unwrap(),
            packs: cut(&content).unwrap().len() as u32,
            dir,
        }
    }

    /// Everyone has the same shelf, and what it wants of `late` stays on its way.
    fn bot(&self, name: &str, late: &[&'static str]) -> Bot {
        let url = format!("ws://{}/ws", self.server.addr);
        let link = Rc::new(RefCell::new(Link {
            steps: Vec::new(),
            late: late.iter().copied().collect(),
        }));
        let end = link.clone();
        let connect = move || -> Box<dyn Socket> {
            Box::new(Watched {
                socket: connect(&url, None),
                list: Vec::new(),
                link: end.clone(),
                waiting: Vec::new(),
            })
        };
        let shelf = DiskShelf::new(self.dir.path().join("shelf"));
        Bot {
            driver: Driver::new(name.to_owned(), Box::new(connect), Box::new(shelf)),
            start: Instant::now(),
            link,
        }
    }
}

/// Goes into the town and stands still, wherever it is.
struct Bot {
    driver: Driver,
    start: Instant,
    link: Rc<RefCell<Link>>,
}

impl Bot {
    fn client(&self) -> &Client {
        &self.driver.client
    }

    fn screen(&self) -> &Screen {
        &self.client().view().screen
    }

    fn is_in(&self, world: WorldKind) -> bool {
        *self.screen() == Screen::World && self.client().view().world == world
    }

    /// The maps that it has, by their names.
    fn maps(&self) -> Vec<&str> {
        let bundle = self.client().bundle();
        let maps = bundle.into_iter().flat_map(|bundle| bundle.maps.keys());
        maps.map(String::as_str).collect()
    }

    /// The last tick that the server has told it of in this world.
    fn tick(&self) -> Option<Tick> {
        self.client().confirmed().map(|(tick, _)| tick)
    }

    /// The server hears now that the bot wants the map.
    fn let_go(&self, map: &str) {
        assert!(self.link.borrow_mut().late.remove(map));
    }

    /// Goes on until `done`, which sees every frame.
    async fn until(&mut self, what: &str, mut done: impl FnMut(&Self) -> bool) {
        let start = Instant::now();
        while !done(self) {
            let view = self.client().view();
            assert!(start.elapsed() < LONGEST_WAIT, "no {what}: {view:?}");
            let frame = Instant::now();
            let now = self.start.elapsed().as_secs_f64();
            self.driver.pump(now, &Intent::NOTHING);
            if !self.client().view().waiting
                && let Some(request) = self.client().way_in()
            {
                self.driver.send(request);
            }
            sleep(FRAME.saturating_sub(frame.elapsed())).await;
        }
    }
}

fn map(name: &str) -> PackKind {
    PackKind::Map(name.to_owned())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bot_with_an_empty_shelf_is_in_town_before_any_other_map_is_there() {
    use Step::{Characters, Have, Want};
    let stage = Stage::new().await;
    let mut bot = stage.bot("newcomer", &["arena", "attic"]);
    bot.until("town", |bot| bot.is_in(WorldKind::Town)).await;
    assert_eq!(bot.maps(), ["town"]);
    // The fourth is the first one of the background. The bot wants it at once, and waits for nothing.
    assert_eq!(bot.client().wanted(), 4);
    let first = [PackKind::Numbers, PackKind::Common, map("town")];
    let first = first
        .into_iter()
        .flat_map(|kind| [Want(kind.clone()), Have(kind)]);
    let steps = first.chain([Want(map("arena")), Characters]);
    let steps: Vec<_> = steps.collect();
    assert_eq!(bot.link.borrow().steps[..steps.len()], steps);
    stage.server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bot_with_a_full_shelf_wants_nothing() {
    let stage = Stage::new().await;
    for (name, wanted) in [("first", stage.packs), ("second", 0)] {
        let mut bot = stage.bot(name, &[]);
        bot.until("town with every map there", |bot| {
            bot.is_in(WorldKind::Town) && bot.maps() == ["arena", "attic", "town"]
        })
        .await;
        assert_eq!(bot.client().wanted(), wanted, "{name}");
    }
    stage.server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bot_that_runs_for_the_door_waits_for_the_map_and_is_whole() {
    let stage = Stage::new().await;
    let mut bot = stage.bot("runner", &["arena", "attic"]);
    bot.until("town", |bot| bot.is_in(WorldKind::Town)).await;
    let health = bot.client().view().me.hp;
    let character = bot.client().character().unwrap().clone();
    assert_eq!(bot.maps(), ["town"]);

    bot.driver.send(ClientMsg::EnterPortal);
    let loading = |percent| Screen::Loading {
        map: "arena".to_owned(),
        percent,
    };
    bot.until("loading screen", |bot| *bot.screen() == loading(0))
        .await;
    // That lasts as long as the map takes, and meanwhile the bot is in no world.
    let mut frames = 0;
    bot.until("second of waiting", |bot| {
        assert_eq!(*bot.screen(), loading(0));
        assert_eq!(bot.client().you(), None);
        frames += 1;
        frames > TICK_RATE
    })
    .await;
    bot.let_go("arena");
    bot.until("rug", |bot| {
        let screen = bot.screen();
        let waits = matches!(screen, Screen::Loading { map, .. } if map == "arena");
        assert!(waits || bot.is_in(WorldKind::Arena), "{screen:?}");
        !waits
    })
    .await;
    assert_eq!(bot.maps(), ["arena", "town"]);
    assert_eq!(bot.client().view().me.hp, health);
    assert_eq!(bot.client().character(), Some(&character));
    stage.server.shutdown().await;
}

/// The bot has wanted the attic in the town, but the server hears of that only when it is on the rug.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn in_the_arena_no_part_of_another_map_arrives() {
    let stage = Stage::new().await;
    let mut bot = stage.bot("fighter", &["attic"]);
    let attic = Step::Want(map("attic"));
    bot.until("town and the wish for the attic", |bot| {
        bot.is_in(WorldKind::Town) && bot.link.borrow().steps.contains(&attic)
    })
    .await;
    bot.driver.send(ClientMsg::EnterPortal);
    bot.until("rug", |bot| {
        bot.is_in(WorldKind::Arena) && bot.tick().is_some()
    })
    .await;

    bot.let_go("attic");
    let end = bot.tick().unwrap() + 2 * TICK_RATE;
    bot.until("two seconds on the rug", |bot| {
        assert!(bot.is_in(WorldKind::Arena));
        assert_eq!(bot.maps(), ["arena", "town"]);
        bot.tick().unwrap() >= end
    })
    .await;
    bot.driver.send(ClientMsg::Escape);
    bot.until("way home", |bot| bot.is_in(WorldKind::Town))
        .await;
    bot.until("attic", |bot| bot.maps() == ["arena", "attic", "town"])
        .await;
    // It did not have to ask twice.
    assert_eq!(bot.client().wanted(), stage.packs);
    stage.server.shutdown().await;
}
