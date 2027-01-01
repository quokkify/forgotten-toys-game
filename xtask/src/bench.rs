//! For `./play bench`: puts what was measured beside the goals, for the owner of the game, and
//! keeps it in a file.

use std::fs;
use std::path::Path;

use anyhow::{Context, bail};
use protocol::bench::{ClientReport, Count, Report, ServerReport};
use serde::Serialize;

/// Where the game was played.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Player {
    App,
    Safari,
}

/// The goals of the design, in milliseconds, percent and megabytes.
const WORK: f64 = 4.0;
const TICK: f64 = 4.0;
const LONGEST_FRAME: f64 = 25.0;
const MISSED: f64 = 1.0;
const MEMORY: f64 = 300.0;
/// The screen that the goals of the app are for, in pixels and in frames per second.
const SCREEN: [u32; 2] = [2560, 1440];
const RATE: f64 = 120.0;
/// Safari shows no more.
const SAFARI_RATE: f64 = 60.0;

/// The last seconds of a measurement, which are all in the fight.
const FIGHT: f64 = 50.0;

/// In megabytes, the most at any moment.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
struct Memory {
    fight: f64,
    /// Before that, while the game loads its pictures.
    entrance: f64,
}

#[derive(Serialize)]
struct Record<'a> {
    commit: &'a str,
    client: &'a ClientReport,
    server: ServerReport,
    /// `None` if the system has not told.
    memory: Option<Memory>,
}

/// `args` are the name of the goal, the report of the server, the samples of the memory, the commit
/// and the file to write.
pub fn run(args: &[String]) -> anyhow::Result<()> {
    let [goal, report, memory, commit, out] = args else {
        bail!(crate::USAGE);
    };
    let player = match &**goal {
        "app" => Player::App,
        _ => Player::Safari,
    };
    let report = fs::read(report).with_context(|| report.clone())?;
    let Report { client, server } = serde_json::from_slice(&report)?;
    let memory = fight_and_entrance(&fs::read_to_string(memory).with_context(|| memory.clone())?);
    let record = Record {
        commit,
        client: &client,
        server,
        memory,
    };
    let out = Path::new(out);
    fs::create_dir_all(out.parent().context(crate::USAGE)?)?;
    fs::write(out, serde_json::to_string_pretty(&record)? + "\n")?;
    println!("{}", verdict(player, &client, &server, memory));
    Ok(())
}

/// From lines with the time in seconds and the megabytes. Others are left out.
fn fight_and_entrance(samples: &str) -> Option<Memory> {
    let sample = |line: &str| -> Option<(f64, f64)> {
        let (time, megabytes) = line.split_once(' ')?;
        Some((time.parse().ok()?, megabytes.parse().ok()?))
    };
    let samples: Vec<_> = samples.lines().filter_map(sample).collect();
    let begins = samples.last()?.0 - FIGHT;
    let (entrance, fight): (Vec<_>, Vec<_>) =
        samples.into_iter().partition(|(time, _)| *time < begins);
    let most = |of: Vec<(f64, f64)>| of.into_iter().map(|(_, most)| most).reduce(f64::max);
    Some(Memory {
        fight: most(fight)?,
        entrance: most(entrance)?,
    })
}

