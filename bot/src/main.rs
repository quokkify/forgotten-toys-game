//! Plays on a real server without a screen: creates a character if there is none, enters the game
//! and does what its brain wants.

use std::str::FromStr;
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use bot::{Brain, RandomWalk};
use client::{Driver, FakeLag, Screen, connect};
use protocol::ClientMsg;

const USAGE: &str = "usage: bot --url ws://HOST:PORT/ws [--profile NAME] [--brain walk] \
                     [--secs SECONDS] [--lag MS] [--jitter MS]";
const FRAME: Duration = Duration::from_nanos(1_000_000_000 / 60);
/// How often a bot at the list of characters asks to play.
const ASK_EVERY: Duration = Duration::from_secs(1);

struct Options {
    url: String,
    profile: String,
    brain: Box<dyn Brain>,
    /// Endless without it.
    secs: Option<f64>,
    lag: Option<FakeLag>,
}

fn main() -> anyhow::Result<()> {
    let options = options(std::env::args().skip(1))?;
    let (url, lag) = (options.url, options.lag);
    let mut driver = Driver::new(options.profile, Box::new(move || connect(&url, lag)));
    let mut brain = options.brain;

    let start = Instant::now();
    let mut next_frame = start;
    let mut next_ask = start;
    let mut stats = Stats::default();
    while options
        .secs
        .is_none_or(|s| start.elapsed().as_secs_f64() < s)
    {
        let intent = brain.think(driver.client.view());
        driver.pump(start.elapsed().as_secs_f64(), &intent);
        stats.count(&driver);
        if Instant::now() >= next_ask
            && let Some(request) = request(&driver)
        {
            driver.send(request);
            next_ask = Instant::now() + ASK_EVERY;
        }
        next_frame += FRAME;
        sleep(next_frame.saturating_duration_since(Instant::now()));
    }
    println!(
        "{stats:?}, round trip {:.0} ms",
        driver.client.view().rtt_ms
    );
    Ok(())
}

/// What to ask for at the list of characters.
fn request(driver: &Driver) -> Option<ClientMsg> {
    let Screen::Characters(list) = &driver.client.view().screen else {
        return None;
    };
    if let Some(character) = list.first() {
        return Some(ClientMsg::Play { id: character.id });
    }
    let classes = &driver.client.bundle()?.content.classes;
    let class = classes.keys().next()?.clone();
    Some(ClientMsg::Create { class })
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
    let mut brain = "walk".to_owned();
    let mut secs = None;
    let mut lag = FakeLag::default();
    while let Some(flag) = args.next() {
        let value = args.next();
        let value = value.with_context(|| format!("{flag} needs a value\n{USAGE}"))?;
        match &*flag {
            "--url" => url = Some(value),
            "--profile" => profile = value,
            "--brain" => brain = value,
            "--secs" => secs = Some(number(&flag, &value)?),
            "--lag" => lag.rtt_ms = number(&flag, &value)?,
            "--jitter" => lag.jitter_ms = number(&flag, &value)?,
            _ => bail!("unknown argument {flag}\n{USAGE}"),
        }
    }
    let brain = match &*brain {
        "walk" => Box::new(RandomWalk::new(1)),
        _ => bail!("unknown brain {brain}\n{USAGE}"),
    };
    Ok(Options {
        url: url.with_context(|| format!("--url is missing\n{USAGE}"))?,
        profile,
        brain,
        secs,
        lag: (lag != FakeLag::default()).then_some(lag),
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

        let all = "--url u --profile bot1 --brain walk --secs 1.5 --lag 100 --jitter 20";
        let all = parse(all).unwrap();
        let lag = FakeLag {
            rtt_ms: 100,
            jitter_ms: 20,
            ..FakeLag::default()
        };
        assert_eq!((&*all.profile, all.secs), ("bot1", Some(1.5)));
        assert_eq!(all.lag, Some(lag));
    }

    #[test]
    fn wrong_flags_are_explained() {
        for (args, reason) in [
            ("", "--url is missing"),
            ("--url", "--url needs a value"),
            ("--url u --brain dance", "unknown brain dance"),
            ("--url u --lag soon", "--lag needs a number, not soon"),
            ("--ulr u", "unknown argument --ulr"),
        ] {
            let error = parse(args).err().unwrap().to_string();
            assert!(error.contains(reason), "{error}");
            assert!(error.contains("usage: "), "{error}");
        }
    }
}
