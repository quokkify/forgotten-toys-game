//! For `./play bench`: puts what was measured beside the goals, for the owner of the game, and
//! keeps it in a file.

use std::fs;
use std::path::Path;

use anyhow::{Context, bail};
use protocol::bench::{ClientReport, Count, Report, ServerReport};
use serde::Serialize;

use crate::memory::{Memory, looks, of_app, of_safari};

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
/// What its own bars leave of the screen, at least. In a smaller window there is less to draw.
const SAFARI_WINDOW: [u32; 2] = [2400, 1200];
/// The eight bots and the one who measures.
const PLAYERS: usize = 9;

impl Player {
    fn of(goal: &str) -> anyhow::Result<Self> {
        Ok(match goal {
            "app" => Self::App,
            "safari" | "safari-webgl2" => Self::Safari,
            _ => bail!("there is no goal «{goal}»"),
        })
    }
}

#[derive(Serialize)]
struct Record<'a> {
    commit: &'a str,
    client: &'a ClientReport,
    server: ServerReport,
    memory: Option<&'a Memory>,
    /// Why there is none.
    no_memory: Option<&'a str>,
}

/// `args` are the name of the goal, the report of the server, what `play` has noted about the
/// processes, the commit and the file to write.
pub fn run(args: &[String]) -> anyhow::Result<()> {
    let [goal, report, processes, commit, out] = args else {
        bail!(crate::USAGE);
    };
    let player = Player::of(goal)?;
    let report = fs::read(report).with_context(|| report.clone())?;
    let Report { client, server } = serde_json::from_slice(&report)?;
    let looks = looks(&fs::read_to_string(processes).with_context(|| processes.clone())?);
    let memory = match player {
        Player::App => of_app(&looks),
        // In every second.
        Player::Safari => of_safari(&looks, client.work.mean / 1000.0 * client.per_second),
    };
    let record = Record {
        commit,
        client: &client,
        server,
        memory: memory.as_ref().ok(),
        no_memory: memory.as_ref().err().map(|reason| &**reason),
    };
    let out = Path::new(out);
    fs::create_dir_all(out.parent().context(crate::USAGE)?)?;
    fs::write(out, serde_json::to_string_pretty(&record)? + "\n")?;
    println!("{}", verdict(player, &client, &server, &memory));
    Ok(())
}

fn verdict(
    player: Player,
    client: &ClientReport,
    server: &ServerReport,
    memory: &Result<Memory, String>,
) -> String {
    let rate = match player {
        Player::App => RATE,
        Player::Safari => SAFARI_RATE,
    };
    let players = server.players;
    let goal = |holds: bool, text: String| match holds {
        false => format!("нет  {text}\n"),
        true if players < PLAYERS => format!(
            "?    {text} – не измерено: игроков бывало только {players}, а нужно {PLAYERS}\n"
        ),
        true => format!("да   {text}\n"),
    };
    let up_to = |name: &str, value: f64, digits: usize, most: f64, unit: &str| {
        let text = format!("{name}: {value:.digits$} {unit}, цель до {most} {unit}");
        goal(printed(value, digits) <= most, text)
    };
    let of = |name: &str, all: Count, seen: Count| {
        format!(
            "{name} {:.0} (не меньше {}), на экране {:.0} (не меньше {})\n",
            all.mean, all.least, seen.mean, seen.least
        )
    };

    let mut text = place(player, client);
    text += &of("Пуль в кадре", client.bullets, client.bullets_on_screen);
    text += &of("Врагов", client.enemies, client.enemies_on_screen);
    text += "\n";

    let per_second = printed(client.per_second, 1);
    // As many as may be missed.
    let least = printed(rate * (1.0 - MISSED / 100.0), 1);
    let text_of_rate =
        format!("Кадров в секунду: {per_second:.1}, цель {rate} (не меньше {least:.1})");
    text += &goal(per_second >= least, text_of_rate);
    let missed = client.missed_percent;
    text += &up_to("Пропущено кадров", missed, 2, MISSED, "%");
    let longest = client.between.longest;
    text += &up_to("Самый долгий кадр", longest, 1, LONGEST_FRAME, "мс");
    let name = "Работа процессора над кадром в 99 % случаев";
    text += &up_to(name, client.work.p99, 2, WORK, "мс");
    text += &up_to("Тик сервера в 99 % случаев", server.tick.p99, 2, TICK, "мс");
    match memory {
        Ok(memory) => {
            text += &up_to("Память в бою", memory.fight, 0, MEMORY, "МБ");
            text += "\n";
            if let [page, drawing] = &memory.processes[..] {
                text += &format!(
                    "Память в бою – это страница {:.0} МБ и ещё {:.0} МБ, которые добавились у Safari \
                     на рисование.\nСюда входит и то, что заняла бы пустая вкладка: так немного \
                     строже цели.\n",
                    page.megabytes,
                    drawing.megabytes - drawing.before
                );
            }
            text += &format!("Память при входе: до {:.0} МБ\n", memory.entrance);
        }
        Err(reason) => text += &format!("?    Память в бою не измерена: {reason}\n\n"),
    }
    if player == Player::Safari {
        text += "Часы Safari считают целые миллисекунды: времена кадров верны до 1 мс.\n";
    }
    text
}

