//! One page with every fight of the game, to see what a boss does without fighting one's way to it.
//! The fights are written down by `record`, and the page only shows them.

mod record;

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use anyhow::{Context, anyhow, bail, ensure};
use client::TILE;
use glam::Vec2;
use serde_json::{Value, json};
use sim::defs::{Action, Aim, Bundle, EnemyDefId, OwnSprite, PatternDef, PatternId, Target};
use sim::math::secs;
use sim::{TICK_RATE, Tick};

use crate::gallery::{self, SPRITES};
use record::{NEAR, Player, Recording, Scene, WALK_DISTANCE, record};

const USAGE: &str =
    "usage: cargo run -p xtask -- boss [<enemy> ...] [--seconds 30] [--seed 1] [--open]";
/// The page without the fights, which take the place of `DATA`.
const PAGE: &str = include_str!("boss/page.html");
const DATA: &str = "{{data}}";
/// In seconds. A page with longer fights would be too heavy for the browser.
const LONGEST: f32 = 120.0;
/// In the order of `Phase::fights` of the page.
const PLAYERS: [Player; 2] = [Player::Stands, Player::Walks];

#[derive(Debug, PartialEq)]
struct Options {
    /// Of enemies, as in `data/enemies.ron`. All of them and all patterns if there is none.
    names: Vec<String>,
    /// How long the fight of a phase is.
    seconds: f32,
    seed: u64,
    open: bool,
}

/// `boss [<enemy> ...]`: writes `target/boss/index.html` and prints where it is.
pub fn run(data: &Path, args: &[String]) -> anyhow::Result<()> {
    let options = parse(args).context(USAGE)?;
    let bundle = content::load(data).map_err(|errors| anyhow!("invalid content: {errors:?}"))?;
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/boss");
    let file = folder.join("index.html");
    let (html, failed) = build(&bundle, &options)?;
    fs::create_dir_all(&folder).context("target/boss")?;
    fs::write(&file, html).context("target/boss/index.html")?;
    println!("target/boss/index.html");
    if options.open {
        gallery::show(&file)?;
    }
    ensure!(
        failed.is_empty(),
        "these could not be recorded:\n{}",
        failed.join("\n")
    );
    Ok(())
}

fn parse(args: &[String]) -> anyhow::Result<Options> {
    let mut options = Options {
        names: Vec::new(),
        seconds: 30.0,
        seed: 1,
        open: false,
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--seconds" => options.seconds = value()?.parse().context("--seconds")?,
            "--seed" => options.seed = value()?.parse().context("--seed")?,
            "--open" => options.open = true,
            flag if flag.starts_with("--") => bail!("unknown option {flag}"),
            name => options.names.push(name.to_owned()),
        }
    }
    let fits = (1.0..=LONGEST).contains(&options.seconds);
    ensure!(fits, "--seconds must be from 1 to {LONGEST}");
    Ok(options)
}

/// The whole page, and what could not be recorded, each with its reason.
fn build(bundle: &Bundle, options: &Options) -> anyhow::Result<(String, Vec<String>)> {
    let content = &bundle.content;
    let rounds = &content.rules.arena.rounds;
    // One may come twice.
    let mut bosses: Vec<&EnemyDefId> = Vec::new();
    for boss in rounds {
        if !bosses.contains(&boss) {
            bosses.push(boss);
        }
    }
    let others = content.enemies.keys().filter(|id| !rounds.contains(id));
    let others: Vec<_> = others.collect();
    let known: Vec<_> = bosses
        .iter()
        .chain(&others)
        .map(|id| id.0.as_str())
        .collect();
    for name in &options.names {
        let there = known.contains(&name.as_str());
        ensure!(there, "no enemy {name:?}, there are: {}", known.join(", "));
    }

    let ticks = secs(options.seconds);
    let wanted = |id: &EnemyDefId| options.names.is_empty() || options.names.contains(&id.0);
    let mut groups = Vec::new();
    for (title, enemies) in [("Боссы", &bosses), ("Другие враги", &others)] {
        let enemies = enemies.iter().filter(|id| wanted(id));
        let subjects = enemies.map(|id| enemy(id, ticks, options.seed, bundle));
        let subjects: Vec<_> = subjects.collect();
        if !subjects.is_empty() {
            groups.push(json!({ "title": title, "subjects": subjects }));
        }
    }
    if options.names.is_empty() {
        let order: Vec<_> = bosses.iter().chain(&others).copied().collect();
        let subjects = patterns(&order, options.seed, bundle);
        groups.push(json!({ "title": "Узоры пуль", "subjects": subjects }));
    }

    let subjects = groups.iter().flat_map(|group| group["subjects"].as_array());
    let failed = subjects.flatten().filter_map(|subject| {
        let error = subject["error"].as_str()?;
        Some(format!("{}: {error}", subject["file"].as_str()?))
    });
    let failed = failed.collect();

    let class = content.classes.values().next().context("no classes")?;
    let map = bundle.maps.get("arena").context("no map of the arena")?;
    let (middle, radius) = map.circle.context("the arena is not round")?;
    let data = json!({
        "rate": TICK_RATE,
        // The browser would round a large one.
        "seed": options.seed.to_string(),
        "rug": { "middle": [middle.x, middle.y], "radius": radius },
        "near": NEAR,
        "walk": WALK_DISTANCE,
        "player": { "picture": class.sprite, "radius": content.rules.player.radius },
        "warning": OwnSprite::TELEGRAPH.name(),
        "pictures": pictures(bundle),
        "groups": groups,
    });
    // Within a script, this is the only letter that could end it.
    let data = serde_json::to_string(&data)?.replace('<', "\\u003c");
    Ok((PAGE.replace(DATA, &data), failed))
}

