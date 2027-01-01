//! What tells the player how the fight stands: numbers, the mark and the portrait of the boss.

mod common;

use std::collections::BTreeSet;

use bot::{Brain, DodgeBrain};
use client::{EnemyView, NumberView, OtherView, Screen, Sight, ViewState};
use common::{HALF, ODD_ANGLES, alone, bundle, camera, camera_of, feet, map, mouse, quads};
use glam::{Vec2, uvec2, vec2};
use render::{Bars, DrawItem, Field, Layer, Shape, build_scene};
use sim::EntityId;
use sim::arena::ArenaPhase;
use sim::character::{Character, Item};
use sim::defs::{Action, ClassId, EnemyDefId, ItemDefId};
use sim::loot::{Bag, BagId};
use sim::map::Map;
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

/// `at` is the middle of something upright of `size`.
fn assert_whole((at, size): (Vec2, Vec2), field: Field) {
    let reach = at.abs() + size / 2.0;
    // Where it only touches a column, the last digit may say otherwise.
    let free = free(at - vec2(0.0, size.y / 2.0 - 1e-3), field) + 1e-3;
    assert!(reach.x <= free, "{size} at {at} on {field:?}");
    let half = field.half.y + 1e-3;
    assert!(reach.y <= half, "{size} at {at} on {field:?}");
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

/// In the middle of preparing an attack.
fn warned(enemy: EnemyView) -> EnemyView {
    EnemyView {
        warning: true,
        ..enemy
    }
}

/// One of those that a boss has summoned.
fn lump(pos: Vec2) -> EnemyView {
    EnemyView {
        kind: EnemyDefId("cotton_lump".to_owned()),
        boss: false,
        ..mouse(pos)
    }
}

/// The view can be turned in eight steps, and is at any angle on the way.
fn turns() -> impl Iterator<Item = f32> {
    let steps = (0..8).map(|step| step as f32 * 45.0);
    steps.chain(ODD_ANGLES)
}

const WOOD: [u8; 3] = [0x8a, 0x5a, 0x34];
const RED: [u8; 3] = [0xe2, 0x3a, 0x30];
const GROUND: [u8; 3] = [0x1b, 0x0f, 0x11];

/// The square that leads to a boss.
struct Portrait<'a> {
    at: Vec2,
    side: f32,
    frame: [u8; 3],
    figure: &'a str,
    alpha: u8,
}

/// The only one of `scene`. Checks what is the same for all of them.
fn portrait<'a>(scene: &[DrawItem<'a>]) -> Option<Portrait<'a>> {
    let colour = |item: &DrawItem| [item.tint[0], item.tint[1], item.tint[2]];
    let parts = |colours: &[[u8; 3]]| -> Vec<DrawItem<'a>> {
        let parts = all(scene, "white").into_iter();
        parts
            .filter(|part| colours.contains(&colour(part)))
            .collect()
    };
    let frame = parts(&[WOOD, RED]);
    let grounds = parts(&[GROUND]);
    let [ground] = grounds[..] else {
        assert!(grounds.is_empty() && frame.is_empty(), "{grounds:?}");
        return None;
    };
    let (at, inner) = placed(&ground);
    let side = inner.x + 4.0;

    // The frame is 2 points wide, and nothing of it is under the ground, or it would shine through.
    let (mut low, mut high, mut area) = (at, at, inner.element_product());
    for part in &frame {
        let (middle, size) = placed(part);
        low = low.min(middle - size / 2.0);
        high = high.max(middle + size / 2.0);
        area += size.element_product();
    }
    assert!(low.abs_diff_eq(at - side / 2.0, 1e-3), "{frame:?}");
    assert!(high.abs_diff_eq(at + side / 2.0, 1e-3), "{frame:?}");
    assert!((area - side * side).abs() < 1e-1, "{frame:?}");
    assert!(frame.iter().all(|part| colour(part) == colour(&frame[0])));

    // The figure is whole, in the middle of the ground and above it.
    let after = scene.iter().skip_while(|item| **item != ground).skip(1);
    let figure = after.copied().find(|item| item.sprite != "white").unwrap();
    let (middle, size) = placed(&figure);
    let usual = bundle().sprites[figure.sprite].size();
    let expected = usual * (side - 12.0) / usual.max_element();
    assert!(middle.abs_diff_eq(at, 1e-3), "{figure:?} on {at}");
    assert!(size.abs_diff_eq(expected, 1e-3), "{figure:?}");

    let alpha = ground.tint[3];
    for part in frame.iter().chain([&ground, &figure]) {
        assert!(matches!(part.shape, Shape::Level { .. }), "{part:?}");
        assert_eq!((part.layer, part.sort), (Layer::Overlay, f32::MAX));
        assert_eq!(part.tint[3], alpha, "{part:?}");
    }
    assert_eq!(colour(&figure), [255; 3]);
    Some(Portrait {
        at,
        side,
        frame: colour(&frame[0]),
        figure: figure.sprite,
        alpha,
    })
}

