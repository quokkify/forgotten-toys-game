//! What tells the player how the fight stands: signs, numbers, the mark and the arrow.

mod common;

use client::{EnemyView, NumberView, OtherView, Sight, ViewState};
use common::{HALF, ODD_ANGLES, alone, bundle, camera, camera_of, feet, map, mouse, quads};
use glam::{Vec2, uvec2, vec2};
use render::{Bars, DrawItem, Field, Layer, Shape, build_scene};
use sim::EntityId;
use sim::arena::ArenaPhase;
use sim::character::Item;
use sim::defs::{ClassId, EnemyDefId, ItemDefId};
use sim::loot::{Bag, BagId};
use sim::map::{Map, Picture};
use sim::math::Angle;

/// The player is in the middle of it.
fn rug() -> (Map, Vec2) {
    let map = map(uvec2(80, 80), "floor_wood", &[]);
    let middle = map.spawn;
    (map, middle)
}

/// Where the middle of a sprite is and how large it is drawn.
fn placed(item: &DrawItem) -> (Vec2, Vec2) {
    match item.shape {
        Shape::Quad([a, b, c, _])
        | Shape::Part {
            corners: [a, b, c, _],
            ..
        } => ((a + c) / 2.0, vec2(a.distance(b), b.distance(c))),
        Shape::Level { at, from, to } => (at + (from + to) / 2.0, to - from),
        Shape::Upright(foot) | Shape::Mirrored(foot) => {
            let size = bundle().sprites[item.sprite].size();
            (foot - vec2(0.0, size.y / 2.0), size)
        }
    }
}

fn scene<'a>(
    view: &'a ViewState,
    map: &'a Map,
    degrees: f32,
    field: impl Into<Field>,
) -> Vec<DrawItem<'a>> {
    build_scene(view, map, bundle(), &camera(view.me.pos, degrees), field)
}

fn all<'a>(scene: &[DrawItem<'a>], sprite: &str) -> Vec<DrawItem<'a>> {
    let items = scene.iter().filter(|item| item.sprite == sprite);
    items.copied().collect()
}

/// `half` of the narrowest window, of the usual one, of the one of the owner and of the widest.
const FIELDS: [Vec2; 4] = [
    vec2(320.0, 240.0),
    HALF,
    vec2(334.88, 180.0),
    vec2(432.0, 180.0),
];

/// The columns of the app in all of these: as high as they may be, short ones, and none.
fn fields() -> impl Iterator<Item = Field> {
    let columns = [
        [180.0, 180.0],
        [100.0, 150.0],
        [180.0, 0.0],
        [0.0, 60.0],
        // The things of the player reach down below the middle.
        [234.0, 177.0],
        // As high as with all that can be told at once.
        [325.0, 315.0],
    ];
    let fields = FIELDS.into_iter();
    fields.flat_map(move |half| {
        columns.map(|columns| Field {
            columns,
            ..half.into()
        })
    })
}

/// How far down the column beside `at` reaches.
fn below_column(at: Vec2, field: Field) -> f32 {
    field.columns[usize::from(at.x > 0.0)] - field.half.y
}

/// How far from the middle to the side it is free at `at`. The columns are 130 points wide.
fn free(at: Vec2, field: Field) -> f32 {
    let beside_a_column = at.y < below_column(at, field);
    field.half.x - if beside_a_column { 130.0 } else { 0.0 }
}

fn assert_not_covered(item: &DrawItem, field: Field) {
    let (at, size) = placed(item);
    let reach = size.max_element() / 2.0;
    // Where it only touches a column, the last digit may say otherwise.
    let free = free(at - vec2(0.0, reach - 1e-3), field) + 1e-3;
    assert!(at.x.abs() + reach <= free, "{item:?} on {field:?}");
    let half = field.half.y + 1e-3;
    assert!(at.y.abs() + reach <= half, "{item:?} on {field:?}");
}

/// Angles of the world.
const EAST: Angle = Angle(0);
const WEST: Angle = Angle(1 << 15);

/// The standing pictures whose names begin with `name`, with their shapes.
fn figures(view: &ViewState, map: &Map, name: &str) -> Vec<(String, Shape)> {
    let scene = scene(view, map, 0.0, HALF);
    let standing = scene.iter().filter(|item| item.layer == Layer::Standing);
    let named = standing.filter(|item| item.sprite.starts_with(name));
    named
        .map(|item| (item.sprite.to_owned(), item.shape))
        .collect()
}

fn figure(sprite: &str, shape: Shape) -> (String, Shape) {
    (sprite.to_owned(), shape)
}