/// What a reader sees of a number. That is what the goals are for, or 4.00 would not be up to 4.
fn printed(value: f64, digits: usize) -> f64 {
    let text = format!("{value:.digits$}");
    text.parse().expect("a printed number is one")
}

/// Where the game was drawn, and before that whether the goals are for another place.
fn place(player: Player, client: &ClientReport) -> String {
    let [width, height] = client.display.size;
    let graphics = &client.display.graphics;
    match player {
        Player::App => {
            let rate = (1000.0 / client.period).round();
            let [goal_width, goal_height] = SCREEN;
            let remark = match [width, height] == SCREEN && rate == RATE {
                true => String::new(),
                false => {
                    format!("Цели – для другого экрана: {goal_width}×{goal_height}, {RATE} Гц.\n")
                }
            };
            format!("{remark}Экран {width}×{height}, {rate} Гц, {graphics}\n")
        }
        Player::Safari => {
            let [least_width, least_height] = SAFARI_WINDOW;
            let remark = match width >= least_width && height >= least_height {
                true => String::new(),
                false => format!(
                    "Окно Safari маленькое. Цели – для окна от {least_width}×{least_height}.\n"
                ),
            };
            format!("{remark}Окно {width}×{height}, {graphics}\n")
        }
    }
}

#[cfg(test)]
mod tests {
    use protocol::bench::{Display, Times};