/// Neither above a head nor at the edge, whoever it is.
#[test]
fn no_sign_and_no_arrow_tell_of_an_attack() {
    let (map, middle) = rug();
    let around = [vec2(3.0, 0.0), vec2(0.0, -6.0), vec2(20.0, 1.0)];
    for way in around {
        for (enemy, seen) in [
            (mouse(middle + way), way.x < 20.0),
            // Those at the edge say nothing either.
            (lump(middle + way), true),
        ] {
            let [calm, warning] = [enemy.clone(), warned(enemy)].map(|enemy| ViewState {
                enemies: vec![enemy],
                ..alone(middle)
            });
            let [calm, warning] = [&calm, &warning].map(|view| scene(view, &map, 0.0, HALF));
            for sign in ["telegraph", "arrow"] {
                assert_eq!(all(&warning, sign), [], "{way}");
                assert_eq!(all(&calm, sign), [], "{way}");
            }
            if seen {
                assert_eq!(warning, calm, "{way}");
                assert!(portrait(&calm).is_none(), "{way}");
            }
        }
    }
}

/// Wherever it is, and whatever the window, the columns, the sight and the angle of the view are.
#[test]
fn a_portrait_leads_to_a_boss_off_the_screen() {
    let (map, middle) = rug();
    for (field, sight) in fields().flat_map(|f| [(f, Sight::Ahead), (f, Sight::Centered)]) {
        for (degrees, step) in turns().flat_map(|d| (0..24).map(move |step| (d, step))) {
            let way = Vec2::from_angle(step as f32 * 0.27) * 22.0;
            let boss = mouse(middle + way);
            let camera = camera_of(sight, middle, degrees);
            let on_screen = (camera.to_view(boss.pos) - camera.player).normalize();
            for (boss, frame, side) in [(boss.clone(), WOOD, 40.0), (warned(boss), RED, 46.0)] {
                let view = ViewState {
                    enemies: vec![boss],
                    ..alone(middle)
                };
                let shown = build_scene(&view, &map, bundle(), &camera, field);
                let Some(square) = portrait(&shown) else {
                    panic!("no portrait towards {way}");
                };
                assert_eq!(square.figure, "windup_mouse");
                assert_eq!(square.frame, frame);
                assert!((square.side - side).abs() < 1e-3, "{}", square.side);
                let at = square.at;
                assert_whole((at, Vec2::splat(square.side)), field);
                // It is on the line from the player to the boss.
                let from_player = (at - camera.player).normalize();
                assert!(from_player.distance(on_screen) < 1e-3, "{at} to {way}");
                // And 3 points from an edge: of the field or of a column, from the side or from below.
                let reach = side / 2.0 + 3.0;
                let beside = free(at - vec2(0.0, reach - 1e-3), field) - at.x.abs();
                let mut gap = beside.min(field.half.y - at.y.abs());
                if at.x.abs() + reach > field.half.x - 130.0 + 1e-3 {
                    gap = gap.min(at.y - below_column(at, field));
                }
                assert!(
                    (gap - reach).abs() < 1e-2,
                    "{at} is {gap} points from the edge of {field:?}"
                );
            }
        }
    }
}

/// The tick alone decides. With a rhythm of its own for an attack, the brightness would jump whenever one
/// begins or ends, and that adds up to more than three flashes a second.
#[test]
fn a_portrait_blinks_in_the_same_rhythm_before_an_attack() {
    let (map, middle) = rug();
    let alpha = |tick: f64, boss: EnemyView| {
        let view = ViewState {
            tick,
            enemies: vec![boss],
            ..alone(middle)
        };
        portrait(&scene(&view, &map, 0.0, HALF)).unwrap().alpha
    };
    let boss = mouse(middle + vec2(20.0, 1.0));
    for (tick, expected) in [
        (0.0, 255),
        (12.0, 172),
        (24.0, 89),
        (36.0, 172),
        (48.0, 255),
        (4824.0, 89),
    ] {
        assert_eq!(alpha(tick, boss.clone()), expected, "on tick {tick}");
    }
    for tick in (0..96).map(f64::from) {
        let calm = alpha(tick, boss.clone());
        assert_eq!(alpha(tick, warned(boss.clone())), calm, "on tick {tick}");
    }
}