#[test]
fn a_hero_that_shoots_wears_the_pose() {
    let (map, middle) = rug();
    let stands = alone(middle);
    let stands = scene(&stands, &map, 0.0, HALF);
    let [foot] = feet(&stands, "toy_soldier")[..] else {
        panic!("one soldier expected");
    };
    // It stands where it stood, whatever it does.
    for (shooting, shown) in [
        (None, figure("toy_soldier", Shape::Upright(foot))),
        (
            Some(EAST),
            figure("toy_soldier.shoot", Shape::Upright(foot)),
        ),
        (
            Some(WEST),
            figure("toy_soldier.shoot", Shape::Mirrored(foot)),
        ),
    ] {
        let mut view = alone(middle);
        view.me.shooting = shooting;
        assert_eq!(figures(&view, &map, "toy_soldier"), [shown], "{shooting:?}");
        let scene = scene(&view, &map, 0.0, HALF);
        // The shadow does not turn.
        assert_eq!(feet(&scene, "shadow"), feet(&stands, "shadow"));
    }
}

/// Regression guard: the side was taken from the angle in the world, so with the view turned by
/// `Q` and `E` the soldier fired behind himself.
#[test]
fn the_weapon_points_to_where_the_cursor_is_however_the_view_is_turned() {
    let (map, middle) = rug();
    for degrees in [0.0, 45.0, 90.0, 135.0, 180.0, 270.0, 37.0] {
        let camera = camera(middle, degrees);
        for (cursor, mirrored) in [
            (vec2(100.0, 0.0), false),
            (vec2(-100.0, 0.0), true),
            (vec2(60.0, -80.0), false),
            (vec2(-60.0, 80.0), true),
            // Straight up and straight down count as right.
            (vec2(0.0, -100.0), false),
            (vec2(0.0, 100.0), false),
        ] {
            let mut view = alone(middle);
            view.me.shooting = Some(Angle::from_radians(camera.aim_angle(cursor)));
            let scene = build_scene(&view, &map, bundle(), &camera, HALF);
            let poses = scene
                .iter()
                .filter(|item| item.sprite == "toy_soldier.shoot");
            let shapes = Vec::from_iter(poses.map(|item| matches!(item.shape, Shape::Mirrored(_))));
            assert_eq!(shapes, [mirrored], "{cursor} at {degrees}");
        }
    }
}

#[test]
fn another_hero_wears_the_pose() {
    let (map, middle) = rug();
    let other = |shooting| OtherView {
        id: EntityId(2),
        class: ClassId("soldier".to_owned()),
        pos: middle + vec2(3.0, 0.0),
        hp: 0.5,
        shooting,
    };
    let shown = |shooting| {
        let view = ViewState {
            others: vec![other(shooting)],
            ..alone(middle)
        };
        figures(&view, &map, "toy_soldier")
    };
    // The others come first: the player is in front of them.
    let stand = shown(None);
    let [(_, Shape::Upright(foot)), me] = &stand[..] else {
        panic!("two soldiers expected: {stand:?}");
    };
    assert_eq!(
        shown(Some(WEST)),
        [
            figure("toy_soldier.shoot", Shape::Mirrored(*foot)),
            me.clone()
        ]
    );
    assert_eq!(
        shown(Some(EAST)),
        [
            figure("toy_soldier.shoot", Shape::Upright(*foot)),
            me.clone()
        ]
    );
}

/// Its usual picture looks the way it was drawn.
#[test]
fn a_hero_without_the_pose_is_never_mirrored() {
    let (map, middle) = rug();
    let view = |shooting| {
        let mut view = alone(middle);
        // No class of that name: its picture is called like it, and that one has no pose.
        view.me.class = ClassId("plush_king".to_owned());
        view.me.shooting = shooting;
        view
    };
    let stands = figures(&view(None), &map, "plush_king");
    assert!(matches!(&stands[..], [(name, Shape::Upright(_))] if name == "plush_king"));
    assert_eq!(figures(&view(Some(WEST)), &map, "plush_king"), stands);
}

#[test]
fn an_enemy_wears_its_pose() {
    let (map, middle) = rug();
    let camera = camera(middle, 0.0);
    for (pose, sprite) in [
        ("", "windup_mouse"),
        ("still", "windup_mouse.still"),
        // The content check has let nothing like that through.
        ("nope", "windup_mouse"),
    ] {
        let view = ViewState {
            enemies: vec![EnemyView {
                pose: pose.to_owned(),
                ..mouse(middle + vec2(3.0, 0.0))
            }],
            ..alone(middle)
        };
        let scene = build_scene(&view, &map, bundle(), &camera, HALF);
        assert_eq!(feet(&scene, sprite), [vec2(72.0, 10.0)], "{pose}");
    }
}