fn verdict(
    player: Player,
    client: &ClientReport,
    server: &ServerReport,
    memory: Option<Memory>,
) -> String {
    let rate = match player {
        Player::App => RATE,
        Player::Safari => SAFARI_RATE,
    };
    let goal = |holds: bool, text: String| {
        let word = if holds { "да" } else { "нет" };
        format!("{word:<4} {text}\n")
    };
    let up_to = |name: &str, value: f64, digits: usize, most: f64, unit: &str| {
        let text = format!("{name}: {value:.digits$} {unit}, цель до {most} {unit}");
        goal(value <= most, text)
    };
    let of = |name: &str, all: Count, seen: Count| {
        format!(
            "{name} {:.0} (не меньше {}), на экране {:.0} (не меньше {})\n",
            all.mean, all.least, seen.mean, seen.least
        )
    };

    let [width, height] = client.display.size;
    let screen_rate = 1000.0 / client.period;
    let mut text = format!(
        "Экран {width}×{height}, {screen_rate:.0} Гц, {}\n",
        client.display.graphics
    );
    text += &of("Пуль в кадре", client.bullets, client.bullets_on_screen);
    text += &of("Врагов", client.enemies, client.enemies_on_screen);
    text += "\n";

    let per_second = client.per_second;
    let text_of_rate = format!("Кадров в секунду: {per_second:.1}, цель {rate}");
    // As many as may be missed.
    text += &goal(per_second >= rate * (1.0 - MISSED / 100.0), text_of_rate);
    let missed = client.missed_percent;
    text += &up_to("Пропущено кадров", missed, 2, MISSED, "%");
    let longest = client.between.longest;
    text += &up_to("Самый долгий кадр", longest, 1, LONGEST_FRAME, "мс");
    let name = "Работа процессора над кадром в 99 % случаев";
    text += &up_to(name, client.work.p99, 2, WORK, "мс");
    text += &up_to("Тик сервера в 99 % случаев", server.tick.p99, 2, TICK, "мс");
    match memory {
        Some(Memory { fight, entrance }) => {
            text += &up_to("Память в бою", fight, 0, MEMORY, "МБ");
            text += &format!("\nПамять при входе: до {entrance:.0} МБ\n");
        }
        None => text += "?    Память в бою: не измерена\n\n",
    }
    match player {
        Player::App if [width, height] != SCREEN || screen_rate.round() != RATE => {
            let [width, height] = SCREEN;
            text += &format!("Цели – для другого экрана: {width}×{height}, {RATE} Гц.\n");
        }
        Player::App => {}
        Player::Safari => {
            text += "Часы Safari считают целые миллисекунды: времена кадров верны до 1 мс.\n";
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use protocol::bench::{Display, Times};

    use super::*;

    fn measured() -> (ClientReport, ServerReport) {
        let times = |p99, longest| Times {
            mean: 1.0,
            p99,
            longest,
        };
        let count = |mean, least| Count { mean, least };
        let client = ClientReport {
            secs: 60.0,
            frames: 7192,
            per_second: 119.87,
            period: 1000.0 / 120.0,
            missed_percent: 0.11,
            between: times(8.5, 16.7),
            work: times(2.13, 3.5),
            bullets: count(2046.3, 2025),
            bullets_on_screen: count(1790.1, 1576),
            enemies: count(200.0, 200),
            enemies_on_screen: count(195.2, 179),
            display: Display {
                size: [2560, 1440],
                density: 1.0,
                graphics: "metal card".to_owned(),
            },
        };
        let server = ServerReport {
            tick: times(2.1, 3.3),
            step: times(2.0, 3.2),
        };
        (client, server)
    }

    const MODEST: Option<Memory> = Some(Memory {
        fight: 212.0,
        entrance: 305.0,
    });

    /// The lines with the goals.
    fn goals(text: &str) -> Vec<&str> {
        let is_goal = |line: &&str| line.starts_with("да ") || line.starts_with("нет ");
        text.lines().filter(is_goal).collect()
    }

    #[test]
    fn every_goal_has_a_line() {
        let (client, server) = measured();
        let text = verdict(Player::App, &client, &server, MODEST);
        assert_eq!(
            goals(&text),
            [
                "да   Кадров в секунду: 119.9, цель 120",
                "да   Пропущено кадров: 0.11 %, цель до 1 %",
                "да   Самый долгий кадр: 16.7 мс, цель до 25 мс",
                "да   Работа процессора над кадром в 99 % случаев: 2.13 мс, цель до 4 мс",
                "да   Тик сервера в 99 % случаев: 2.10 мс, цель до 4 мс",
                "да   Память в бою: 212 МБ, цель до 300 МБ",
            ]
        );
        for part in [
            "Экран 2560×1440, 120 Гц, metal card",
            "Пуль в кадре 2046 (не меньше 2025), на экране 1790 (не меньше 1576)",
            "Врагов 200 (не меньше 200), на экране 195 (не меньше 179)",
            "Память при входе: до 305 МБ",
        ] {
            assert!(text.contains(part), "{text}");
        }
        assert!(!text.contains("другого экрана"), "{text}");
    }

    #[test]
    fn a_goal_that_is_missed_says_so() {
        let (fine, server) = measured();
        let failed = |change: fn(&mut ClientReport, &mut ServerReport, &mut Memory)| {
            let (mut client, mut server) = (fine.clone(), server);
            let mut memory = MODEST.unwrap();
            change(&mut client, &mut server, &mut memory);
            let text = verdict(Player::App, &client, &server, Some(memory));
            let goals = goals(&text);
            assert_eq!(goals.len(), 6, "{text}");
            let missed = goals.iter().filter(|line| line.starts_with("нет "));
            missed.map(|line| (*line).to_owned()).collect::<Vec<_>>()
        };
        for (missed, name) in [
            (failed(|client, _, _| client.per_second = 118.7), "Кадров"),
            (
                failed(|client, _, _| client.missed_percent = 1.01),
                "Пропущено",
            ),
            (
                failed(|client, _, _| client.between.longest = 25.1),
                "Самый",
            ),
            (failed(|client, _, _| client.work.p99 = 4.01), "Работа"),
            (failed(|_, server, _| server.tick.p99 = 4.01), "Тик"),
            (failed(|_, _, memory| memory.fight = 301.0), "Память"),
        ] {
            assert!(missed.len() == 1 && missed[0].contains(name), "{missed:?}");
        }
    }

    #[test]
    fn safari_has_goals_of_its_own() {
        let (mut client, server) = measured();
        client.per_second = 59.97;
        client.period = 1000.0 / 60.0;
        client.display.size = [2560, 1300];
        let text = verdict(Player::Safari, &client, &server, None);
        let goals = goals(&text);
        assert_eq!(goals[0], "да   Кадров в секунду: 60.0, цель 60");
        // What was not measured is no success.
        assert_eq!(goals.len(), 5, "{text}");
        assert!(text.contains("?    Память в бою: не измерена"), "{text}");
        assert!(text.contains("целые миллисекунды"), "{text}");
        assert!(!text.contains("другого экрана"), "{text}");
    }

    #[test]
    fn the_app_on_another_screen_is_told_from_the_goal() {
        let (mut client, server) = measured();
        client.display.size = [3024, 1964];
        let text = verdict(Player::App, &client, &server, MODEST);
        assert!(
            text.contains("для другого экрана: 2560×1440, 120 Гц"),
            "{text}"
        );
        let (mut client, server) = measured();
        client.period = 1000.0 / 60.0;
        let text = verdict(Player::App, &client, &server, MODEST);
        assert!(text.contains("для другого экрана"), "{text}");
    }

    #[test]
    fn the_memory_of_the_fight_is_apart_from_that_of_the_entrance() {
        let samples = "100 80\n101 340\n\n102 310\n125 210.5\n130 ?\n150 230\n170 220\n";
        let memory = Memory {
            fight: 230.0,
            entrance: 340.0,
        };
        assert_eq!(fight_and_entrance(samples), Some(memory));
        assert_eq!(fight_and_entrance(""), None);
        // It ended before the fight.
        assert_eq!(fight_and_entrance("100 80\n110 90\n"), None);
    }
}
