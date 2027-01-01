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
    let html = build(&bundle, &options)?;
    fs::create_dir_all(&folder).context("target/boss")?;
    fs::write(&file, html).context("target/boss/index.html")?;
    println!("target/boss/index.html");
    if options.open {
        gallery::show(&file)?;
    }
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

/// The whole page.
fn build(bundle: &Bundle, options: &Options) -> anyhow::Result<String> {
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
        let subjects = subjects.collect::<anyhow::Result<Vec<_>>>()?;
        if !subjects.is_empty() {
            groups.push(json!({ "title": title, "subjects": subjects }));
        }
    }
    if options.names.is_empty() {
        let order: Vec<_> = bosses.iter().chain(&others).copied().collect();
        let subjects = patterns(&order, options.seed, bundle)?;
        groups.push(json!({ "title": "Узоры пуль", "subjects": subjects }));
    }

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
    Ok(PAGE.replace(DATA, &data))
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

/// An enemy with each of its phases.
fn enemy(id: &EnemyDefId, ticks: Tick, seed: u64, bundle: &Bundle) -> anyhow::Result<Value> {
    let def = &bundle.content.enemies[id];
    let mut from = 1.0;
    let mut phases = Vec::new();
    for (i, phase) in def.phases.iter().enumerate() {
        let scene = Scene::phase(bundle, id, i, ticks)?;
        let fights = fights(&scene, seed, bundle).with_context(|| format!("{} {}", id.0, i + 1))?;
        let actions = phase
            .actions
            .iter()
            .map(|action| told(action, &def.sprite, bundle));
        phases.push(json!({
            "from": (from * 100.0_f32).round() as u32,
            "actions": actions.collect::<Vec<_>>(),
            "fights": fights,
        }));
        from = phase.until_hp;
    }
    Ok(json!({
        "id": id.0,
        "name": def.name,
        "file": id.0,
        "facts": [format!("{} здоровья", def.hp)],
        "phases": phases,
    }))
}