fn bag(pos: Vec2, items: Vec<Option<Item>>) -> Bag {
    Bag {
        id: BagId(1),
        pos,
        items,
        owner: Some(1),
        until: None,
        pending: Vec::new(),
    }
}

/// The keepsake has been taken, and the potion is still there.
#[test]
fn a_bag_changes_as_it_is_emptied() {
    let (map, middle) = rug();
    let camera = camera(middle, 0.0);
    let thing = |uid, def: &str| Item {
        uid,
        def: ItemDefId(def.to_owned()),
    };
    let sprite_of = |items: Vec<Option<Item>>| {
        let pos = middle + vec2(3.0, 0.0);
        let view = ViewState {
            loot: vec![bag(pos, items)],
            ..alone(middle)
        };
        let scene = build_scene(&view, &map, bundle(), &camera, HALF);
        let mut bags = scene
            .iter()
            .filter(|item| item.sprite.starts_with("loot_bag"));
        bags.next().map(|item| item.sprite.to_owned())
    };
    let (keepsake, potion) = (thing(1, "king_pillow"), thing(2, "pot_hp"));
    let full = vec![Some(keepsake), Some(potion.clone())];
    assert_eq!(sprite_of(full).as_deref(), Some("loot_bag_keepsake"));
    let left = sprite_of(vec![None, Some(potion)]);
    assert_eq!(left.as_deref(), Some("loot_bag_potion"));
}

#[test]
fn the_bag_on_the_rug_tells_what_is_in_it() {
    let (map, middle) = rug();
    let camera = camera(middle, 0.0);
    for (items, sprite) in [
        (&["tea", "musket_t2"][..], "loot_bag"),
        (&["armor_t4"], "loot_bag"),
        (&["tea"], "loot_bag"),
        (&["musket_t1", "pot_hp", "tea"], "loot_bag_potion"),
        (&["pot_wis"], "loot_bag_potion"),
        (&["armor_t4", "king_pillow", "tea"], "loot_bag_keepsake"),
        (&["pot_hp", "king_pillow"], "loot_bag_keepsake"),
        // Of a content that this client does not know yet.
        (&["nope"], "loot_bag"),
    ] {
        let items = items.iter().enumerate().map(|(i, def)| Item {
            uid: i as u64 + 1,
            def: ItemDefId((*def).to_owned()),
        });
        let view = ViewState {
            loot: vec![bag(
                middle + vec2(3.0, 0.0),
                // Something has been taken out already.
                std::iter::once(None).chain(items.map(Some)).collect(),
            )],
            ..alone(middle)
        };
        let scene = build_scene(&view, &map, bundle(), &camera, HALF);
        let bags = scene
            .iter()
            .filter(|item| item.sprite.starts_with("loot_bag"));
        let bags: Vec<_> = bags.map(|item| (item.sprite, item.layer)).collect();
        assert_eq!(bags, [(sprite, Layer::Standing)]);
        // It stands on its place like a prop.
        assert_eq!(feet(&scene, sprite), [vec2(72.0, 6.0)]);
    }
}

/// Each where it lies and with what is in it, whoever it is for.
#[test]
fn every_bag_is_drawn() {
    let (map, middle) = rug();
    let thing = |def: &str| {
        let def = ItemDefId(def.to_owned());
        vec![Some(Item { uid: 1, def })]
    };
    let common = Bag {
        id: BagId(2),
        owner: None,
        until: Some(900),
        ..bag(middle - vec2(4.0, 0.0), thing("pot_hp"))
    };
    let view = ViewState {
        loot: vec![bag(middle + vec2(3.0, 0.0), thing("tea")), common],
        ..alone(middle)
    };
    let scene = scene(&view, &map, 0.0, HALF);
    assert_eq!(feet(&scene, "loot_bag"), [vec2(72.0, 6.0)]);
    assert_eq!(feet(&scene, "loot_bag_potion"), [vec2(-96.0, 6.0)]);
}

#[test]
fn a_warning_stands_above_the_head_and_never_leaves_the_field() {
    let (map, middle) = rug();
    for half in FIELDS {
        let sign = |way: Vec2, degrees| {
            let view = ViewState {
                enemies: vec![EnemyView {
                    warning: Some(0.5),
                    ..mouse(middle + way)
                }],
                ..alone(middle)
            };
            let scene = scene(&view, &map, degrees, half);
            let [sign] = all(&scene, "telegraph")[..] else {
                panic!("one sign expected");
            };
            assert_not_covered(&sign, half.into());
            let enemy = camera(middle, degrees).to_view(middle + way);
            (placed(&sign).0, enemy)
        };
        let (at, enemy) = sign(vec2(2.0, -1.0), 37.0);
        assert_eq!(at.x, enemy.x);
        // The mouse is 42 points high and stands 10 below its point, the sign is 28 high.
        assert!((at.y - (enemy.y - 32.0 - 14.0)).abs() <= 2.0);
        // With its head at the upper edge.
        let (at, enemy) = sign(vec2(1.0, 1.5 - half.y / 24.0), 0.0);
        assert!((enemy.y - 46.0..enemy.y).contains(&at.y), "{at}, {enemy}");
        assert!(at.y < 20.0 - half.y, "{at} is not at the edge of {half}");
    }
}

