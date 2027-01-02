//! Plays on a real server without a screen: creates a character if there is none, enters the game
//! and does what its brain wants.

use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::str::FromStr;
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use bot::{Brain, RandomWalk};
use client::{DiskShelf, Driver, FakeLag, Intent, NoShelf, Screen, Shelf, connect};
use protocol::ClientMsg;
use sim::world::WorldKind;

const USAGE: &str = "usage: bot --url ws://HOST:PORT/ws [--profile NAME] [--count NUMBER] \
                     [--arena] [--brain walk] [--secs SECONDS] [--lag MS] [--jitter MS] \
                     [--shelf FOLDER]";
const FRAME: Duration = Duration::from_nanos(1_000_000_000 / 60);
/// How often a bot at the list of characters asks to play.
const ASK_EVERY: Duration = Duration::from_secs(1);

struct Options {
    url: String,
    profile: String,
    /// How many bots play at once.
    count: usize,
    /// To go on to the arena. This takes a town whose portal is where one comes in, like that of a
    /// server with `--bench`.
    arena: bool,
    brain: fn(u64) -> Box<dyn Brain>,
    /// Endless without it.
    secs: Option<f64>,
    lag: Option<FakeLag>,
    /// Where the bots find and keep what they download. Without it, each connection starts with nothing.
    shelf: Option<PathBuf>,
}

impl Options {
    fn profiles(&self) -> Vec<String> {
        match self.count {
            1 => vec![self.profile.clone()],
            count => (1..=count)
                .map(|number| format!("{}{number}", self.profile))
                .collect(),
        }
    }
}

struct Bot {
    driver: Driver,
    brain: Box<dyn Brain>,
    arena: bool,
    next_ask: Instant,
    stats: Stats,
}

fn main() -> anyhow::Result<()> {
    let options = options(std::env::args().skip(1))?;
    let start = Instant::now();
    let bots = options.profiles().into_iter().zip(1..);
    let mut bots = Vec::from_iter(bots.map(|(profile, seed)| {
        let (url, lag) = (options.url.clone(), options.lag);
        let shelf: Box<dyn Shelf> = match &options.shelf {
            Some(dir) => Box::new(DiskShelf::new(dir.clone())),
            None => Box::new(NoShelf::default()),
        };
        Bot {
            driver: Driver::new(profile, Box::new(move || connect(&url, lag)), shelf),
            brain: (options.brain)(seed),
            arena: options.arena,
            next_ask: start,
            stats: Stats::default(),
        }
    }));

    let mut next_frame = start;
    while options
        .secs
        .is_none_or(|s| start.elapsed().as_secs_f64() < s)
    {
        for bot in &mut bots {
            bot.frame(start.elapsed().as_secs_f64());
        }
        next_frame += FRAME;
        sleep(next_frame.saturating_duration_since(Instant::now()));
    }
    for Bot { driver, stats, .. } in &bots {
        let rtt = driver.client.view().rtt_ms;
        println!("{stats:?}, round trip {rtt:.0} ms");
    }
    Ok(())
}

impl Bot {
    fn frame(&mut self, now: f64) {
        let intent = match self.is_leaving() {
            // Or it would walk away from the portal.
            true => Intent::NOTHING,
            false => self.brain.think(self.driver.client.view()),
        };
        self.driver.pump(now, &intent);
        self.stats.count(&self.driver);
        if Instant::now() >= self.next_ask
            && let Some(request) = self.request()
        {
            self.driver.send(request);
            self.next_ask = Instant::now() + ASK_EVERY;
        }
    }

    /// Whether it is in the town and wants to go on.
    fn is_leaving(&self) -> bool {
        let view = self.driver.client.view();
        self.arena && view.screen == Screen::World && view.world == WorldKind::Town
    }

    /// What to ask for, at the list of characters or on the way to the arena.
    fn request(&self) -> Option<ClientMsg> {
        match self.is_leaving() {
            true => Some(ClientMsg::EnterPortal),
            false => self.driver.client.way_in(),
        }
    }
}

/// Told when the bot is done.
#[derive(Debug, Default)]
struct Stats {
    frames_in_world: u32,
    frames_with_a_bad_link: u32,
    most_bullets: usize,
}