/// As on the field at that moment.
#[test]
fn a_portrait_has_the_pose_of_the_boss() {
    let (map, middle) = rug();
    let shown = |kind: &str, pose: &str| {
        let view = ViewState {
            enemies: vec![EnemyView {
                kind: EnemyDefId(kind.to_owned()),
                pose: pose.to_owned(),
                ..mouse(middle + vec2(20.0, 1.0))
            }],
            ..alone(middle)
        };
        let square = portrait(&scene(&view, &map, 0.0, HALF)).unwrap();
        square.figure.to_owned()
    };
    assert_eq!(shown("windup_mouse", ""), "windup_mouse");
    assert_eq!(shown("windup_mouse", "still"), "windup_mouse.still");
    assert_eq!(shown("jack_box", "box"), "jack_box.box");
    assert_eq!(shown("jack_box", "out"), "jack_box.out");
    assert_eq!(shown("plush_king", ""), "plush_king");
}

/// However small a pose is on the field. A portrait shows the whole picture, so that may have no more
/// room around the figure than it needs: cut it off above, and as much on the left as on the right.
/// Then the figure stands on the field as before.
#[test]
fn every_pose_of_a_boss_fills_its_portrait() {
    let content = &bundle().content;
    let mut seen = 0;
    for boss in &content.rules.arena.rounds {
        let def = &content.enemies[boss];
        let actions = def.phases.iter().flat_map(|phase| &phase.actions);
        let poses = actions.filter_map(|action| match action {
            Action::Pose(pose) if !pose.is_empty() => Some(format!("{}.{pose}", def.sprite)),
            _ => None,
        });
        let names: BTreeSet<String> = poses.chain([def.sprite.clone()]).collect();
        for name in names {
            let density = bundle().sprites[&name].density;
            if density == 1 {
                // Nobody sees the stub.
                continue;
            }
            let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../data/sprites");
            let picture = image::open(format!("{data}/{name}@{density}x.png")).unwrap();
            let picture = picture.to_rgba8();
            let whole = vec2(picture.width() as f32, picture.height() as f32);
            let (mut low, mut high) = (whole, Vec2::ZERO);
            for (x, y, colour) in picture.enumerate_pixels() {
                if colour[3] > 0 {
                    let corner = vec2(x as f32, y as f32);
                    (low, high) = (low.min(corner), high.max(corner + 1.0));
                }
            }
            // In points of a square that leaves 28 for the figure.
            let scale = 28.0 / whole.max_element();
            let figure = (high - low) * scale;
            assert!(figure.max_element() > 26.0, "{name}: {figure}");
            let off = ((low + high) / 2.0 - whole / 2.0) * scale;
            assert!(off.length() < 1.0, "{name} is {off} beside the middle");
            seen += 1;
        }
    }
    assert!(seen >= 5, "{seen}");
}