/// Wherever it is, and whatever the window and the columns are.
fn arrows_lead_to_the_boss(sight: Sight) {
    let (map, middle) = rug();
    let with = |boss: EnemyView| ViewState {
        enemies: vec![boss],
        ..alone(middle)
    };
    let ways = fields().flat_map(|field| {
        let angles = ODD_ANGLES.into_iter();
        angles.flat_map(move |degrees| (0..24).map(move |step| (field, degrees, step)))
    });
    for (field, degrees, step) in ways {
        let way = Vec2::from_angle(step as f32 * 0.27) * 22.0;
        let boss = mouse(middle + way);
        let camera = camera_of(sight, middle, degrees);
        let on_screen = (camera.to_view(boss.pos) - camera.player).normalize();
        let view = with(boss.clone());
        let shown = build_scene(&view, &map, bundle(), &camera, field);
        let [arrow] = all(&shown, "arrow")[..] else {
            panic!("one arrow expected towards {way}");
        };
        assert_eq!(all(&shown, "telegraph"), []);
        assert_not_covered(&arrow, field);
        // It lies between the player and the boss, points there and is close to an edge.
        let (at, size) = placed(&arrow);
        let from_player = (at - camera.player).normalize();
        assert!(from_player.distance(on_screen) < 1e-3, "{at} to {way}");
        let Shape::Quad([left, right, _, below]) = arrow.shape else {
            panic!("{arrow:?}");
        };
        let up = (left - below).normalize();
        assert!(up.distance(on_screen) < 1e-3);
        assert!((right - left).perp_dot(below - left) > 0.0, "mirrored");
        // That of the field or that of a column, from the side or from below.
        let beside = free(at - vec2(0.0, 20.0), field) - at.x.abs();
        let mut gap = beside.min(field.half.y - at.y.abs());
        if at.x.abs() > field.half.x - 130.0 {
            gap = gap.min(at.y - below_column(at, field));
        }
        assert!(
            gap < 30.0,
            "{at} is {gap} points from the edge of {field:?}"
        );

        // An attack is on its way: larger, and with the same sign as above the head.
        let view = with(EnemyView {
            warning: Some(0.5),
            ..boss
        });
        let shown = build_scene(&view, &map, bundle(), &camera, field);
        let ([arrow], [sign]) = (&all(&shown, "arrow")[..], &all(&shown, "telegraph")[..]) else {
            panic!("an arrow and a sign expected towards {way}");
        };
        assert_not_covered(arrow, field);
        assert_not_covered(sign, field);
        let (large, sign) = (placed(arrow), placed(sign));
        assert!(large.1.x > size.x * 1.2);
        let apart = large.0.distance(sign.0);
        assert!((20.0..50.0).contains(&apart), "{apart} points apart");
    }
}

#[test]
fn offscreen_boss_has_an_arrow() {
    let (map, middle) = rug();
    let with = |boss: EnemyView| ViewState {
        enemies: vec![boss],
        ..alone(middle)
    };
    // In sight, it needs none.
    for way in [
        vec2(3.0, 0.0),
        vec2(0.0, -6.0),
        vec2(-12.0, 3.0),
        vec2(9.0, 6.5),
    ] {
        let view = with(mouse(middle + way));
        for half in FIELDS {
            assert_eq!(all(&scene(&view, &map, 0.0, half), "arrow"), [], "{way}");
        }
    }
    arrows_lead_to_the_boss(Sight::Centered);
}

/// One of those that a boss has summoned, in the middle of a warning.
fn lump(pos: Vec2) -> EnemyView {
    EnemyView {
        kind: EnemyDefId("cotton_lump".to_owned()),
        boss: false,
        warning: Some(0.5),
        ..mouse(pos)
    }
}

