//! One frame of the game as a PNG file, to look at without starting the game.

use std::f32::consts::TAU;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use client::{
    BulletView, Camera, EnemyView, MeView, NumberView, OtherView, Screen, Sight, ViewState,
};
use glam::{UVec2, Vec2, vec2};
use render::{build_scene, draw_offscreen, viewport};
use sim::EntityId;
use sim::defs::Bundle;

struct Options {
    map: String,
    /// Where the player is, in tiles, with nobody around. Without it, there is a fight by the spawn.
    at: Option<Vec2>,
    degrees: f32,
    size: UVec2,
    out: PathBuf,
}

pub fn run(data: &Path, args: &[String]) -> anyhow::Result<()> {
    let options = parse(args).context(crate::USAGE)?;
    let bundle = content::load(data)
        .map_err(|errors| anyhow::anyhow!("the content is broken: {errors:#?}"))?;
    let map = bundle
        .maps
        .get(&options.map)
        .with_context(|| format!("there is no map {:?}", options.map))?;
    let view = match options.at {
        Some(at) => ViewState {
            me: staged(at, &bundle)?.me,
            screen: Screen::World,
            ..ViewState::default()
        },
        // In the town, this is by the corners of three rooms.
        None => staged(map.spawn + vec2(-4.0, -2.5), &bundle)?,
    };
    let camera = Camera {
        center: view.me.pos,
        angle: options.degrees.to_radians(),
        player: Sight::default().place(),
    };
    let half = viewport(options.size).half;
    let scene = build_scene(&view, map, &bundle, &camera, half);
    let picture = draw_offscreen(options.size, &scene, &bundle, Some(&options.map))?;
    picture.save(&options.out)?;
    Ok(())
}

fn parse(args: &[String]) -> anyhow::Result<Options> {
    let mut options = Options {
        map: "town".to_owned(),
        at: None,
        degrees: 0.0,
        size: UVec2::new(1920, 1080),
        out: PathBuf::new(),
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--map" => options.map = value()?.clone(),
            "--at" => {
                let at = value()?.split_once(',').context("--at is like 24.5,30")?;
                options.at = Some(vec2(at.0.parse()?, at.1.parse()?));
            }
            "--angle" => options.degrees = value()?.parse()?,
            "--size" => {
                let size = value()?
                    .split_once('x')
                    .context("--size is like 2560x1440")?;
                options.size = UVec2::new(size.0.parse()?, size.1.parse()?);
            }
            flag if flag.starts_with("--") => bail!("unknown option {flag}"),
            path => options.out = path.into(),
        }
    }
    if options.out.as_os_str().is_empty() {
        bail!("where should the picture go?");
    }
    Ok(options)
}

/// A bit of everything around `center`.
fn staged(center: Vec2, bundle: &Bundle) -> anyhow::Result<ViewState> {
    let content = &bundle.content;
    let class = content.classes.keys().next().context("no classes")?;
    let enemy = content.rules.arena.rounds.first().context("no bosses")?;
    let boss = center + vec2(4.5, -2.0);

    let ring = |radius: f32| {
        let angles = (0..16).map(|i| i as f32 / 16.0 * TAU);
        angles.map(move |angle| boss + Vec2::from_angle(angle) * radius)
    };
    let bullet = |sprite: &str, pos, hostile, mine| BulletView {
        sprite: sprite.to_owned(),
        pos,
        hostile,
        mine,
    };
    let hostile = ring(2.0).chain(ring(4.6));
    let hostile = hostile.map(|pos| bullet("bullet_enemy", pos, true, false));
    let mut bullets: Vec<BulletView> = hostile.collect();
    let friend = center + vec2(-1.0, 3.0);
    for way in [1.2, 2.6] {
        let flown = (boss - center).normalize() * way;
        bullets.push(bullet("shot_player", center + flown, false, true));
        bullets.push(bullet("shot_volley", friend + flown, false, false));
    }

    // In the town: behind a wall, before one and beside one.
    let by_walls = [vec2(-4.0, 0.0), vec2(-5.0, 2.9), vec2(-1.2, 1.5)];
    let places = by_walls.map(|way| center + way).into_iter().chain([friend]);
    let others = places.zip(2..).map(|(pos, id)| OtherView {
        id: EntityId(id),
        class: class.clone(),
        pos,
        hp: 0.7,
        shooting: None,
    });
    let number = |text: &str, enemy, pos, age| NumberView {
        text: text.to_owned(),
        enemy,
        pos,
        age,
    };
    Ok(ViewState {
        screen: Screen::World,
        me: MeView {
            class: class.clone(),
            pos: center,
            hp: 130.0,
            max_hp: 200.0,
            mp: 80.0,
            max_mp: 100.0,
            heals: 2,
            shooting: None,
        },
        others: others.collect(),
        enemies: vec![EnemyView {
            kind: enemy.clone(),
            pos: boss,
            pose: String::new(),
            hp: 0.6,
            boss: true,
            warning: Some(0.7),
            reaches: true,
        }],
        bullets,
        numbers: vec![
            number("26", Some(enemy.clone()), boss, 0.1),
            number("35", None, center, 0.35),
        ],
        ..ViewState::default()
    })
}