/// There is never more than one.
#[test]
fn the_portrait_is_that_of_the_nearest_boss() {
    let (map, middle) = rug();
    let boss = |id, kind: &str, way: Vec2| EnemyView {
        id: EntityId(id),
        kind: EnemyDefId(kind.to_owned()),
        ..mouse(middle + way)
    };
    let shown = |enemies: &[&EnemyView], phase| {
        let view = ViewState {
            enemies: enemies.iter().copied().cloned().collect(),
            phase,
            ..alone(middle)
        };
        let scene = scene(&view, &map, 0.0, HALF);
        let digits = scene.iter().any(|item| item.sprite.starts_with("digit_"));
        let square = portrait(&scene);
        let square = square.map(|s| (s.figure.to_owned(), s.at.x.signum(), s.frame));
        (square, digits)
    };
    // Whatever their order is.
    let of_two = |one: &EnemyView, other: &EnemyView| {
        let [(square, _), (again, _)] =
            [[one, other], [other, one]].map(|both| shown(&both, ArenaPhase::Empty));
        assert_eq!(square, again);
        square
    };
    let near = boss(901, "windup_mouse", vec2(-20.0, 0.0));
    let far = boss(900, "plush_king", vec2(24.0, 0.0));
    let to_the_near = |frame| Some(("windup_mouse".to_owned(), -1.0, frame));
    assert_eq!(of_two(&near, &far), to_the_near(WOOD));
    assert_eq!(of_two(&warned(near.clone()), &far), to_the_near(RED));
    assert_eq!(of_two(&near, &warned(far.clone())), to_the_near(WOOD));
    // Once the nearest is in sight, nothing leads to the other one.
    let seen = boss(901, "windup_mouse", vec2(-3.0, 0.0));
    assert_eq!(of_two(&seen, &far), None);
    // Whoever is no boss does not count.
    let helper = lump(middle + vec2(-3.0, 0.0));
    assert_eq!(of_two(&helper, &near), to_the_near(WOOD));
    // Of two alike it is the one with the lower id, or it would flicker.
    for (id, figure) in [(899, "plush_king"), (902, "windup_mouse")] {
        let other = boss(id, "plush_king", vec2(20.0, 0.0));
        let (square, ..) = of_two(&near, &other).unwrap();
        assert_eq!(square, figure);
    }

    // One that is there comes before the mark of the next one, which says nothing at the edge then.
    let to_come = ArenaPhase::Countdown {
        round: 3,
        boss_at: middle + vec2(20.0, 0.0),
        until: 300,
    };
    let (square, digits) = shown(&[&near], to_come);
    assert_eq!((square, digits), (to_the_near(WOOD), false));
    assert_eq!(shown(&[&seen], to_come), (None, false));
    let (square, digits) = shown(&[&helper], to_come);
    let king = ("plush_king".to_owned(), 1.0, WOOD);
    assert_eq!((square, digits), (Some(king), true));
}

/// The whole figure counts, not where the boss stands: nothing leads to one that is half there, and
/// no portrait covers it.
#[test]
fn a_boss_is_in_sight_until_all_of_it_is_gone() {
    let (map, middle) = rug();
    for (kind, size) in [
        ("windup_mouse", vec2(45.0, 42.0)),
        ("plush_king", vec2(63.0, 64.0)),
    ] {
        for half in FIELDS {
            // Where it stands when its figure only touches an edge. The figure ends 10 points below.
            let top = -half.y - 10.0;
            let bottom = half.y - 10.0 + size.y;
            let side = half.x + size.x / 2.0;
            for (x, y, seen) in [
                (0.0, top + 1.0, true),
                (0.0, top - 1.0, false),
                (0.0, bottom - 1.0, true),
                (0.0, bottom + 1.0, false),
                (1.0 - side, 0.0, true),
                (-1.0 - side, 0.0, false),
                (side - 1.0, 0.0, true),
                (side + 1.0, 0.0, false),
            ] {
                let view = ViewState {
                    enemies: vec![EnemyView {
                        kind: EnemyDefId(kind.to_owned()),
                        ..mouse(middle + vec2(x, y) / 24.0)
                    }],
                    ..alone(middle)
                };
                let square = portrait(&scene(&view, &map, 0.0, half));
                assert_eq!(square.is_none(), seen, "{kind} at {x}, {y} on {half}");
            }
        }
    }
}

/// The bot says whether a fight is fair, so it is told of an attack where a player is, and nowhere else.
///
/// Regression guard: it went by the point where the boss stands, and the portrait by the middle of the
/// figure.
#[test]
fn the_bot_is_told_of_an_attack_by_the_portrait_alone() {
    let (map, middle) = rug();
    let content = &bundle().content;
    let (class, def) = content.classes.first_key_value().unwrap();
    let character = Character::new(class.clone(), def, || 1);
    let arena = &bundle().maps["arena"];
    let mut brain = DodgeBrain::new(&character, content, &bundle().sprites, arena, 7);
    // What it takes for the columns. A test in `app` compares them with the real ones.
    let field = Field {
        columns: [234.0, 180.0],
        ..HALF.into()
    };
    let camera = camera_of(Sight::Ahead, middle, 0.0);
    let (mut tick, mut told) = (0.0, 0);
    for (kind, pose) in [
        ("windup_mouse", ""),
        ("jack_box", "box"),
        ("jack_box", "out"),
        ("plush_king", ""),
    ] {
        for (x, y) in (-27..=27).flat_map(|x| (-25..=17).map(move |y| (x, y))) {
            let way = vec2(x as f32 * 0.61 + 0.01, y as f32 * 0.47 + 0.01);
            tick += 1.0;
            let view = ViewState {
                screen: Screen::World,
                tick,
                enemies: vec![warned(EnemyView {
                    kind: EnemyDefId(kind.to_owned()),
                    pose: pose.to_owned(),
                    ..mouse(middle + way)
                })],
                ..alone(middle)
            };
            brain.think(&view);
            let shown = build_scene(&view, &map, bundle(), &camera, field);
            let red = portrait(&shown).is_some_and(|square| square.frame == RED);
            assert_eq!(brain.is_warned(), red, "{kind} {pose} at {way}");
            told += u32::from(red);
        }
    }
    assert!((1000..8000).contains(&told), "{told} of {tick}");
}