/// Regression guard: whoever had it behind the back was hit without having been told. The arrow
/// stays that of the boss.
#[test]
fn others_warn_from_beyond_the_edge_with_the_sign_alone() {
    let (map, middle) = rug();
    let with = |enemy: EnemyView| ViewState {
        enemies: vec![enemy],
        ..alone(middle)
    };
    let in_sight = with(lump(middle + vec2(3.0, 0.0)));
    let in_sight = all(&scene(&in_sight, &map, 0.0, HALF), "telegraph")[0].tint;
    for sight in [Sight::Centered, Sight::Ahead] {
        for field in fields() {
            for (degrees, step) in ODD_ANGLES
                .into_iter()
                .flat_map(|d| (0..24).map(move |s| (d, s)))
            {
                let enemy = lump(middle + Vec2::from_angle(step as f32 * 0.27) * 22.0);
                let camera = camera_of(sight, middle, degrees);
                let on_screen = (camera.to_view(enemy.pos) - camera.player).normalize();
                let view = with(enemy.clone());
                let shown = build_scene(&view, &map, bundle(), &camera, field);
                assert_eq!(all(&shown, "arrow"), []);
                let [sign] = all(&shown, "telegraph")[..] else {
                    panic!("one sign expected towards {on_screen}");
                };
                assert_not_covered(&sign, field);
                assert_eq!(sign.tint, in_sight);
                // On the way there, and close to an edge: of the field or of a column.
                let (at, size) = placed(&sign);
                assert_eq!(size, vec2(28.0, 28.0));
                let from_player = (at - camera.player).normalize();
                assert!(from_player.distance(on_screen) < 1e-3, "{at}");
                let beside = free(at - vec2(0.0, 20.0), field) - at.x.abs();
                let mut gap = beside.min(field.half.y - at.y.abs());
                if at.x.abs() > field.half.x - 130.0 {
                    gap = gap.min(at.y - below_column(at, field));
                }
                assert!(
                    gap < 20.0,
                    "{at} is {gap} points from the edge of {field:?}"
                );

                // Too far away to hurt, it is no news.
                let view = with(EnemyView {
                    reaches: false,
                    ..enemy
                });
                let shown = build_scene(&view, &map, bundle(), &camera, field);
                assert_eq!(all(&shown, "telegraph"), []);
            }
        }
    }
    // Above a head that the player sees, it is always there.
    let view = with(EnemyView {
        reaches: false,
        ..lump(middle + vec2(3.0, 0.0))
    });
    assert_eq!(all(&scene(&view, &map, 0.0, HALF), "telegraph").len(), 1);
}

/// Several who are in the same direction say the same.
#[test]
fn signs_at_the_edge_do_not_cover_each_other() {
    let (map, middle) = rug();
    let boss = |warning| EnemyView {
        warning,
        ..mouse(middle + vec2(20.0, 1.0))
    };
    let signs = |enemies: Vec<EnemyView>| {
        let view = ViewState {
            enemies,
            ..alone(middle)
        };
        let scene = scene(&view, &map, 0.0, HALF);
        let place = |sprite| all(&scene, sprite).iter().map(placed).collect::<Vec<_>>();
        (place("arrow"), place("telegraph"))
    };
    let at = |x, y| lump(middle + vec2(x, y));
    let (_, one) = signs(vec![at(20.0, 0.0)]);
    let (_, same) = signs(vec![at(20.0, 0.0), at(17.0, 0.5), at(21.0, -1.0)]);
    assert_eq!((one.len(), &same), (1, &one));
    let (_, apart) = signs(vec![at(20.0, 0.0), at(0.0, 20.0), at(-20.0, 0.0)]);
    assert_eq!(apart.len(), 3);

    // The arrow to the boss would cover it, so it stands before that one, as the sign of the boss does.
    let (arrow, before) = signs(vec![boss(None), at(20.0, 0.0)]);
    let ([(arrow, size)], [(sign, _)]) = (&arrow[..], &before[..]) else {
        panic!("an arrow and a sign expected: {arrow:?}, {before:?}");
    };
    assert!(arrow.distance(*sign) >= 14.0 + size.max_element() / 2.0);
    assert!(arrow.distance(*sign) < 50.0 && sign.x < arrow.x, "{sign}");
    for field in fields() {
        for step in 0..24 {
            let way = Vec2::from_angle(step as f32 * 0.27);
            let view = ViewState {
                enemies: vec![
                    mouse(middle + way * 22.0),
                    lump(middle + way * 20.0 + way.perp()),
                ],
                ..alone(middle)
            };
            let shown = scene(&view, &map, 0.0, field);
            let ([arrow], [sign]) = (&all(&shown, "arrow")[..], &all(&shown, "telegraph")[..])
            else {
                panic!("an arrow and a sign expected towards {way}");
            };
            assert_not_covered(sign, field);
            let apart = placed(arrow).0.distance(placed(sign).0);
            assert!(apart > 26.0, "{apart} points apart on {field:?}");
        }
    }
    // And when the boss warns as well, one of them is enough.
    let (_, alone) = signs(vec![boss(Some(0.5))]);
    let (_, both) = signs(vec![boss(Some(0.5)), at(20.0, 0.0)]);
    assert_eq!((alone.len(), &both), (1, &alone));
    let (_, both) = signs(vec![boss(Some(0.5)), at(-20.0, 0.0)]);
    assert_eq!(both.len(), 2);
}