impl Stats {
    fn count(&mut self, driver: &Driver) {
        let view = driver.client.view();
        if view.screen == Screen::World {
            self.frames_in_world += 1;
            self.frames_with_a_bad_link += u32::from(view.bad_link);
            self.most_bullets = self.most_bullets.max(view.bullets.len());
        }
    }
}

fn options(mut args: impl Iterator<Item = String>) -> anyhow::Result<Options> {
    let mut url = None;
    let mut profile = "bot".to_owned();
    let mut count = NonZeroUsize::MIN;
    let mut arena = false;
    let mut brain = "walk".to_owned();
    let mut secs = None;
    let mut lag = FakeLag::default();
    let mut shelf = None;
    while let Some(flag) = args.next() {
        if flag == "--arena" {
            arena = true;
            continue;
        }
        let value = args.next();
        let value = value.with_context(|| format!("{flag} needs a value\n{USAGE}"))?;
        match &*flag {
            "--url" => url = Some(value),
            "--profile" => profile = value,
            "--count" => count = number(&flag, &value)?,
            "--brain" => brain = value,
            "--secs" => secs = Some(number(&flag, &value)?),
            "--lag" => lag.rtt_ms = number(&flag, &value)?,
            "--jitter" => lag.jitter_ms = number(&flag, &value)?,
            "--shelf" => shelf = Some(PathBuf::from(value)),
            _ => bail!("unknown argument {flag}\n{USAGE}"),
        }
    }
    let brain: fn(u64) -> Box<dyn Brain> = match &*brain {
        "walk" => |seed| Box::new(RandomWalk::new(seed)),
        _ => bail!("unknown brain {brain}\n{USAGE}"),
    };
    Ok(Options {
        url: url.with_context(|| format!("--url is missing\n{USAGE}"))?,
        profile,
        count: count.get(),
        arena,
        brain,
        secs,
        lag: (lag != FakeLag::default()).then_some(lag),
        shelf,
    })
}

fn number<T: FromStr>(flag: &str, value: &str) -> anyhow::Result<T> {
    match value.parse() {
        Ok(number) => Ok(number),
        Err(_) => bail!("{flag} needs a number, not {value}\n{USAGE}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &str) -> anyhow::Result<Options> {
        options(args.split_whitespace().map(str::to_owned))
    }

    #[test]
    fn flags_are_understood() {
        let plain = parse("--url ws://a/ws").unwrap();
        assert_eq!((&*plain.url, &*plain.profile), ("ws://a/ws", "bot"));
        assert_eq!((plain.secs, plain.lag), (None, None));
        assert_eq!((plain.count, plain.arena), (1, false));
        assert_eq!(plain.shelf, None);

        let all = "--url u --profile bot1 --arena --brain walk --count 8 --secs 1.5 --lag 100 \
                   --jitter 20 --shelf packs";
        let all = parse(all).unwrap();
        let lag = FakeLag {
            rtt_ms: 100,
            jitter_ms: 20,
            ..FakeLag::default()
        };
        assert_eq!((&*all.profile, all.secs), ("bot1", Some(1.5)));
        assert_eq!(all.lag, Some(lag));
        assert_eq!((all.count, all.arena), (8, true));
        assert_eq!(all.shelf, Some("packs".into()));
    }

    #[test]
    fn several_bots_have_a_profile_each() {
        let names = |args: &str| parse(args).unwrap().profiles();
        assert_eq!(names("--url u"), ["bot"]);
        assert_eq!(names("--url u --profile a --count 3"), ["a1", "a2", "a3"]);
    }

    #[test]
    fn wrong_flags_are_explained() {
        for (args, reason) in [
            ("", "--url is missing"),
            ("--url", "--url needs a value"),
            ("--url u --brain dance", "unknown brain dance"),
            ("--url u --lag soon", "--lag needs a number, not soon"),
            ("--url u --count 0", "--count needs a number, not 0"),
            ("--ulr u", "unknown argument --ulr"),
        ] {
            let error = parse(args).err().unwrap().to_string();
            assert!(error.contains(reason), "{error}");
            assert!(error.contains("usage: "), "{error}");
        }
    }
}