/// Every pattern by itself, in the order in which `enemies` fire them, and at last those nobody fires.
fn patterns(enemies: &[&EnemyDefId], seed: u64, bundle: &Bundle) -> anyhow::Result<Vec<Value>> {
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
        let shooter = who.first().or(enemies.first()).context("no enemies")?;
        let scene = Scene::pattern(bundle, id, shooter)?;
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
        let sprite = &content.enemies[*shooter].sprite;
        let actions = scene
            .actions()
            .iter()
            .map(|action| told(action, sprite, bundle));
        Ok(json!({
            "id": format!("pattern:{}", id.0),
            "name": pattern_name(def),
            "file": id.0,
            "facts": facts,
            "phases": [{
                "actions": actions.collect::<Vec<_>>(),
                "fights": fights(&scene, seed, bundle).with_context(|| id.0.clone())?,
            }],
        }))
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
    let bullets = plural(count, ["пули", "пуль", "пуль"]);
    if def.arc_deg >= 360.0 {
        format!("Кольцо из {bullets}")
    } else if count > 1 {
        format!("Веер из {bullets}, {}°", number(def.arc_deg))
    } else {
        "Одна пуля".to_owned()
    }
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
    use sim::defs::{Aim, EnemyDefId, PatternId, Target};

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
        let page = told(&build(&BUNDLE, &options(&[])).unwrap());
        let groups = groups(&page);
        assert_eq!(
            groups[0],
            ("Боссы", vec!["windup_mouse", "jack_box", "plush_king"])
        );
        assert_eq!(groups[1], ("Другие враги", vec!["cotton_lump"]));
        assert_eq!(groups[2].0, "Узоры пуль");
        // By who fires them, in the same order.
        assert_eq!(groups[2].1[0], "pattern:mouse_ring");
        assert_eq!(groups[2].1.len(), BUNDLE.content.patterns.len());
        assert_eq!(groups.len(), 3);
    }

    #[test]
    fn a_phase_begins_where_the_one_before_it_ends() {
        let page = told(&build(&BUNDLE, &options(&["plush_king"])).unwrap());
        assert_eq!(groups(&page), [("Боссы", vec!["plush_king"])]);
        let king = &page["groups"][0]["subjects"][0];
        assert_eq!(king["name"], "Плюшевый король");
        let phases = king["phases"].as_array().unwrap();
        let from: Vec<_> = phases.iter().map(|p| p["from"].as_u64().unwrap()).collect();
        assert_eq!(from, [100, 66, 33]);
        for phase in phases {
            assert_eq!(phase["fights"].as_array().unwrap().len(), 2);
        }
    }

    #[test]
    fn an_unknown_name_says_which_are_known() {
        let error = build(&BUNDLE, &options(&["jack_box", "dragon"])).unwrap_err();
        let error = error.to_string();
        for name in [
            "dragon",
            "windup_mouse",
            "jack_box",
            "plush_king",
            "cotton_lump",
        ] {
            assert!(error.contains(name), "{error}");
        }
    }

    #[test]
    fn a_new_enemy_needs_no_code() {
        let mut bundle = BUNDLE.clone();
        let enemies = &mut bundle.content.enemies;
        let mut dragon = enemies[&EnemyDefId("jack_box".to_owned())].clone();
        dragon.name = "Дракон".to_owned();
        enemies.insert(EnemyDefId("dragon".to_owned()), dragon);

        let page = told(&build(&bundle, &options(&["dragon"])).unwrap());
        assert_eq!(groups(&page), [("Другие враги", vec!["dragon"])]);
        assert_eq!(page["groups"][0]["subjects"][0]["name"], "Дракон");

        let rounds = &mut bundle.content.rules.arena.rounds;
        rounds.push(EnemyDefId("dragon".to_owned()));
        let page = told(&build(&bundle, &options(&["dragon"])).unwrap());
        assert_eq!(groups(&page), [("Боссы", vec!["dragon"])]);
    }

    #[test]
    fn the_same_seed_gives_the_same_page() {
        let of = |seed| {
            let options = Options {
                seed,
                ..options(&["jack_box"])
            };
            build(&BUNDLE, &options).unwrap()
        };
        assert!(of(1) == of(1));
        let fights = |page| told(page)["groups"].clone();
        assert!(fights(&of(1)) != fights(&of(2)));
    }

    #[test]
    fn a_name_cannot_break_the_page() {
        let mut bundle = BUNDLE.clone();
        let odd = "</script><b>\"&'";
        let enemy = bundle
            .content
            .enemies
            .get_mut(&EnemyDefId("cotton_lump".to_owned()));
        enemy.unwrap().name = odd.to_owned();
        let usual = build(&BUNDLE, &options(&["cotton_lump"])).unwrap();

        let html = build(&bundle, &options(&["cotton_lump"])).unwrap();

        assert!(!html.contains("<b>"));
        let scripts = |html: &str| html.matches("</script>").count();
        assert_eq!(scripts(&html), scripts(&usual));
        let page = told(&html);
        assert_eq!(page["groups"][0]["subjects"][0]["name"], odd);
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
    fn nothing_comes_from_outside() {
        let html = build(&BUNDLE, &options(&["windup_mouse"])).unwrap();
        assert!(!html.contains("http"));
        let pictures = told(&html)["pictures"].clone();
        let mouse = &pictures["windup_mouse"];
        assert_eq!(mouse["url"], "../../data/sprites/windup_mouse@8x.png");
        // In tiles: a tile has 24 points.
        assert_eq!(mouse["size"], serde_json::json!([45.0 / 24.0, 42.0 / 24.0]));
        for name in ["windup_mouse.still", "toy_soldier", "telegraph"] {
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
        let attack = |times, aim, spin_deg| Action::Attack {
            telegraph: 0.5,
            pattern: PatternId("jack_spiral".to_owned()),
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
                    enemy: EnemyDefId("cotton_lump".to_owned()),
                    count: 3,
                    radius: 3.0,
                },
                "Зовёт на помощь: Комок ваты, чтобы стало 3",
            ),
        ] {
            assert_eq!(action_name(&action, &BUNDLE), text);
        }
    }

    /// The names of the data say nothing to most people, and yet whoever edits it needs them.
    #[test]
    fn an_action_shows_what_it_is_about() {
        let html = build(&BUNDLE, &options(&["jack_box", "plush_king"])).unwrap();
        let page = told(&html);
        let action = |subject: usize, phase: usize, action: usize| {
            let phase = &page["groups"][0]["subjects"][subject]["phases"][phase];
            let action = &phase["actions"][action];
            (action["file"].clone(), action["picture"].clone())
        };
        assert_eq!(action(0, 0, 1), (json!("box"), json!("jack_box.box")));
        assert_eq!(action(0, 0, 6), (json!("jack_spiral"), Value::Null));
        assert_eq!(
            action(1, 1, 0),
            (json!("cotton_lump"), json!("cotton_lump"))
        );
        assert_eq!(action(1, 1, 1), (Value::Null, Value::Null));
    }

    #[test]
    fn a_pattern_is_named_by_its_shape() {
        let pattern = |count, arc_deg| PatternDef {
            count,
            arc_deg,
            ..BUNDLE.content.patterns[&PatternId("mouse_fan".to_owned())].clone()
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