/// The places and the colours of all signs of `enemies`, who are in ascending order of ids.
fn signs(enemies: &[&EnemyView], field: Field) -> Vec<((Vec2, Vec2), [u8; 4])> {
    let (map, middle) = rug();
    let view = ViewState {
        enemies: enemies.iter().copied().cloned().collect(),
        ..alone(middle)
    };
    let shown = scene(&view, &map, 0.0, field);
    let signs = all(&shown, "telegraph");
    signs.iter().map(|sign| (placed(sign), sign.tint)).collect()
}

/// Regression guard: if the one beyond the edge had the lower id, the two signs lay on each other.
#[test]
fn a_sign_at_the_edge_gives_way_to_one_above_a_head() {
    let (_, middle) = rug();
    let (seen, beyond) = (
        lump(middle + vec2(0.5, -7.0)),
        lump(middle + vec2(0.0, -12.0)),
    );
    for field in fields() {
        let above = signs(&[&seen], field);
        assert_eq!(above.len(), 1);
        assert_ne!(signs(&[&beyond], field), above);
        assert_eq!(signs(&[&seen, &beyond], field), above);
        assert_eq!(signs(&[&beyond, &seen], field), above);
    }
    // Where there is room for both, both are there.
    let aside = lump(middle + vec2(4.0, -7.0));
    assert_eq!(signs(&[&aside, &beyond], HALF.into()).len(), 2);
    assert_eq!(signs(&[&beyond, &aside], HALF.into()).len(), 2);
}

#[test]
fn of_signs_in_one_place_at_the_edge_the_furthest_into_its_wind_up_stays() {
    let (_, middle) = rug();
    let lump = |pos, progress| EnemyView {
        warning: Some(progress),
        ..lump(middle + pos)
    };
    let (here, there) = (vec2(20.0, 0.0), vec2(17.0, 0.5));
    for (further, other) in [(here, there), (there, here)] {
        let (further, other) = (lump(further, 0.8), lump(other, 0.3));
        let brighter = signs(&[&further], HALF.into());
        assert_eq!(brighter.len(), 1);
        assert_eq!(signs(&[&further, &other], HALF.into()), brighter);
        assert_eq!(signs(&[&other, &further], HALF.into()), brighter);
    }
    // Of two alike, always the same one, or it would flicker.
    let (first, second) = (lump(here, 0.5), lump(there, 0.5));
    for [one, other] in [[&first, &second], [&second, &first]] {
        assert_eq!(
            signs(&[one, other], HALF.into()),
            signs(&[one], HALF.into())
        );
    }
}

#[test]
fn the_arrow_points_from_the_player() {
    arrows_lead_to_the_boss(Sight::Ahead);
    // Straight to the side it is as high as the player, not as the middle of the screen.
    let (map, middle) = rug();
    let view = ViewState {
        enemies: vec![mouse(middle + vec2(20.0, 0.0))],
        ..alone(middle)
    };
    let camera = camera_of(Sight::Ahead, middle, 0.0);
    let scene = build_scene(&view, &map, bundle(), &camera, HALF);
    let [arrow] = all(&scene, "arrow")[..] else {
        panic!("one arrow expected");
    };
    let (at, _) = placed(&arrow);
    assert!((at.y - 60.0).abs() < 1e-3 && at.x > 280.0, "{at}");
}

/// Under a column of the app, it is as good as gone. Each window has them somewhere else.
///
/// Regression guard: all of them counted as 180 points high, so an arrow lay on a boss that was in
/// plain sight below a shorter one.
#[test]
fn a_boss_under_a_column_has_an_arrow() {
    let (map, middle) = rug();
    let arrows = |on_screen: Vec2, field: Field| {
        let view = ViewState {
            enemies: vec![mouse(middle + on_screen / 24.0)],
            ..alone(middle)
        };
        all(&scene(&view, &map, 0.0, field), "arrow").len()
    };
    for field in fields() {
        for (side, height) in [-1.0, 1.0].into_iter().zip(field.columns) {
            let (half, inner) = (field.half, field.half.x - 130.0);
            // The middle of the mouse is 11 points above its point.
            let at =
                |x: f32, from_top: f32| arrows(vec2(x * side, from_top + 11.0 - half.y), field);
            assert_eq!(at(inner - 10.0, 40.0), 0, "{field:?}");
            assert_eq!(at(inner + 10.0, height + 10.0), 0, "{field:?}");
            assert_eq!(at(half.x - 10.0, 2.0 * half.y - 30.0), 0, "{field:?}");
            if height > 0.0 {
                assert_eq!(at(inner + 10.0, height - 10.0), 1, "{field:?}");
                assert_eq!(at(inner + 10.0, 10.0), 1, "{field:?}");
            }
        }
    }
}