/// By the name of the sprite: those of the enemies with all their poses, of the player, and the sign of
/// a warning. The sizes are in tiles.
fn pictures(bundle: &Bundle) -> Value {
    let content = &bundle.content;
    let mut names: BTreeSet<String> = content.classes.values().map(|c| c.sprite.clone()).collect();
    names.insert(OwnSprite::TELEGRAPH.name().to_owned());
    for enemy in content.enemies.values() {
        names.insert(enemy.sprite.clone());
        for action in enemy.phases.iter().flat_map(|phase| &phase.actions) {
            if let Action::Pose(pose) = action {
                names.insert(picture(&enemy.sprite, pose));
            }
        }
    }
    let pictures = names.into_iter().filter_map(|name| {
        let sprite = bundle.sprites.get(&name)?;
        let file = match sprite.density {
            1 => format!("{name}.png"),
            density => format!("{name}@{density}x.png"),
        };
        let url = format!("{SPRITES}/{}", gallery::in_url(&file));
        let size = (sprite.size() / TILE).to_array();
        Some((name, json!({ "url": url, "size": size })))
    });
    Value::Object(pictures.collect())
}

/// The name of the sprite of a pose, as `content` has it.
fn picture(sprite: &str, pose: &str) -> String {
    if pose.is_empty() {
        sprite.to_owned()
    } else {
        format!("{sprite}.{pose}")
    }
}

/// An entry of the menu. `file` is what `data/` calls it. Without phases, the page tells why.
fn subject(
    id: &str,
    name: &str,
    file: &str,
    facts: &[String],
    phases: anyhow::Result<Vec<Value>>,
) -> Value {
    let (phases, error) = match phases {
        Ok(phases) => (phases, None),
        Err(error) => (Vec::new(), Some(format!("{error:#}"))),
    };
    json!({
        "id": id,
        "name": name,
        "file": file,
        "facts": facts,
        "phases": phases,
        "error": error,
    })
}

/// An enemy with each of its phases.
fn enemy(id: &EnemyDefId, ticks: Tick, seed: u64, bundle: &Bundle) -> Value {
    let def = &bundle.content.enemies[id];
    let mut from = 1.0;
    let phases = def.phases.iter().enumerate().map(|(i, phase)| {
        let scene = Scene::phase(bundle, id, i, ticks)?;
        let fights = fights(&scene, seed, bundle).with_context(|| format!("phase {}", i + 1))?;
        let actions = phase
            .actions
            .iter()
            .map(|action| told(action, &def.sprite, bundle));
        let begins = std::mem::replace(&mut from, phase.until_hp);
        Ok(json!({
            "from": (begins * 100.0_f32).round() as u32,
            "actions": actions.collect::<Vec<_>>(),
            "fights": fights,
        }))
    });
    let phases = phases.collect();
    let facts = [format!("{} здоровья", def.hp)];
    subject(&id.0, &def.name, &id.0, &facts, phases)
}