    use super::*;
    use crate::memory::Counted;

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
            players: 9,
        };
        (client, server)
    }

    fn modest() -> Result<Memory, String> {
        let part = |pid, name: &str, megabytes, before| Counted {
            pid,
            name: name.to_owned(),
            megabytes,
            before,
        };
        Ok(Memory {
            fight: 212.0,
            entrance: 305.0,
            processes: vec![
                part(11, "Safari Web Content", 150.0, 0.0),
                part(20, "Safari Graphics and Media", 142.0, 80.0),
            ],
            looks: 11,
        })
    }

    /// The lines with the goals.
    fn goals(text: &str) -> Vec<&str> {
        let is_goal = |line: &&str| {
            ["да ", "нет ", "? "]
                .iter()
                .any(|word| line.starts_with(word))
        };
        text.lines().filter(is_goal).collect()
    }

    #[test]
    fn every_goal_has_a_line() {
        let (client, server) = measured();
        let text = verdict(Player::App, &client, &server, &modest());
        assert_eq!(
            goals(&text),
            [
                "да   Кадров в секунду: 119.9, цель 120 (не меньше 118.8)",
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
        assert!(text.starts_with("Экран"), "{text}");
    }

    #[test]
    fn a_goal_that_is_missed_says_so() {
        let (fine, server) = measured();
        let failed = |change: fn(&mut ClientReport, &mut ServerReport, &mut Memory)| {
            let (mut client, mut server) = (fine.clone(), server);
            let mut memory = modest().unwrap();
            change(&mut client, &mut server, &mut memory);
            let text = verdict(Player::App, &client, &server, &Ok(memory));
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

    /// Regression guard: 4.000000000001336 was printed as 4.00 and missed the goal of 4.
    #[test]
    fn what_is_printed_is_what_is_judged() {
        type Measured<'a> = (&'a mut ClientReport, &'a mut ServerReport, &'a mut Memory);
        type Case = (fn(Measured) -> &mut f64, [f64; 2], &'static str);
        // For every goal, in its order: what still reaches it, what just does not, and what is
        // printed of the first.
        let cases: [Case; 6] = [
            (
                |(client, ..)| &mut client.per_second,
                [59.3501, 59.3499],
                ": 59.4,",
            ),
            (
                |(client, ..)| &mut client.missed_percent,
                [1.0049, 1.0051],
                ": 1.00 %",
            ),
            (
                |(client, ..)| &mut client.between.longest,
                [25.049, 25.051],
                ": 25.0 мс",
            ),
            (
                |(client, ..)| &mut client.work.p99,
                [4.000000000001336, 4.0051],
                ": 4.00 мс",
            ),
            (
                |(_, server, _)| &mut server.tick.p99,
                [4.0049, 4.0051],
                ": 4.00 мс",
            ),
            (
                |(.., memory)| &mut memory.fight,
                [300.49, 300.51],
                ": 300 МБ",
            ),
        ];
        for (line, (number, [fine, missed], printed)) in cases.into_iter().enumerate() {
            let goal = |value| {
                let (mut client, mut server) = measured();
                let mut memory = modest().unwrap();
                *number((&mut client, &mut server, &mut memory)) = value;
                let text = verdict(Player::Safari, &client, &server, &Ok(memory));
                goals(&text)[line].to_owned()
            };
            let (fine, missed) = (goal(fine), goal(missed));
            assert!(fine.starts_with("да ") && fine.contains(printed), "{fine}");
            assert!(missed.starts_with("нет "), "{missed}");
            assert!(!missed.contains(printed), "{missed}");
        }
    }

    /// With fewer of them there is less to do, for everyone.
    #[test]
    fn without_all_the_bots_nothing_is_reached() {
        let (client, mut server) = measured();
        server.players = 8;
        server.tick.p99 = 4.01;
        let text = verdict(Player::App, &client, &server, &modest());
        let goals = goals(&text);
        let (missed, open): (Vec<_>, Vec<_>) =
            goals.into_iter().partition(|line| line.starts_with("нет "));
        assert_eq!(
            missed,
            ["нет  Тик сервера в 99 % случаев: 4.01 мс, цель до 4 мс"]
        );
        assert_eq!(open.len(), 5, "{text}");
        let reason = "не измерено: игроков бывало только 8, а нужно 9";
        for line in open {
            assert!(line.starts_with("? ") && line.ends_with(reason), "{line}");
        }
    }

    fn in_safari(size: [u32; 2]) -> ClientReport {
        let (mut client, _) = measured();
        client.per_second = 59.97;
        client.period = 1000.0 / 60.0;
        client.display.size = size;
        client
    }

    #[test]
    fn safari_has_goals_of_its_own() {
        let (_, server) = measured();
        let text = verdict(Player::Safari, &in_safari([2560, 1300]), &server, &modest());
        let goals = goals(&text);
        assert_eq!(
            goals[0],
            "да   Кадров в секунду: 60.0, цель 60 (не меньше 59.4)"
        );
        assert_eq!(goals[5], "да   Память в бою: 212 МБ, цель до 300 МБ");
        assert!(text.contains("целые миллисекунды"), "{text}");
        for part in ["страница 150 МБ", "62 МБ", "пустая вкладка", "строже"]
        {
            assert!(text.contains(part), "{part} is missing in {text}");
        }
        // The page does not know how often the screen shows a frame.
        assert!(text.starts_with("Окно 2560×1300, metal card\n"), "{text}");
    }

    #[test]
    fn memory_that_is_not_certain_is_no_success() {
        let (client, server) = measured();
        let memory = Err("процессов Safari не видно".to_owned());
        let text = verdict(Player::Safari, &client, &server, &memory);
        let line = "?    Память в бою не измерена: процессов Safari не видно";
        assert_eq!(goals(&text)[5], line);
        assert!(!text.contains("при входе"), "{text}");
    }

    #[test]
    fn another_screen_is_told_before_anything_else() {
        let (_, server) = measured();
        let text = |player, client: &ClientReport| verdict(player, client, &server, &modest());
        let (mut small, mut slow) = (measured().0, measured().0);
        small.display.size = [3024, 1964];
        slow.period = 1000.0 / 60.0;
        for client in [small, slow] {
            let text = text(Player::App, &client);
            assert!(
                text.starts_with("Цели – для другого экрана: 2560×1440, 120 Гц."),
                "{text}"
            );
        }
        for size in [[640, 360], [2399, 1300], [2560, 1199]] {
            let text = text(Player::Safari, &in_safari(size));
            assert!(text.starts_with("Окно Safari маленькое"), "{text}");
            assert!(text.contains("2400×1200"), "{text}");
        }
        for size in [[2400, 1200], [3840, 2000]] {
            let text = text(Player::Safari, &in_safari(size));
            assert!(text.starts_with("Окно "), "{text}");
            assert!(!text.contains("маленькое"), "{text}");
        }
    }

    #[test]
    fn only_goals_that_there_are_have_a_verdict() {
        assert_eq!(Player::of("app").unwrap(), Player::App);
        assert_eq!(Player::of("safari").unwrap(), Player::Safari);
        assert_eq!(Player::of("safari-webgl2").unwrap(), Player::Safari);
        for name in ["", "App", "safary", "safari-webgl"] {
            assert!(Player::of(name).unwrap_err().to_string().contains(name));
        }
    }
}