#[test]
fn the_mark_shows_where_the_boss_appears() {
    let (mut map, middle) = rug();
    map.decals = Picture::sorted([(middle, "rug")]);
    let boss_at = middle + vec2(2.0, 1.0);
    let phase = ArenaPhase::Countdown {
        round: 1,
        boss_at,
        until: 400,
    };
    let shown = |tick: f64, phase, center: Vec2, degrees| {
        let view = ViewState {
            tick,
            phase,
            ..alone(center)
        };
        let scene = build_scene(&view, &map, bundle(), &camera(center, degrees), HALF);
        // It is part of the drawing below, so the order counts.
        let order = scene.iter().map(|item| item.sprite.to_owned());
        let marks = all(&scene, "boss_mark")
            .iter()
            .map(placed)
            .collect::<Vec<_>>();
        let digits = scene
            .iter()
            .filter(|item| item.sprite.starts_with("digit_"));
        let digits = digits.map(|item| (item.sprite.to_owned(), placed(item).0));
        (order.collect::<Vec<_>>(), marks, digits.collect::<Vec<_>>())
    };
    for degrees in ODD_ANGLES {
        for (tick, left) in [(100.0, "digit_5"), (161.0, "digit_4"), (399.5, "digit_1")] {
            let (order, marks, digits) = shown(tick, phase, middle, degrees);
            let there = camera(middle, degrees).to_view(boss_at);
            let [(at, size)] = marks[..] else {
                panic!("one mark expected on {tick}");
            };
            assert!(at.abs_diff_eq(there, 1e-2) && size.abs_diff_eq(vec2(72.0, 72.0), 1e-2));
            let place = |name: &str| order.iter().position(|sprite| sprite == name).unwrap();
            assert!(place("rug") < place("boss_mark"));
            assert!(place("boss_mark") < place("shadow"));
            let [(digit, at)] = &digits[..] else {
                panic!("one digit expected on {tick}");
            };
            assert_eq!(digit, left);
            assert!(at.distance(there) < 60.0, "the digit is not at the mark");
        }
    }
    // The boss is there, and so is the news of it a little later.
    let fight = ArenaPhase::Fight {
        round: 1,
        boss: sim::EntityId(900),
    };
    for (tick, phase) in [(400.0, phase), (410.0, phase), (420.0, fight)] {
        let (order, marks, digits) = shown(tick, phase, middle, 0.0);
        assert_eq!((marks, digits), (vec![], vec![]));
        assert!(!order.contains(&"arrow".to_owned()));
    }
    // Too far away to be seen, an arrow leads there.
    let (order, _, digits) = shown(100.0, phase, middle + vec2(16.0, 0.0), 0.0);
    assert!(order.contains(&"arrow".to_owned()));
    let [(_, at)] = &digits[..] else {
        panic!("one digit expected");
    };
    assert!(at.x < -200.0 && at.x > -320.0, "{at}");
}

#[test]
fn numbers_begin_above_the_head() {
    let (map, middle) = rug();
    let boss = middle + vec2(3.0, 0.0);
    let number = |text: &str, enemy: Option<&str>, pos| NumberView {
        text: text.to_owned(),
        enemy: enemy.map(|kind| EnemyDefId(kind.to_owned())),
        pos,
        age: 0.0,
    };
    let view = ViewState {
        enemies: vec![EnemyView {
            warning: Some(0.5),
            ..mouse(boss)
        }],
        numbers: vec![
            number("210", Some("windup_mouse"), boss),
            number("45", None, middle),
        ],
        ..alone(middle)
    };
    let scene = build_scene(&view, &map, bundle(), &camera(middle, 0.0), HALF);
    let top = |sprite: &str| {
        let (at, size) = placed(&all(&scene, sprite)[0]);
        at.y - size.y / 2.0
    };
    for digit in ["digit_2", "digit_1", "digit_0"] {
        assert!(feet(&scene, digit)[0].y <= top("windup_mouse"));
        // And beside the sign, which must not be covered.
        let gap = feet(&scene, digit)[0].x - feet(&scene, "telegraph")[0].x;
        assert!(gap.abs() >= 14.0 + 3.5, "{digit} covers the sign");
    }
    for digit in ["digit_4", "digit_5"] {
        assert!(feet(&scene, digit)[0].y <= top("toy_soldier"));
    }
    // What hurts the player has another colour than what it deals.
    let tint = |sprite| all(&scene, sprite)[0].tint;
    assert_ne!(tint("digit_4"), tint("digit_2"));
    // They are on top of everything but bullets.
    let overlay = scene.iter().filter(|item| item.layer == Layer::Overlay);
    let last: Vec<&str> = overlay.rev().take(5).map(|item| item.sprite).collect();
    assert!(
        last.iter().all(|name| name.starts_with("digit_")),
        "{last:?}"
    );
    assert!(!quads(&scene, Layer::Overlay).is_empty());

    // Two blows in a row can both be read.
    let after = |age| NumberView {
        age,
        ..number("7", Some("windup_mouse"), boss)
    };
    let view = ViewState {
        numbers: vec![after(client::BLOW as f32), after(0.0)],
        ..view
    };
    let scene = build_scene(&view, &map, bundle(), &camera(middle, 0.0), HALF);
    let [first, second] = feet(&scene, "digit_7")[..] else {
        panic!("two digits expected");
    };
    assert!(second.y - first.y >= 8.9, "{first} covers {second}");
}