/// Under a column of the app, it is as good as gone. Each window has them somewhere else.
///
/// Regression guard: all of them counted as 180 points high, so an arrow lay on a boss that was in
/// plain sight below a shorter one.
#[test]
fn a_boss_under_a_column_has_a_portrait() {
    let (map, middle) = rug();
    let portraits = |on_screen: Vec2, field: Field| {
        let view = ViewState {
            enemies: vec![mouse(middle + on_screen / 24.0)],
            ..alone(middle)
        };
        usize::from(portrait(&scene(&view, &map, 0.0, field)).is_some())
    };
    for field in fields() {
        for (side, height) in [-1.0, 1.0].into_iter().zip(field.columns) {
            let (half, inner) = (field.half, field.half.x - 130.0);
            // How far from the middle the mouse begins, and how far down it ends.
            let at = |begins: f32, ends: f32| {
                let pos = vec2((begins + 22.5) * side, ends - 10.0 - half.y);
                portraits(pos, field)
            };
            assert_eq!(at(inner - 1.0, 43.0), 0, "{field:?}");
            assert_eq!(at(inner + 1.0, height + 1.0), 0, "{field:?}");
            assert_eq!(at(half.x - 10.0, 2.0 * half.y - 30.0), 0, "{field:?}");
            if height > 0.0 {
                assert_eq!(at(inner + 1.0, height - 1.0), 1, "{field:?}");
                assert_eq!(at(inner + 1.0, 43.0), 1, "{field:?}");
            }
        }
    }
}

#[test]
fn the_mark_shows_where_the_boss_appears() {
    let (mut map, middle) = rug();
    map.decals = vec![(middle, "rug".to_owned())];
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
        // All of this is in the middle of the field.
        assert!(portrait(&scene).is_none(), "on {tick}");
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
        let (_, marks, digits) = shown(tick, phase, middle, 0.0);
        assert_eq!((marks, digits), (vec![], vec![]));
    }
}

/// What the digits of `scene` say from left to right, and the middle and the size of all of them.
fn written(scene: &[DrawItem]) -> (String, (Vec2, Vec2)) {
    let digits = scene.iter().filter_map(|item| {
        let digit = item.sprite.strip_prefix("digit_")?;
        Some((placed(item), digit))
    });
    let mut digits: Vec<_> = digits.collect();
    digits.sort_by(|((a, _), _), ((b, _), _)| a.x.total_cmp(&b.x));
    let (first, last) = (digits[0].0, digits[digits.len() - 1].0);
    for pair in digits.windows(2) {
        let [((a, size), _), ((b, _), _)] = pair else {
            unreachable!();
        };
        assert!((b.x - a.x - size.x).abs() < 1e-3, "{digits:?}");
    }
    let width = last.0.x - first.0.x + first.1.x;
    let place = ((first.0 + last.0) / 2.0, vec2(width, first.1.y));
    (digits.iter().map(|(_, digit)| *digit).collect(), place)
}