/// Every pattern by itself, in the order in which `enemies` fire them, and at last those nobody fires.
fn patterns(enemies: &[&EnemyDefId], seed: u64, bundle: &Bundle) -> Vec<Value> {
    let content = &bundle.content;
    let fired = |enemy: &EnemyDefId| {
        let phases = content.enemies[enemy].phases.iter();
        let patterns = phases
            .flat_map(|phase| &phase.actions)
            .filter_map(|a| match a {
                Action::Attack { pattern, .. } => Some(pattern),
                _ => None,
            });
        patterns.collect::<Vec<_>>()
    };
    let mut ids: Vec<&PatternId> = Vec::new();
    for id in enemies
        .iter()
        .flat_map(|enemy| fired(enemy))
        .chain(content.patterns.keys())
    {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let subjects = ids.into_iter().map(|id| {
        let def = &content.patterns[id];
        let who = enemies.iter().filter(|enemy| fired(enemy).contains(&id));
        let who: Vec<_> = who.copied().collect();
        let names = who.iter().map(|who| content.enemies[*who].name.as_str());
        let names = names.collect::<Vec<_>>().join(", ");
        let facts = [
            format!(
                "стреляет: {}",
                if who.is_empty() {
                    "пока никто"
                } else {
                    &names
                }
            ),
            plural(def.count.into(), ["пуля", "пули", "пуль"]),
            format!("{} в секунду", tiles(def.speed)),
            format!("летит {} с", number(def.life)),
            format!("урон {}", def.damage),
        ];
        let phases = || {
            let shooter = who.first().or(enemies.first()).context("no enemies")?;
            let scene = Scene::pattern(bundle, id, shooter)?;
            let sprite = &content.enemies[*shooter].sprite;
            let actions = scene.actions().iter();
            let actions = actions.map(|action| told(action, sprite, bundle));
            Ok(vec![json!({
                "actions": actions.collect::<Vec<_>>(),
                "fights": fights(&scene, seed, bundle)?,
            })])
        };
        let menu = format!("pattern:{}", id.0);
        subject(&menu, &pattern_name(def), &id.0, &facts, phases())
    });
    subjects.collect()
}

fn fights(scene: &Scene, seed: u64, bundle: &Bundle) -> anyhow::Result<Vec<Value>> {
    let fights = PLAYERS
        .iter()
        .map(|&player| Ok(fight(&record(scene, player, seed)?, bundle)));
    fights.collect()
}

/// A recording for the page. All that is long is packed.
fn fight(r: &Recording, bundle: &Bundle) -> Value {
    let figures = r.figures.iter().map(|figure| {
        let def = &bundle.content.enemies[&figure.kind];
        let looks = figure.looks.iter().map(|look| {
            let picture = picture(&def.sprite, &look.pose);
            json!([look.since, picture, look.pose, look.invulnerable])
        });
        let attacks = figure
            .attacks
            .iter()
            .map(|a| json!([a.from, a.to, a.volleys]));
        json!({
            "radius": def.radius,
            "looks": looks.collect::<Vec<_>>(),
            "attacks": attacks.collect::<Vec<_>>(),
        })
    });
    let steps = r.steps.iter().map(|s| (s.action, s.from, s.to));
    json!({
        "ticks": r.ticks,
        "player": tracks([(0, &r.player[..])].into_iter()),
        "figures": figures.collect::<Vec<_>>(),
        "paths": tracks(r.figures.iter().map(|figure| (figure.since, &figure.path[..]))),
        "bullets": tracks(r.bullets.iter().map(|bullet| (bullet.since, &bullet.path[..]))),
        "sizes": pack(r.bullets.iter().map(|bullet| hundredths(bullet.radius))),
        "hits": r.hits,
        "steps": steps.collect::<Vec<_>>(),
        "moves": r.moves,
        "rounds": r.rounds(),
        "air": changes(&r.air),
        "near": changes(&r.near),
        "upTo": of_bullets(most(&r.air).0),
        "mostAir": most(&r.air),
        "mostNear": most(&r.near),
    })
}

/// The largest of `counts`, and the first tick that has it.
fn most(counts: &[u32]) -> (u32, usize) {
    let most = counts.iter().copied().max().unwrap_or(0);
    (
        most,
        counts.iter().position(|count| *count == most).unwrap_or(0),
    )
}

/// An action of an enemy that looks like `sprite`: in words, with what it is about, as the files in
/// `data/` name it, and with the picture of that.
fn told(action: &Action, sprite: &str, bundle: &Bundle) -> Value {
    let (kind, file, picture) = match action {
        Action::Wait(_) => ("wait", None, None),
        Action::Pose(pose) => {
            let file = (!pose.is_empty()).then_some(pose);
            ("look", file, Some(picture(sprite, pose)))
        }
        Action::Invulnerable(_) => ("shield", None, None),
        Action::Teleport(_) | Action::MoveTo { .. } => ("move", None, None),
        Action::Attack { pattern, .. } => ("attack", Some(&pattern.0), None),
        Action::Summon { enemy, .. } => {
            let def = bundle.content.enemies.get(enemy);
            let picture = def.map(|def| def.sprite.clone());
            ("summon", Some(&enemy.0), picture)
        }
    };
    let text = action_name(action, bundle);
    json!({ "kind": kind, "text": text, "file": file, "picture": picture })
}

fn action_name(action: &Action, bundle: &Bundle) -> String {
    let place = |to: &Target| match to {
        Target::Center => "в середину ковра",
        Target::Player => "к игроку",
        Target::Random { .. } => "в случайное место",
    };
    match action {
        Action::Wait(_) => "Пауза".to_owned(),
        Action::Pose(pose) if pose.is_empty() => "Обычный вид".to_owned(),
        Action::Pose(_) => "Меняет вид".to_owned(),
        Action::Invulnerable(true) => "Становится неуязвимым".to_owned(),
        Action::Invulnerable(false) => "Снова уязвим".to_owned(),
        Action::Teleport(to) => format!("Мгновенно переносится {}", place(to)),
        Action::MoveTo { to, speed, wait } => {
            let go = format!("Идёт {}, {} в секунду", place(to), tiles(*speed));
            if *wait {
                go
            } else {
                go + ", и сразу делает следующее"
            }
        }
        Action::Attack {
            pattern,
            aim,
            times,
            every,
            spin_deg,
            ..
        } => {
            let def = bundle.content.patterns.get(pattern);
            let mut text = def.map_or_else(|| pattern.0.clone(), pattern_name);
            text += match aim {
                Aim::Fixed(_) => "",
                Aim::AtPlayer => " в игрока",
                Aim::LeadPlayer => " наперерез игроку",
            };
            if *times > 1 {
                let times = plural(*times, ["раз", "раза", "раз"]);
                text += &format!(", {times} каждые {} с", number(*every));
                if *spin_deg != 0.0 {
                    // The axis y points down.
                    let way = if *spin_deg > 0.0 {
                        "по часовой стрелке"
                    } else {
                        "против часовой стрелки"
                    };
                    let degrees = number(spin_deg.abs());
                    text += &format!(", каждый раз ещё на {degrees}° {way}");
                }
            }
            text
        }
        Action::Summon { enemy, count, .. } => {
            let def = bundle.content.enemies.get(enemy);
            let name = def.map_or(&enemy.0, |def| &def.name);
            format!("Зовёт на помощь: {name}, чтобы стало {count}")
        }
    }
}

fn pattern_name(def: &PatternDef) -> String {
    let count = u32::from(def.count);
    let bullets = of_bullets(count);
    if def.arc_deg >= 360.0 {
        format!("Кольцо из {bullets}")
    } else if count > 1 {
        format!("Веер из {bullets}, {}°", number(def.arc_deg))
    } else {
        "Одна пуля".to_owned()
    }
}

/// As in «до 91 пули».
fn of_bullets(count: u32) -> String {
    plural(count, ["пули", "пуль", "пуль"])
}

/// As numbers are written in Russian.
fn number(value: f32) -> String {
    value.to_string().replace('.', ",")
}

fn tiles(count: f32) -> String {
    if count.fract() == 0.0 {
        plural(count as u32, ["клетка", "клетки", "клеток"])
    } else {
        format!("{} клетки", number(count))
    }
}

/// The forms are those of 1, 2 and 5.
fn plural(count: u32, [one, few, many]: [&str; 3]) -> String {
    let word = match (count % 10, count % 100) {
        (_, 11..=14) => many,
        (1, _) => one,
        (2..=4, _) => few,
        _ => many,
    };
    format!("{count} {word}")
}

/// What a length in tiles is on the page.
fn hundredths(tiles: f32) -> i32 {
    (tiles * 100.0).round() as i32
}

/// Each track is its first tick, its length, the first place and then every step from there. Places are
/// in hundredths of a tile, and each is rounded by itself, so the steps never add up to an error.
fn tracks<'a>(tracks: impl Iterator<Item = (Tick, &'a [Vec2])>) -> String {
    pack(tracks.flat_map(|(since, path)| {
        let mut last = [0, 0];
        let steps = path.iter().flat_map(move |at| {
            let at = at.to_array().map(hundredths);
            let step = [at[0] - last[0], at[1] - last[1]];
            last = at;
            step
        });
        [since as i32, path.len() as i32].into_iter().chain(steps)
    }))
}