#[test]
fn numbers_rise_up_to_the_edge_of_the_field_at_most() {
    let (map, middle) = rug();
    for half in FIELDS {
        // The head of the boss is right at the edge.
        let boss = middle + vec2(0.0, (32.0 - half.y) / 24.0);
        for age in [0.0, 0.4, 0.8] {
            let view = ViewState {
                numbers: vec![NumberView {
                    text: "7".to_owned(),
                    enemy: Some(EnemyDefId("windup_mouse".to_owned())),
                    pos: boss,
                    age,
                }],
                ..alone(middle)
            };
            let scene = scene(&view, &map, 0.0, half);
            let [digit] = feet(&scene, "digit_7")[..] else {
                panic!("one digit expected");
            };
            let from_edge = digit.y - 9.0 + half.y;
            let expected = 24.0 - 30.0 * age;
            assert!((from_edge - expected).abs() < 1e-2, "{from_edge} on {half}");
        }
    }
}

/// The dash of the boss ends where the player stands.
#[test]
fn the_player_is_not_lost_behind_a_boss_in_the_same_place() {
    let (map, middle) = rug();
    let view = ViewState {
        enemies: vec![mouse(middle)],
        ..alone(middle)
    };
    for degrees in ODD_ANGLES {
        let scene = build_scene(&view, &map, bundle(), &camera(middle, degrees), HALF);
        let place = |name: &str| scene.iter().position(|item| item.sprite == name).unwrap();
        assert!(place("windup_mouse") < place("toy_soldier"));
        // Nor are its health and mana, even if the boss is a little nearer.
        let nearer = ViewState {
            enemies: vec![mouse(camera(middle, degrees).to_world(vec2(0.0, 7.0)))],
            ..view.clone()
        };
        let scene = build_scene(&nearer, &map, bundle(), &camera(middle, degrees), HALF);
        let bars = all(&scene, "white");
        let widths: Vec<f32> = bars.iter().map(|bar| placed(bar).1.x.round()).collect();
        let [of_boss, _, of_health, _, of_mana, _] = widths[..] else {
            panic!("three bars expected, each with its back: {widths:?}");
        };
        assert_eq!([of_boss, of_health, of_mana], [48.0, 28.0, 28.0]);
    }
}

#[test]
fn bars_follow_the_setting() {
    let (map, middle) = rug();
    let view = ViewState {
        enemies: vec![mouse(middle + vec2(3.0, 0.0))],
        others: vec![OtherView {
            id: EntityId(2),
            class: ClassId("soldier".to_owned()),
            pos: middle + vec2(-3.0, 0.0),
            hp: 0.5,
            shooting: None,
        }],
        ..alone(middle)
    };
    let of_the_player = |item: &DrawItem| match item.shape {
        Shape::Level { at, .. } => at == Vec2::ZERO,
        _ => false,
    };
    let [both, health, hidden] = [Bars::HealthAndMana, Bars::Health, Bars::Hidden].map(|bars| {
        let field = Field {
            bars,
            ..HALF.into()
        };
        let scene = scene(&view, &map, 0.0, field);
        scene
            .into_iter()
            .partition::<Vec<DrawItem>, _>(of_the_player)
    });
    // Each has its back.
    assert_eq!(both.0.len(), 4);
    // The one that is left stays where it was.
    assert_eq!(health.0, both.0[..2]);
    assert_eq!(hidden.0, []);
    // Nothing else changes, and there is something else: the enemy and the other player.
    assert_eq!(all(&both.1, "white").len(), 4);
    assert_eq!(health.1, both.1);
    assert_eq!(hidden.1, both.1);
}