/// Whoever comes, and wherever the mark is: a portrait, and the seconds on its inner side.
#[test]
fn a_portrait_tells_who_will_appear_and_when() {
    let (map, middle) = rug();
    let bosses = [
        (1, "windup_mouse"),
        // Without a pose, there is only the stub of a picture.
        (2, "jack_box.box"),
        (3, "plush_king"),
        // Of a content that this client does not know yet.
        (4, "boss_mark"),
    ];
    for (field, sight) in fields().flat_map(|f| [(f, Sight::Ahead), (f, Sight::Centered)]) {
        for (degrees, step) in turns().flat_map(|d| (0..24).map(move |step| (d, step))) {
            let (round, figure) = bosses[step % 4];
            let seconds = [5, 12][step / 4 % 2];
            // So far that the corner of no window shows anything of the mark.
            let boss_at = middle + Vec2::from_angle(step as f32 * 0.27) * 24.0;
            let until = seconds * 60;
            let view = ViewState {
                phase: ArenaPhase::Countdown {
                    round,
                    boss_at,
                    until,
                },
                ..alone(middle)
            };
            let camera = camera_of(sight, middle, degrees);
            let shown = build_scene(&view, &map, bundle(), &camera, field);
            let square = portrait(&shown).expect("a portrait");
            assert_eq!((square.figure, square.frame), (figure, WOOD));
            assert_whole((square.at, Vec2::splat(40.0)), field);
            let way = (camera.to_view(boss_at) - camera.player).normalize();
            let from_player = square.at - camera.player;
            assert!(from_player.normalize().distance(way) < 1e-3);

            let (text, (at, size)) = written(&shown);
            assert_eq!(text, seconds.to_string());
            assert_whole((at, size), field);
            let gap = (at - square.at).abs() - (size + square.side) / 2.0;
            let gap = gap.max_element();
            assert!((gap - 3.0).abs() < 1e-3, "{gap} points apart on {field:?}");
            assert!(at.distance(camera.player) < from_player.length() + 1e-3);
        }
    }
}

/// While anything of it is seen, the mark tells by itself, and the seconds are whole beside it.
#[test]
fn a_mark_is_in_sight_until_all_of_it_is_gone() {
    let (map, middle) = rug();
    for field in fields() {
        let half = field.half;
        // The mark reaches 36 points to every side. Where its middle is:
        let mut places = vec![
            (vec2(0.0, -half.y - 35.0), true),
            (vec2(0.0, -half.y - 37.0), false),
            (vec2(0.0, half.y + 35.0), true),
            (vec2(0.0, half.y + 37.0), false),
        ];
        for (side, height) in [-1.0, 1.0].into_iter().zip(field.columns) {
            let inner = half.x - 130.0;
            let mut at = |x: f32, from_top: f32, seen| {
                places.push((vec2(x * side, from_top - half.y), seen));
            };
            at(half.x + 35.0, 2.0 * half.y - 1.0, true);
            at(half.x + 37.0, 2.0 * half.y - 1.0, false);
            // It looks out from under a column, to the side or below.
            at(inner + 35.0, 37.0, true);
            at(half.x - 40.0, height - 35.0, true);
            if height > 73.0 {
                at(inner + 37.0, 36.0, false);
                at(half.x - 40.0, height - 37.0, false);
            }
        }
        for (at, seen) in places {
            let view = ViewState {
                phase: ArenaPhase::Countdown {
                    round: 1,
                    boss_at: middle + at / 24.0,
                    until: 720,
                },
                ..alone(middle)
            };
            let shown = scene(&view, &map, 0.0, field);
            assert_eq!(portrait(&shown).is_none(), seen, "{at} on {field:?}");
            let (text, place) = written(&shown);
            assert_eq!(text, "12");
            assert_whole(place, field);
            if seen {
                let off = place.0.distance(at);
                assert!(off < 80.0, "{off} points from {at} on {field:?}");
            }
        }
    }
}

/// Regression guard: only the upper edge was minded.
#[test]
fn what_is_written_is_whole_at_the_sides() {
    let (map, middle) = rug();
    for (half, side) in FIELDS
        .into_iter()
        .flat_map(|half| [(half, -1.0), (half, 1.0)])
    {
        let pos = |x: f32| middle + vec2(side * x / 24.0, 0.0);
        let at_the_mark = ViewState {
            phase: ArenaPhase::Countdown {
                round: 1,
                boss_at: pos(half.x - 1.0),
                until: 720,
            },
            ..alone(middle)
        };
        // In sight, and as at the upper edge beyond it, too.
        let above_a_head = [half.x - 1.0, half.x + 40.0].map(|x| ViewState {
            numbers: vec![NumberView {
                text: "1234".to_owned(),
                enemy: Some(EnemyDefId("windup_mouse".to_owned())),
                pos: pos(x),
                age: 0.0,
            }],
            ..alone(middle)
        });
        for (view, expected) in [(&at_the_mark, "12")]
            .into_iter()
            .chain(above_a_head.iter().map(|view| (view, "1234")))
        {
            let (text, place) = written(&scene(view, &map, 0.0, half));
            assert_eq!(text, expected);
            assert_whole(place, half.into());
            assert!(place.0.x * side > half.x - 30.0, "{place:?} on {half}");
        }
    }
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
        enemies: vec![mouse(boss)],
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
    }
    assert_eq!(feet(&scene, "digit_1")[0].x, 72.0);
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