/// The first of `counts`, and then how each differs from the one before.
fn changes(counts: &[u32]) -> String {
    let mut last = 0;
    pack(counts.iter().map(|&count| {
        let count = count as i32;
        count - std::mem::replace(&mut last, count)
    }))
}

const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Small numbers take one letter, whatever their sign, and larger ones as many as they need: a letter
/// has five bits, the lowest first, and says whether there are more.
fn pack(numbers: impl Iterator<Item = i32>) -> String {
    let mut text = String::new();
    for number in numbers {
        let mut left = ((number << 1) ^ (number >> 31)) as u32;
        while left >= 32 {
            text.push(DIGITS[(left & 31 | 32) as usize].into());
            left >>= 5;
        }
        text.push(DIGITS[left as usize].into());
    }
    text
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::LazyLock;

    use glam::vec2;
    use serde_json::Value;
    use sim::defs::{EnemyDef, Phase, Sprite};

    use super::*;

    static BUNDLE: LazyLock<Bundle> = LazyLock::new(|| {
        content::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../data")).unwrap()
    });

    /// Short, so that the tests are too.
    fn options(names: &[&str]) -> Options {
        Options {
            names: names.iter().map(|&name| name.to_owned()).collect(),
            seconds: 2.0,
            seed: 1,
            open: false,
        }
    }

    /// The page without what has failed.
    fn page(bundle: &Bundle, options: &Options) -> String {
        let (html, failed) = build(bundle, options).unwrap();
        assert!(failed.is_empty(), "{failed:?}");
        html
    }

    fn id(name: &str) -> EnemyDefId {
        EnemyDefId(name.to_owned())
    }

    fn attack(pattern: &str) -> Action {
        Action::Attack {
            telegraph: 0.5,
            pattern: PatternId(pattern.to_owned()),
            aim: Aim::AtPlayer,
            times: 1,
            every: 0.0,
            spin_deg: 0.0,
        }
    }

    /// The game with enemies and patterns of the tests' own, whatever the numbers in `data/` are. Each
    /// enemy has its phases: until which share of health, and what it fires.
    fn game(enemies: &[(&str, &[(f32, &str)])], patterns: &[&str]) -> Bundle {
        let mut bundle = BUNDLE.clone();
        let content = &mut bundle.content;
        let usual = content.enemies.values().next().unwrap().clone();
        let enemies = enemies.iter().map(|&(name, phases)| {
            let phases = phases.iter().map(|&(until_hp, pattern)| Phase {
                until_hp,
                actions: vec![attack(pattern), Action::Wait(1.0)],
            });
            let def = EnemyDef {
                name: name.to_uppercase(),
                phases: phases.collect(),
                ..usual.clone()
            };
            (id(name), def)
        });
        content.enemies = enemies.collect();
        let ring = PatternDef {
            count: 4,
            arc_deg: 360.0,
            speed: 4.0,
            life: 1.0,
            damage: 10,
            radius: 0.2,
            sprite: String::new(),
        };
        let patterns = patterns.iter();
        content.patterns = patterns
            .map(|&name| (PatternId(name.to_owned()), ring.clone()))
            .collect();
        bundle
    }

    /// What the page is told.
    fn told(html: &str) -> Value {
        let (_, rest) = html.split_once("id=\"data\">").unwrap();
        serde_json::from_str(rest.split_once("</script>").unwrap().0).unwrap()
    }

    /// The titles of the groups with what is in them.
    fn groups(page: &Value) -> Vec<(&str, Vec<&str>)> {
        let groups = page["groups"].as_array().unwrap().iter();
        groups
            .map(|group| {
                let subjects = group["subjects"].as_array().unwrap().iter();
                let ids = subjects.map(|subject| subject["id"].as_str().unwrap());
                (group["title"].as_str().unwrap(), ids.collect())
            })
            .collect()
    }

    #[test]
    fn bosses_come_first_then_the_others_then_the_patterns() {
        let mut bundle = game(
            &[
                ("bear", &[(0.0, "ring")]),
                ("lump", &[(0.0, "fan")]),
                ("mouse", &[(0.0, "spiral")]),
            ],
            &["fan", "nobody", "ring", "spiral"],
        );
        bundle.content.rules.arena.rounds = ["mouse", "bear", "mouse"].map(id).into();
        let page = told(&page(&bundle, &options(&[])));
        // The patterns by who fires them, in the same order.
        let patterns = ["spiral", "ring", "fan", "nobody"].map(|name| format!("pattern:{name}"));
        assert_eq!(
            groups(&page),
            [
                ("Боссы", vec!["mouse", "bear"]),
                ("Другие враги", vec!["lump"]),
                ("Узоры пуль", patterns.iter().map(String::as_str).collect()),
            ]
        );
    }

    #[test]
    fn a_phase_begins_where_the_one_before_it_ends() {
        let mut bundle = game(
            &[("king", &[(0.66, "ring"), (0.33, "ring"), (0.0, "ring")])],
            &["ring"],
        );
        bundle.content.rules.arena.rounds = vec![id("king")];
        let page = told(&page(&bundle, &options(&["king"])));
        assert_eq!(groups(&page), [("Боссы", vec!["king"])]);
        let king = &page["groups"][0]["subjects"][0];
        assert_eq!(king["name"], "KING");
        let phases = king["phases"].as_array().unwrap();
        let from: Vec<_> = phases.iter().map(|p| p["from"].as_u64().unwrap()).collect();
        assert_eq!(from, [100, 66, 33]);
        for phase in phases {
            assert_eq!(phase["fights"].as_array().unwrap().len(), 2);
        }
    }

    #[test]
    fn all_the_game_is_there() {
        let page = told(&page(&BUNDLE, &options(&[])));
        let groups = groups(&page);
        let there: BTreeSet<_> = groups.iter().flat_map(|(_, ids)| ids.clone()).collect();
        let content = &BUNDLE.content;
        let patterns = content
            .patterns
            .keys()
            .map(|id| format!("pattern:{}", id.0));
        let all: Vec<_> = content.enemies.keys().map(|id| id.0.clone()).collect();
        let all: Vec<_> = all.into_iter().chain(patterns).collect();
        assert_eq!(there, all.iter().map(String::as_str).collect());
    }

    #[test]
    fn an_unknown_name_says_which_are_known() {
        let known = BUNDLE.content.enemies.keys().map(|id| id.0.as_str());
        let known: Vec<_> = known.collect();
        let error = build(&BUNDLE, &options(&[known[0], "nobody"])).unwrap_err();
        let error = error.to_string();
        for name in known.into_iter().chain(["nobody"]) {
            assert!(error.contains(name), "{error}");
        }
    }

    #[test]
    fn a_new_enemy_needs_no_code() {
        let mut bundle = BUNDLE.clone();
        let enemies = &mut bundle.content.enemies;
        let mut dragon = enemies.values().next().unwrap().clone();
        dragon.name = "Дракон".to_owned();
        enemies.insert(id("dragon"), dragon);

        let html = page(&bundle, &options(&["dragon"]));
        let first = told(&html);
        assert_eq!(groups(&first), [("Другие враги", vec!["dragon"])]);
        assert_eq!(first["groups"][0]["subjects"][0]["name"], "Дракон");

        bundle.content.rules.arena.rounds.push(id("dragon"));
        let second = told(&page(&bundle, &options(&["dragon"])));
        assert_eq!(groups(&second), [("Боссы", vec!["dragon"])]);
    }

    /// One that cannot be recorded does not take the others with it.
    #[test]
    fn a_fight_that_fails_is_told_in_its_place() {
        let phases: &[(f32, &str)] = &[(0.0, "ring")];
        let mut bundle = game(&[("bad", phases), ("good", phases)], &["ring"]);
        // `content` would not let this in: a place that is none.
        let bad = bundle.content.enemies.get_mut(&id("bad")).unwrap();
        let nowhere = Action::MoveTo {
            to: Target::Random { radius: f32::NAN },
            speed: 6.0,
            wait: false,
        };
        bad.phases[0].actions.insert(0, nowhere);
        bundle.content.rules.arena.rounds = vec![id("good"), id("bad")];

        let (html, failed) = build(&bundle, &options(&["bad", "good"])).unwrap();

        let page = told(&html);
        assert_eq!(groups(&page), [("Боссы", vec!["good", "bad"])]);
        let [good, bad] = [0, 1].map(|i| &page["groups"][0]["subjects"][i]);
        assert_eq!(good["phases"].as_array().unwrap().len(), 1);
        assert_eq!(good["error"], Value::Null);
        assert_eq!(bad["phases"], json!([]));
        assert_eq!(bad["name"], "BAD");
        let reason = bad["error"].as_str().unwrap();
        assert!(reason.contains("does not fit"), "{reason}");
        assert_eq!(failed, [format!("bad: {reason}")]);
    }

    #[test]
    fn the_same_seed_gives_the_same_page() {
        let mut bundle = game(&[("bear", &[(0.0, "ring")])], &["ring"]);
        let bear = bundle.content.enemies.get_mut(&id("bear")).unwrap();
        let jump = Action::Teleport(Target::Random { radius: 6.0 });
        bear.phases[0].actions.insert(0, jump);
        let of = |seed| {
            let options = Options {
                seed,
                ..options(&["bear"])
            };
            page(&bundle, &options)
        };
        assert!(of(1) == of(1));
        let fights = |page| told(page)["groups"].clone();
        assert!(fights(&of(1)) != fights(&of(2)));
    }

    #[test]
    fn a_name_cannot_break_the_page() {
        let mut bundle = game(&[("bear", &[(0.0, "ring")])], &["ring"]);
        let usual = page(&bundle, &options(&["bear"]));
        let odd = "</script><b>\"&'";
        let bear = bundle.content.enemies.get_mut(&id("bear")).unwrap();
        bear.name = odd.to_owned();

        let html = page(&bundle, &options(&["bear"]));

        assert!(!html.contains("<b>"));
        let scripts = |html: &str| html.matches("</script>").count();
        assert_eq!(scripts(&html), scripts(&usual));
        assert_eq!(told(&html)["groups"][0]["subjects"][0]["name"], odd);
        // And the script puts no text into the page that could be taken for a tag.
        for way in [
            "innerHTML",
            "insertAdjacentHTML",
            "outerHTML",
            "document.write",
        ] {
            assert!(!html.contains(way), "{way}");
        }
    }

    #[test]
    fn a_picture_is_as_large_as_in_the_game() {
        let mut bundle = game(&[("bear", &[(0.0, "ring")])], &["ring"]);
        let bear = bundle.content.enemies.get_mut(&id("bear")).unwrap();
        bear.sprite = "bear".to_owned();
        let phase = &mut bear.phases[0];
        phase.actions.push(Action::Pose("angry".to_owned()));
        for (name, rect, density) in [
            ("bear", [0, 0, 96, 192], 2),
            ("bear.angry", [0, 0, 24, 24], 1),
        ] {
            let sprite = Sprite {
                page: 0,
                rect,
                density,
            };
            bundle.sprites.insert(name.to_owned(), sprite);
        }
        let pictures = &pictures(&bundle);
        // In tiles: a tile has 24 points.
        let bear = json!({ "url": "../../data/sprites/bear@2x.png", "size": [2.0, 4.0] });
        assert_eq!(pictures["bear"], bear);
        let angry = json!({ "url": "../../data/sprites/bear.angry.png", "size": [1.0, 1.0] });
        assert_eq!(pictures["bear.angry"], angry);
    }

    #[test]
    fn nothing_comes_from_outside() {
        let html = page(&BUNDLE, &options(&[]));
        assert!(!html.contains("http"));
        let content = &BUNDLE.content;
        let pictures = told(&html)["pictures"].clone();
        let player = &content.classes.values().next().unwrap().sprite;
        let enemies = content.enemies.values().map(|enemy| &enemy.sprite);
        for name in enemies.chain([player, &"telegraph".to_owned()]) {
            assert!(pictures[name]["url"].is_string(), "{name}");
        }
        for picture in pictures.as_object().unwrap().values() {
            let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/boss");
            let file = file.join(picture["url"].as_str().unwrap());
            // The folder of the page may not be there yet.
            let file = file.to_string_lossy().replace("target/boss/../../", "");
            assert!(Path::new(&file).is_file(), "{file}");
        }
    }

    /// Reads what `pack` has written, as the page does.
    fn unpack(text: &str) -> Vec<i32> {
        let (mut numbers, mut value, mut shift) = (Vec::new(), 0u32, 0);
        for letter in text.bytes() {
            let digit = DIGITS.iter().position(|digit| *digit == letter).unwrap() as u32;
            value |= (digit & 31) << shift;
            shift += 5;
            if digit & 32 == 0 {
                numbers.push((value >> 1) as i32 ^ -((value & 1) as i32));
                (value, shift) = (0, 0);
            }
        }
        numbers
    }

    #[test]
    fn packed_numbers_can_be_read_back() {
        let numbers = [0, 1, -1, 15, -16, 16, -17, 4000, -4000, i32::MAX, i32::MIN];
        let packed = pack(numbers.into_iter());
        assert_eq!(unpack(&packed), numbers);
        // A tick of the fastest bullet takes one letter for each side.
        assert_eq!(pack([12, -12].into_iter()).len(), 2);
    }

    #[test]
    fn a_track_is_where_it_was_and_then_how_far_it_went() {
        let path = [vec2(20.0, 32.0), vec2(20.071, 31.9), vec2(20.142, 31.9)];
        let packed = tracks([(7, &path[..])].into_iter());
        assert_eq!(unpack(&packed), [7, 3, 2000, 3200, 7, -10, 7, 0]);
    }

    #[test]
    fn an_action_is_told_in_plain_words() {
        let bundle = game(&[("lump", &[(0.0, "ring")])], &["ring"]);
        let attack = |times, aim, spin_deg| Action::Attack {
            telegraph: 0.5,
            pattern: PatternId("ring".to_owned()),
            aim,
            times,
            every: 0.12,
            spin_deg,
        };
        let go = |to, wait| Action::MoveTo {
            to,
            speed: 1.5,
            wait,
        };
        let random = Target::Random { radius: 6.0 };
        for (action, text) in [
            (Action::Wait(0.8), "Пауза"),
            (Action::Pose(String::new()), "Обычный вид"),
            (Action::Pose("box".to_owned()), "Меняет вид"),
            (Action::Invulnerable(true), "Становится неуязвимым"),
            (Action::Invulnerable(false), "Снова уязвим"),
            (
                Action::Teleport(random),
                "Мгновенно переносится в случайное место",
            ),
            (
                go(Target::Center, true),
                "Идёт в середину ковра, 1,5 клетки в секунду",
            ),
            (
                go(Target::Player, false),
                "Идёт к игроку, 1,5 клетки в секунду, и сразу делает следующее",
            ),
            (attack(1, Aim::AtPlayer, 0.0), "Кольцо из 4 пуль в игрока"),
            (
                attack(1, Aim::LeadPlayer, 0.0),
                "Кольцо из 4 пуль наперерез игроку",
            ),
            (
                attack(24, Aim::Fixed(0.0), 11.0),
                "Кольцо из 4 пуль, 24 раза каждые 0,12 с, каждый раз ещё на 11° по часовой стрелке",
            ),
            (
                attack(2, Aim::Fixed(0.0), -7.5),
                "Кольцо из 4 пуль, 2 раза каждые 0,12 с, каждый раз ещё на 7,5° против часовой стрелки",
            ),
            (
                Action::Summon {
                    enemy: id("lump"),
                    count: 3,
                    radius: 3.0,
                },
                "Зовёт на помощь: LUMP, чтобы стало 3",
            ),
        ] {
            assert_eq!(action_name(&action, &bundle), text);
        }
    }

    /// The names of the data say nothing to most people, and yet whoever edits it needs them.
    #[test]
    fn an_action_shows_what_it_is_about() {
        let mut bundle = game(&[("lump", &[(0.0, "ring")])], &["ring"]);
        let lump = bundle.content.enemies.get_mut(&id("lump")).unwrap();
        lump.sprite = "cotton".to_owned();
        let summon = Action::Summon {
            enemy: id("lump"),
            count: 3,
            radius: 3.0,
        };
        for (action, file, picture) in [
            (
                Action::Pose("box".to_owned()),
                json!("box"),
                json!("bear.box"),
            ),
            (attack("ring"), json!("ring"), Value::Null),
            (summon, json!("lump"), json!("cotton")),
            (Action::Wait(1.0), Value::Null, Value::Null),
        ] {
            let told = super::told(&action, "bear", &bundle);
            assert_eq!((&told["file"], &told["picture"]), (&file, &picture));
        }
    }

    #[test]
    fn a_count_goes_with_its_word() {
        for (count, text) in [
            (1, "1 пули"),
            (2, "2 пуль"),
            (11, "11 пуль"),
            (91, "91 пули"),
            (106, "106 пуль"),
            (141, "141 пули"),
            (520, "520 пуль"),
        ] {
            assert_eq!(of_bullets(count), text);
        }
        let bundle = game(&[("bear", &[(0.0, "ring")])], &["ring"]);
        let page = told(&page(&bundle, &options(&["bear"])));
        let fight = &page["groups"][0]["subjects"][0]["phases"][0]["fights"][0];
        let most = fight["mostAir"][0].as_u64().unwrap() as u32;
        assert!(most > 0);
        assert_eq!(fight["upTo"], of_bullets(most));
    }

    #[test]
    fn a_pattern_is_named_by_its_shape() {
        let pattern = |count, arc_deg| PatternDef {
            count,
            arc_deg,
            ..BUNDLE.content.patterns.values().next().unwrap().clone()
        };
        for (count, arc, name) in [
            (16, 360.0, "Кольцо из 16 пуль"),
            (21, 360.0, "Кольцо из 21 пули"),
            (11, 400.0, "Кольцо из 11 пуль"),
            (5, 40.0, "Веер из 5 пуль, 40°"),
            (1, 40.0, "Одна пуля"),
        ] {
            assert_eq!(pattern_name(&pattern(count, arc)), name);
        }
    }

    #[test]
    fn options_are_read() {
        let of = |line: &str| {
            let args: Vec<_> = line.split_whitespace().map(str::to_owned).collect();
            parse(&args)
        };
        let usual = Options {
            names: Vec::new(),
            seconds: 30.0,
            seed: 1,
            open: false,
        };
        assert_eq!(of("").unwrap(), usual);
        let all = of("jack_box --seconds 12.5 plush_king --seed 9 --open").unwrap();
        let expected = Options {
            names: vec!["jack_box".to_owned(), "plush_king".to_owned()],
            seconds: 12.5,
            seed: 9,
            open: true,
        };
        assert_eq!(all, expected);
        for wrong in [
            "--seconds",
            "--seconds 0",
            "--seconds NaN",
            "--seconds 100000",
            "--seed x",
            "--fast",
        ] {
            assert!(of(wrong).is_err(), "{wrong}");
        }
    }
}
