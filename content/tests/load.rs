use std::fs;
use std::path::Path;

use content::{ContentError, load};
use glam::{UVec2, ivec2, uvec2, vec2};
use image::{Rgba, RgbaImage};
use sim::defs::{Bundle, OwnSprite, Sprite};
use sim::map::{BLOCK, Picture};
use sim::world::WorldKind;
use tempfile::TempDir;

/// The shipped maps and sprites with a balance that only tests have. They look for its numbers, and
/// nobody who changes those of the game gets to hear of it.
fn data_copy() -> TempDir {
    let dir = TempDir::new().unwrap();
    copy(Path::new("tests/data"), dir.path());
    dir
}

/// For tests that bring enemies of their own: no round asks for another one.
fn data_of_one_boss() -> TempDir {
    let dir = data_copy();
    let rounds = "[\"windup_mouse\", \"jack_box\", \"plush_king\"]";
    replace(dir.path(), "rules.ron", rounds, "[\"windup_mouse\"]");
    dir
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn replace(dir: &Path, file: &str, from: &str, to: &str) {
    let path = dir.join(file);
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "{file} has no {from:?}");
    fs::write(path, text.replacen(from, to, 1)).unwrap();
}

fn load_with(file: &str, from: &str, to: &str) -> Result<Bundle, Vec<ContentError>> {
    let dir = data_copy();
    replace(dir.path(), file, from, to);
    load(dir.path())
}

#[track_caller]
fn assert_rejects(file: &str, from: &str, to: &str, field: &str) {
    // Without the bundle, or a failure would print the pages of its sprites.
    let loaded = load_with(file, from, to).map(drop);
    let errors = loaded.expect_err("content should be rejected");
    assert!(
        errors.iter().any(|e| e.file == file && e.field == field),
        "no error for {file} {field}: {errors:#?}"
    );
}

#[test]
fn shipped_content_is_valid() {
    load(Path::new("../data")).unwrap();
}

#[test]
fn error_names_file_field_and_reason() {
    let e = load_with("patterns.ron", "speed: 4.0", "speed: \"fast\"").unwrap_err();
    assert_eq!(e[0].file, "patterns.ron");
    assert!(e[0].field.contains("speed"), "{}", e[0].field);
    assert!(!e[0].reason.is_empty());
}

/// A wrong type is found while a file is read, a wrong number when everything is there.
#[test]
fn a_field_has_one_path_whoever_finds_the_error() {
    let action = |action: &str, value: &str| format!("actions: [{},", action.replace('#', value));
    type Edit<'a> = &'a dyn Fn(&str) -> String;
    let cases: [(&str, &str, Edit, &str); 9] = [
        (
            "patterns.ron",
            "life: 4.0",
            &|bad| format!("life: {bad}"),
            "mouse_ring.life",
        ),
        (
            "items.ron",
            "arc_deg: 40.0",
            &|bad| format!("arc_deg: {bad}"),
            "volley_t1.kind.shot.arc_deg",
        ),
        (
            "enemies.ron",
            "telegraph: 0.5",
            &|bad| format!("telegraph: {bad}"),
            "windup_mouse.phases[0].actions[2].telegraph",
        ),
        (
            "enemies.ron",
            "aim: AtPlayer",
            &|bad| format!("aim: Fixed({bad})"),
            "windup_mouse.phases[0].actions[2].aim",
        ),
        (
            "enemies.ron",
            "actions: [",
            &|bad| action("Wait(#)", bad),
            "windup_mouse.phases[0].actions[0]",
        ),
        (
            "enemies.ron",
            "actions: [",
            &|bad| action("Teleport(Random(radius: #))", bad),
            "windup_mouse.phases[0].actions[0].radius",
        ),
        (
            "enemies.ron",
            "actions: [",
            &|bad| action("MoveTo(to: Random(radius: #), speed: 1.0, wait: true)", bad),
            "windup_mouse.phases[0].actions[0].to.radius",
        ),
        (
            "loot.ron",
            "(T2, 0.4)",
            &|bad| format!("(T2, {bad})"),
            "windup_mouse.gear[1][1]",
        ),
        (
            "loot.ron",
            "unique: None",
            &|bad| format!("unique: Some((\"musket_t1\", {bad}))"),
            "windup_mouse.unique[1]",
        ),
    ];
    for (file, from, edit, field) in cases {
        assert_rejects(file, from, &edit("\"much\""), field);
        assert_rejects(file, from, &edit("inf"), field);
    }
    // Where no field is to blame, none is named.
    let errors = load_with("loot.ron", "{", "[").unwrap_err();
    assert_eq!(errors[0].field, "", "{errors:#?}");
}

#[test]
fn a_key_given_twice_is_an_error() {
    for (file, key) in [
        ("classes.ron", "soldier"),
        ("items.ron", "musket_t1"),
        ("patterns.ron", "mouse_ring"),
        ("enemies.ron", "windup_mouse"),
        ("loot.ron", "windup_mouse"),
    ] {
        let dir = data_copy();
        let path = dir.path().join(file);
        let once = fs::read_to_string(&path).unwrap();
        load(dir.path()).unwrap();
        let (_, entries) = once.trim_end().split_once('{').unwrap();
        let entries = entries.strip_suffix('}').unwrap();
        fs::write(&path, format!("{{{entries}{entries}}}")).unwrap();
        let errors = load(dir.path()).err().unwrap_or_default();
        assert_eq!(errors.len(), 1, "{file}: {errors:#?}");
        assert_eq!((&*errors[0].file, &*errors[0].field), (file, key));
        assert!(errors[0].reason.contains("twice"), "{errors:#?}");
    }
    // The same goes for a field. The path ends where it is, and the reason names it.
    for (file, field, path, name) in [
        ("patterns.ron", "speed: 4.0", "mouse_ring", "`speed`"),
        ("rules.ron", "radius: 0.3", "player", "`radius`"),
    ] {
        let errors = load_with(file, field, &format!("{field}, {field}")).unwrap_err();
        assert_eq!(errors.len(), 1, "{errors:#?}");
        assert_eq!((&*errors[0].file, &*errors[0].field), (file, path));
        assert!(errors[0].reason.contains(name), "{errors:#?}");
    }
}

#[test]
fn rejects_unknown_fields_and_trailing_text() {
    assert!(load_with("patterns.ron", "speed: 4.0", "sped: 4.0").is_err());
    assert!(load_with("loot.ron", "{", "{} {").is_err());
}

#[test]
fn rejects_unknown_fields_inside_enum_variants() {
    for (file, from, to) in [
        ("items.ron", "shot: Some(", "shoot: Some("),
        ("items.ron", "slot: Weapon,", "slot: Weapon, bogus: 1,"),
        ("enemies.ron", "spin_deg: 0.0,", "spin_deg: 0.0, spin: 3.0,"),
        (
            "enemies.ron",
            "actions: [",
            "actions: [Teleport(Random(radius: 1.0, bogus: 1.0)),",
        ),
    ] {
        let errors = load_with(file, from, to).expect_err(to);
        assert_eq!(errors[0].file, file, "{errors:#?}");
    }
}

#[test]
fn rejects_bullet_that_would_outrun_the_view() {
    load_with("patterns.ron", "speed: 4.0", "speed: 5.0").unwrap();
    assert_rejects(
        "patterns.ron",
        "speed: 4.0",
        "speed: 5.1",
        "mouse_ring.speed",
    );
}

#[test]
fn rejects_bullet_that_would_outlive_its_event() {
    // 15 ticks of notice, 579 of flight and 6 of lateness make the 600 an event is kept for.
    load_with("patterns.ron", "life: 4.0", "life: 9.65").unwrap();
    assert_rejects("patterns.ron", "life: 4.0", "life: 9.67", "mouse_ring.life");
}

/// It is judged once a tick, and between two ticks nothing can be hit.
#[test]
fn rejects_shot_that_would_fly_over_an_enemy() {
    // 0.15 and the 0.5 of the smallest enemy, sixty times a second.
    load_with("items.ron", "speed: 12.0", "speed: 39.0").unwrap();
    let loaded = load_with("items.ron", "speed: 12.0", "speed: 39.5").map(drop);
    let [error] = &loaded.expect_err("content should be rejected")[..] else {
        panic!("one error expected");
    };
    let field = "musket_t1.kind.shot.speed";
    assert_eq!((&*error.file, &*error.field), ("items.ron", field));
    for number in ["39.5", "39.0"] {
        assert!(error.reason.contains(number), "{}", error.reason);
    }
    // A new enemy can be too small for the shots that are there already.
    let loaded = load_with("enemies.ron", "radius: 0.5", "radius: 0.04").map(drop);
    let errors = loaded.expect_err("content should be rejected");
    assert!(errors.iter().any(|e| e.field == field), "{errors:#?}");
}

#[test]
fn rejects_short_telegraph() {
    load_with("enemies.ron", "telegraph: 0.5", "telegraph: 0.4").unwrap();
    assert_rejects(
        "enemies.ron",
        "telegraph: 0.5",
        "telegraph: 0.39",
        "windup_mouse.phases[0].actions[2].telegraph",
    );
}

#[test]
fn rejects_telegraph_that_would_outlive_its_event() {
    // Together with the 15 ticks of notice, 9.75 s make the 600 that an event is kept for. Whoever
    // came at the end of a longer one would not be told of it.
    load_with("enemies.ron", "telegraph: 0.5", "telegraph: 9.75").unwrap();
    assert_rejects(
        "enemies.ron",
        "telegraph: 0.5",
        "telegraph: 9.77",
        "windup_mouse.phases[0].actions[2].telegraph",
    );
    // A warning lasts until the last shot, here for nine seconds more.
    let shipped = "times: 1,
                        every: 0.0";
    load_with("enemies.ron", shipped, "times: 19, every: 0.5").unwrap();
    assert_rejects(
        "enemies.ron",
        shipped,
        "times: 20, every: 0.5",
        "windup_mouse.phases[0].actions[2].telegraph",
    );
}

#[test]
fn rejects_player_that_breaks_the_fairness_limits() {
    assert_rejects("rules.ron", "radius: 0.3", "radius: 0.31", "player.radius");
    assert_rejects(
        "rules.ron",
        "speed_max: 5.0",
        "speed_max: 5.1",
        "player.speed_max",
    );
}

#[test]
fn rejects_unknown_references() {
    assert_rejects(
        "enemies.ron",
        "pattern: \"mouse_ring\"",
        "pattern: \"nope\"",
        "windup_mouse.phases[0].actions[2].pattern",
    );
    assert_rejects(
        "rules.ron",
        "rounds: [\"windup_mouse\"",
        "rounds: [\"nope\"",
        "arena.rounds[0]",
    );
    assert_rejects(
        "enemies.ron",
        "actions: [",
        "actions: [Summon(enemy: \"nope\", count: 2, radius: 3.0),",
        "windup_mouse.phases[0].actions[0].enemy",
    );
    assert_rejects(
        "enemies.ron",
        "loot: Some(\"windup_mouse\")",
        "loot: Some(\"nope\")",
        "windup_mouse.loot",
    );
    assert_rejects(
        "classes.ron",
        "\"volley_t1\"",
        "\"nope\"",
        "soldier.gear[1]",
    );
    assert_rejects(
        "loot.ron",
        "unique: None",
        "unique: Some((\"nope\", 0.1))",
        "windup_mouse.unique[0]",
    );
}

/// What a table promises has to fall, or a boss would leave less than it should and nobody would know
/// why.
#[test]
fn a_loot_table_keeps_its_promises() {
    for (from, to, field) in [
        ("(T1, 0.6)", "(T1, 0.5)", "windup_mouse.gear"),
        ("(T1, 0.6)", "(T1, 0.7)", "windup_mouse.gear"),
        (
            "gear: [(T1, 0.6), (T2, 0.4)]",
            "gear: []",
            "windup_mouse.gear",
        ),
        (
            "pot_chance: 0.5",
            "pot_chance: 1.5",
            "windup_mouse.pot_chance",
        ),
        ("0.04", "1.04", "jack_box.unique[1]"),
    ] {
        assert_rejects("loot.ron", from, to, field);
    }
    for (kind, other, field) in [
        ("tier: T2", "tier: T1", "windup_mouse.gear[1][0]"),
        ("StatPotion(", "HealPotion, // (", "windup_mouse.pots"),
        (
            "kind: HealPotion",
            "kind: StatPotion(Hp)",
            "windup_mouse.heals",
        ),
    ] {
        let dir = data_copy();
        let path = dir.path().join("items.ron");
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(kind));
        fs::write(path, text.replace(kind, other)).unwrap();
        let errors = load(dir.path()).map(drop).expect_err(field);
        let missing = |e: &ContentError| e.file == "loot.ron" && e.field == field;
        assert!(
            errors.iter().any(missing),
            "no error for {field}: {errors:#?}"
        );
    }
    // A potion that does nothing would be gone for nothing.
    for (field, from) in [
        ("pot_points", "pot_points: 1"),
        ("pot_vitals", "pot_vitals: 5"),
    ] {
        let to = format!("{field}: 0");
        assert_rejects("rules.ron", from, &to, &format!("player.{field}"));
    }
    // And what is dropped would be gone at once. The second one is less than half a tick.
    for life in ["0.0", "0.008", "-1.0", "inf", "NaN"] {
        let to = format!("drop_life: {life}");
        assert_rejects("rules.ron", "drop_life: 60.0", &to, "player.drop_life");
    }
}

#[test]
fn rejects_unknown_sprites() {
    assert_rejects(
        "classes.ron",
        "\"toy_soldier\"",
        "\"nope\"",
        "soldier.sprite",
    );
    assert_rejects(
        "items.ron",
        "\"shot_volley\"",
        "\"nope\"",
        "volley_t1.kind.shot.sprite",
    );
    assert_rejects(
        "patterns.ron",
        "\"bullet_enemy\"",
        "\"nope\"",
        "mouse_ring.sprite",
    );
    assert_rejects(
        "enemies.ron",
        "actions: [",
        "actions: [Pose(\"nope\"),",
        "windup_mouse.phases[0].actions[0]",
    );
    // The usual look has no name, and its picture is that of the enemy.
    for known in ["still", ""] {
        let pose = format!("actions: [Pose({known:?}),");
        load_with("enemies.ron", "actions: [", &pose).unwrap();
    }
    let errors = load_with(
        "maps/tiles.tsx",
        "../sprites/floor_wood.png",
        "../sprites/nope.png",
    )
    .unwrap_err();
    assert!(
        errors
            .iter()
            .any(|e| e.file == "maps/arena.tmx" && e.field == "floor"),
        "{errors:#?}"
    );
}

#[test]
fn rejects_items_in_the_wrong_gear_slot() {
    assert_rejects(
        "classes.ron",
        "\"volley_t1\"",
        "\"musket_t1\"",
        "soldier.gear[1]",
    );
}

#[test]
fn rejects_enemies_that_can_hurt_nobody() {
    assert_rejects(
        "rules.ron",
        "hits_per_volley: 2",
        "hits_per_volley: 0",
        "player.hits_per_volley",
    );
}

#[test]
fn rejects_negative_and_non_finite_numbers() {
    for bad in ["-1.0", "NaN", "inf"] {
        assert_rejects(
            "patterns.ron",
            "life: 4.0",
            &format!("life: {bad}"),
            "mouse_ring.life",
        );
        assert_rejects(
            "rules.ron",
            "countdown: 5.0",
            &format!("countdown: {bad}"),
            "arena.countdown",
        );
        assert_rejects(
            "items.ron",
            "arc_deg: 40.0",
            &format!("arc_deg: {bad}"),
            "volley_t1.kind.shot.arc_deg",
        );
        assert_rejects(
            "enemies.ron",
            "actions: [",
            &format!("actions: [MoveTo(to: Random(radius: {bad}), speed: 1.0, wait: true),"),
            "windup_mouse.phases[0].actions[0].to.radius",
        );
    }
    assert!(load_with("patterns.ron", "damage: 35", "damage: -35").is_err());
}

#[test]
fn angles_may_be_negative() {
    let angles = [
        ("spin_deg: 0.0", "spin_deg: #", "spin_deg"),
        ("aim: AtPlayer", "aim: Fixed(#)", "aim"),
    ];
    for (from, to, field) in angles {
        for good in ["-360.0", "-11.0", "360.0"] {
            load_with("enemies.ron", from, &to.replace('#', good)).unwrap();
        }
        let field = format!("windup_mouse.phases[0].actions[2].{field}");
        for bad in ["-360.5", "360.5", "NaN", "inf", "-inf"] {
            assert_rejects("enemies.ron", from, &to.replace('#', bad), &field);
        }
    }
}

#[test]
fn rejects_shots_and_patterns_without_bullets() {
    assert_rejects("patterns.ron", "count: 16", "count: 0", "mouse_ring.count");
    assert_rejects(
        "items.ron",
        "count: 7",
        "count: 0",
        "volley_t1.kind.shot.count",
    );
}

/// Whoever wears it could not shoot and would not be told why. Clothes do without a shot.
#[test]
fn rejects_a_weapon_that_does_not_shoot() {
    let loaded = load_with("items.ron", "slot: Armor", "slot: Weapon").map(drop);
    let [error] = &loaded.expect_err("content should be rejected")[..] else {
        panic!("one error expected");
    };
    let field = "armor_t1.kind.shot";
    assert_eq!((&*error.file, &*error.field), ("items.ron", field));
    assert!(error.reason.contains("weapon"), "{}", error.reason);
}

#[test]
fn rejects_actions_that_never_end_or_do_nothing() {
    assert_rejects(
        "enemies.ron",
        "actions: [",
        "actions: [MoveTo(to: Center, speed: 0.0, wait: true),",
        "windup_mouse.phases[0].actions[0].speed",
    );
    assert_rejects(
        "enemies.ron",
        "times: 1",
        "times: 0",
        "windup_mouse.phases[0].actions[2].times",
    );
}

/// Several volleys on one tick look like one and hurt like many.
#[test]
fn rejects_volleys_without_time_between_them() {
    let shipped = "times: 1,
                        every: 0.0";
    // Rounds to a single tick, and the other one to none.
    load_with("enemies.ron", shipped, "times: 2, every: 0.01").unwrap();
    for every in ["0.0", "0.005"] {
        assert_rejects(
            "enemies.ron",
            shipped,
            &format!("times: 2, every: {every}"),
            "windup_mouse.phases[0].actions[2].every",
        );
    }
}

/// The server would drown in them.
#[test]
fn rejects_enemies_that_summon_their_own_kind() {
    let summoned = |chain: &[(&str, &[&str])]| {
        let enemies = chain.iter().map(|(id, summons)| {
            let summons = summons
                .iter()
                .map(|enemy| format!("Summon(enemy: {enemy:?}, count: 1, radius: 1.0),"));
            format!(
                "{id:?}: (name: \"x\", sprite: \"windup_mouse\", radius: 0.5, hp: 1, loot: None, xp: 1, \
                 phases: [(until_hp: 0.0, actions: [Wait(1.0), {}])]),",
                String::from_iter(summons)
            )
        });
        let dir = data_of_one_boss();
        let text = format!("{{{}}}", String::from_iter(enemies));
        fs::write(dir.path().join("enemies.ron"), text).unwrap();
        let errors = load(dir.path()).err().unwrap_or_default();
        assert!(
            errors.iter().all(|e| e.file == "enemies.ron"),
            "{errors:#?}"
        );
        errors.into_iter().map(|e| e.field).collect::<Vec<_>>()
    };
    let none = Vec::<String>::new();
    assert_eq!(
        summoned(&[("windup_mouse", &["windup_mouse"])]),
        ["windup_mouse.phases[0].actions[1].enemy"]
    );
    // Through others. Whoever only calls one of them is not to blame.
    assert_eq!(
        summoned(&[
            ("windup_mouse", &["a"]),
            ("a", &["lump", "b"]),
            ("b", &["c"]),
            ("c", &["lump", "a"]),
            ("lump", &[]),
        ]),
        [
            "a.phases[0].actions[2].enemy",
            "b.phases[0].actions[1].enemy",
            "c.phases[0].actions[2].enemy",
        ]
    );
    // The same one on two ways is no circle.
    let tree: &[(&str, &[&str])] = &[
        ("windup_mouse", &["a", "b", "lump"]),
        ("a", &["lump"]),
        ("b", &["lump", "a"]),
        ("lump", &[]),
    ];
    assert_eq!(summoned(tree), none);
}

#[test]
fn rejects_caps_below_base_stats() {
    assert_rejects("classes.ron", "hp: 250", "hp: 199", "soldier.cap.hp");
    assert_rejects("classes.ron", "wis: 20", "wis: 9", "soldier.cap.wis");
}

#[test]
fn a_class_cannot_start_with_more_tea_than_fits() {
    load_with("classes.ron", "heals: 2", "heals: 6").unwrap();
    assert_rejects("classes.ron", "heals: 2", "heals: 7", "soldier.heals");
}

#[test]
fn rejects_phases_out_of_order() {
    assert_rejects(
        "enemies.ron",
        "until_hp: 0.0",
        "until_hp: 0.4",
        "windup_mouse.phases[1].until_hp",
    );
    assert_rejects(
        "enemies.ron",
        "phases: [",
        "phases: [(until_hp: 0.0, actions: [Wait(1.0)]),",
        "windup_mouse.phases[1].until_hp",
    );
}

#[test]
fn rejects_phases_that_take_no_time() {
    let dir = data_of_one_boss();
    fs::write(
        dir.path().join("enemies.ron"),
        r#"{"windup_mouse": (
            name: "x", sprite: "windup_mouse", radius: 0.9, hp: 1, loot: None, xp: 1,
            phases: [(until_hp: 0.0, actions: [
                Invulnerable(true),
                Pose("still"),
                Teleport(Center),
                Summon(enemy: "lump", count: 1, radius: 1.0),
                Wait(0.0),
                MoveTo(to: Player, speed: 1.0, wait: false),
            ])],
        ), "lump": (
            name: "x", sprite: "windup_mouse", radius: 0.9, hp: 1, loot: None,
            phases: [(until_hp: 0.0, actions: [Wait(1.0)])],
        )}"#,
    )
    .unwrap();
    let errors = load(dir.path()).unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert_eq!(errors[0].field, "windup_mouse.phases[0].actions");

    // Rounds to zero ticks.
    replace(dir.path(), "enemies.ron", "Wait(0.0)", "Wait(0.005)");
    let errors = load(dir.path()).expect_err("Wait(0.005) takes no tick");
    assert_eq!(errors[0].field, "windup_mouse.phases[0].actions");
    replace(dir.path(), "enemies.ron", "Wait(0.005)", "Wait(0.0)");

    for timed in ["Wait(0.1)", "MoveTo(to: Center, speed: 1.0, wait: true)"] {
        replace(dir.path(), "enemies.ron", "Wait(0.0)", timed);
        load(dir.path()).unwrap();
        replace(dir.path(), "enemies.ron", timed, "Wait(0.0)");
    }
}

#[test]
fn rejects_bad_map_numbers() {
    let town = "maps/town.tmx";
    let portal = r#"x="564" y="246" width="48""#;
    for (to, field) in [
        (r#"x="nan" y="246" width="48""#, "portals[0].x"),
        (r#"x="564" y="-480" width="48""#, "portals[0].y"),
        (r#"x="564" y="246" width="-48""#, "portals[0].radius"),
    ] {
        assert_rejects(town, portal, to, field);
    }
    let arena = "maps/arena.tmx";
    let decal = r#"name="decal" x="480" y="480""#;
    assert_rejects(
        arena,
        decal,
        r#"name="decal" x="inf" y="480""#,
        "decals[0].x",
    );
    assert_rejects(
        arena,
        decal,
        r#"name="decal" x="480" y="-24""#,
        "decals[0].y",
    );
}

const PORTAL: &str = r#"  <object id="2" name="portal" x="564" y="246" width="48" height="48">
   <properties>
    <property name="to" value="arena"/>
   </properties>
   <ellipse/>
  </object>
"#;

/// Without the circle the boss would walk off the rug, and without the doors nobody would get
/// there or to the attic.
#[test]
fn an_arena_needs_its_circle_and_a_town_its_portals() {
    let circle = r#"  <property name="circle_radius" type="float" value="18"/>
"#;
    assert_rejects("maps/arena.tmx", circle, "", "circle_radius");
    assert_rejects("maps/town.tmx", PORTAL, "", "portal");
    let (to_attic, to_arena) = (r#"value="attic""#, r#"value="arena""#);
    assert_rejects("maps/town.tmx", to_attic, to_arena, "portal");
    for nothing in ["0", "-18", "nan"] {
        let nothing = circle.replace("18", nothing);
        assert_rejects("maps/arena.tmx", circle, &nothing, "circle_radius");
    }
    // Other maps can do without either.
    let dir = data_copy();
    let maps = dir.path().join("maps");
    fs::copy(maps.join("arena.tmx"), maps.join("cellar.tmx")).unwrap();
    replace(dir.path(), "maps/cellar.tmx", circle, "");
    // The rug is as wide as the circle, and no other picture may be.
    replace(dir.path(), "maps/cellar.tmx", "\"rug\"", "\"mat_round\"");
    let cellar = &load(dir.path()).unwrap().maps["cellar"];
    assert_eq!((cellar.circle, &cellar.portals[..]), (None, &[][..]));
}

/// Without one of them, nobody could start the server.
#[test]
fn every_world_has_its_map() {
    for name in ["arena", "attic", "town"] {
        let dir = data_copy();
        fs::remove_file(dir.path().join(format!("maps/{name}.tmx"))).unwrap();
        let errors = load(dir.path()).map(drop).unwrap_err();
        let missing = errors.iter().filter(|e| e.file == "maps");
        let missing: Vec<_> = missing.map(|e| e.field.as_str()).collect();
        assert_eq!(missing, [name]);
    }
}

const ATTIC: &str = "maps/attic.tmx";
/// What a tile of a map in a test may be: its numbers on the floor and among the walls.
const FLOOR: [u32; 2] = [1, 0];
const WALL: [u32; 2] = [0, 26];
const NOTHING: [u32; 2] = [0, 0];

/// A map with nothing that only the shipped ones have, so that those may change.
fn map_file(size: UVec2, tile: impl Fn(UVec2) -> [u32; 2], objects: &str) -> String {
    let UVec2 {
        x: width,
        y: height,
    } = size;
    let layer = |i: usize, name: &str| {
        let row = |y| (0..width).map(move |x| uvec2(x, y));
        let rows = (0..height).map(|y| {
            let tiles = row(y).map(|at| tile(at)[i].to_string());
            tiles.collect::<Vec<_>>().join(",")
        });
        let rows = rows.collect::<Vec<_>>().join(",\n");
        format!(
            r#" <layer id="{i}" name="{name}" width="{width}" height="{height}">
  <data encoding="csv">
{rows}
</data>
 </layer>
"#
        )
    };
    let (floor, walls) = (layer(0, "floor"), layer(1, "walls"));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<map version="1.10" orientation="orthogonal" width="{width}" height="{height}" tilewidth="24" tileheight="24" infinite="0">
 <properties><property name="backdrop" value="floor_wood"/></properties>
 <tileset firstgid="1" source="tiles.tsx"/>
{floor}{walls} <objectgroup id="3" name="objects">
  <object id="1" name="spawn" x="108" y="108"><point/></object>
{objects} </objectgroup>
</map>
"#
    )
}

/// A single room, as large as an attic has to be.
fn open_attic(at: UVec2) -> [u32; 2] {
    let inside = at.cmpge(uvec2(4, 4)).all() && at.cmplt(uvec2(508, 508)).all();
    if inside { FLOOR } else { WALL }
}

/// A way into an attic and a door home, each at its tile.
fn way_in([x, y]: [f32; 2], door: [f32; 2]) -> String {
    let (x, y) = (x * 24.0, y * 24.0);
    let door = door.map(|place| place * 24.0 - 24.0);
    format!(
        r#"  <object id="2" name="entrance" x="{x}" y="{y}"><point/></object>
  <object id="3" name="portal" x="{}" y="{}" width="48" height="48">
   <properties><property name="to" value="town"/></properties><ellipse/>
  </object>
"#,
        door[0], door[1]
    )
}

/// Two of them, in the corners at the top.
fn two_ways_in() -> String {
    let left = way_in([20.0, 20.0], [22.5, 20.0]);
    left + &way_in([480.0, 20.0], [482.5, 20.0])
}

/// The field and the reason of everything that is wrong with the map `file` once it has this text.
fn wrong_with(dir: &TempDir, file: &str, text: &str) -> Vec<(String, String)> {
    fs::write(dir.path().join(file), text).unwrap();
    let errors = load(dir.path()).map(drop).err().unwrap_or_default();
    let errors = errors.into_iter().map(|error| {
        assert_eq!(error.file, file, "{error:?}");
        (error.field, error.reason)
    });
    errors.collect()
}

fn wrong_with_attic(
    dir: &TempDir,
    tile: impl Fn(UVec2) -> [u32; 2],
    objects: &str,
) -> Vec<(String, String)> {
    wrong_with(dir, ATTIC, &map_file(UVec2::splat(512), tile, objects))
}

fn error(field: &str, reason: &str) -> (String, String) {
    (field.to_owned(), reason.to_owned())
}

/// Whoever comes in must be able to walk, and must see the way home.
#[test]
fn an_attic_needs_ways_in_with_a_door_home_near_each() {
    let maps = load(data_copy().path()).unwrap().maps;
    let ways_in = |name: &str| maps[name].entrances.len();
    assert!(ways_in("attic") >= 2);
    assert_eq!((ways_in("town"), ways_in("arena")), (0, 0));

    let dir = placeholders();
    let errors = |objects: &str| wrong_with_attic(&dir, open_attic, objects);
    // The middle of the door is 3 tiles away, and then a little more.
    assert_eq!(errors(&way_in([20.0, 20.0], [23.0, 20.0])), []);
    let no_door = [error(
        "entrances[0]",
        "has no door to the town within 3 tiles",
    )];
    let far = way_in([20.0, 20.0], [23.05, 20.0]);
    assert_eq!(errors(&far), no_door);
    let near = way_in([20.0, 20.0], [23.0, 20.0]);
    let to_arena = near.replace(r#"value="town""#, r#"value="arena""#);
    assert!(errors(&to_arena).contains(&no_door[0]));
    let (entrance, door) = near.split_once('\n').unwrap();
    assert!(entrance.contains("entrance"));
    let missing = error("entrance", "is missing, and the attic needs it");
    assert_eq!(errors(door), [missing]);

    // In the wall on the left, a hair too near to it, and nowhere.
    let outside = error("entrances[0]", "is inside a wall or outside the map");
    for x in [0.5, 4.29, -20.0, f32::NAN] {
        let errors = errors(&way_in([x, 20.0], [6.5, 20.0]));
        assert!(errors.contains(&outside), "{x}: {errors:?}");
    }
}

/// Or whoever presses twice in town would be back there at once.
#[test]
fn a_door_of_an_attic_leads_home_but_not_whoever_has_just_come() {
    let dir = placeholders();
    let errors = |objects: &str| wrong_with_attic(&dir, open_attic, objects);
    // The server lets go whoever is half a tile from the edge of a door, and that is 1 from its
    // middle.
    let at_door = error(
        "entrances[0]",
        "is at a door, so a second press would lead straight out again",
    );
    assert_eq!(errors(&way_in([20.0, 20.0], [21.5, 20.0])), [at_door]);
    assert_eq!(errors(&way_in([20.0, 20.0], [21.55, 20.0])), []);

    let second = way_in([20.0, 20.0], [22.5, 20.0]) + &way_in([20.0, 200.0], [22.5, 200.0]);
    assert_eq!(errors(&second), []);
    let elsewhere = second.replacen(r#"value="town""#, r#"value="arena""#, 1);
    let no_door = error("entrances[0]", "has no door to the town within 3 tiles");
    let elsewhere_to = error("portals[0].to", "must be the town, as of every door here");
    assert_eq!(errors(&elsewhere), [no_door, elsewhere_to]);
    let itself = second.replacen(r#"value="town""#, r#"value="attic""#, 1);
    let to_itself = error("portals[0].to", "leads into the world that it is in");
    assert_eq!(errors(&itself)[1..], [to_itself]);
}

#[test]
fn an_attic_has_its_size_and_is_closed_at_its_edge() {
    let dir = placeholders();
    assert_eq!(wrong_with_attic(&dir, open_attic, &two_ways_in()), []);

    let small = map_file(uvec2(511, 512), open_attic, &two_ways_in());
    let errors = wrong_with(&dir, ATTIC, &small);
    let size = error("map", "must have 512×512 tiles, not 511×512");
    assert!(errors.contains(&size), "{errors:?}");

    // There may be nothing at all, as in a garden.
    let open = |at| match open_attic(at) {
        WALL => NOTHING,
        other => other,
    };
    assert_eq!(wrong_with_attic(&dir, open, &two_ways_in()), []);

    // A niche in the wall on each side, 3 tiles deep.
    for (from, to) in [
        (uvec2(1, 200), uvec2(4, 203)),
        (uvec2(508, 200), uvec2(511, 203)),
        (uvec2(200, 1), uvec2(203, 4)),
        (uvec2(200, 508), uvec2(203, 511)),
    ] {
        let niche = |at: UVec2| match at.cmpge(from).all() && at.cmplt(to).all() {
            true => FLOOR,
            false => open_attic(at),
        };
        let reason = format!(
            "tile ({}, {}) and 8 others: less than 4 tiles from the edge, where only walls or \
             nothing may be",
            from.x, from.y
        );
        let errors = wrong_with_attic(&dir, niche, &two_ways_in());
        assert_eq!(errors, [error("floor", &reason)]);
    }
}

#[test]
fn a_passage_in_an_attic_is_three_tiles_wide() {
    let dir = placeholders();
    // Two walls side by side, and one can go around them.
    let passage = |width: u32| {
        move |at: UVec2| {
            let in_wall = [250, 251 + width].contains(&at.x) && (100..200).contains(&at.y);
            if in_wall { WALL } else { open_attic(at) }
        }
    };
    assert_eq!(wrong_with_attic(&dir, passage(3), &two_ways_in()), []);
    let narrow = error(
        "walls",
        "tile (251, 100) and 199 others: in a passage narrower than 3 tiles",
    );
    let errors = wrong_with_attic(&dir, passage(2), &two_ways_in());
    assert_eq!(errors, [narrow]);
}

#[test]
fn every_way_into_an_attic_leads_to_all_of_it() {
    let dir = placeholders();
    // A room without a door, and how much of its floor has a free tile on every side.
    let room = |side: u32| {
        move |at: UVec2| {
            let (from, to) = (uvec2(300, 300), uvec2(301, 301) + side);
            let around = at.cmpge(from).all() && at.cmple(to).all();
            let at_edge = at.cmpeq(from).any() || at.cmpeq(to).any();
            if around && at_edge {
                WALL
            } else {
                open_attic(at)
            }
        }
    };
    // 0.2 % of the floor are 503 tiles. Of these rooms, 22×22 tiles count, and 23×23.
    assert_eq!(wrong_with_attic(&dir, room(24), &two_ways_in()), []);
    let lost =
        "has no way to tile (302, 302) and 528 others, which is more than 0.2 % of the floor";
    let lost = ["entrances[0]", "entrances[1]"].map(|field| error(field, lost));
    let errors = wrong_with_attic(&dir, room(25), &two_ways_in());
    assert_eq!(errors, lost);

    // A wall from the top to the bottom, with a way in on each side of it.
    let halves = |at: UVec2| if at.x == 250 { WALL } else { open_attic(at) };
    let errors = wrong_with_attic(&dir, halves, &two_ways_in());
    let fields: Vec<_> = errors.iter().map(|(field, _)| field.as_str()).collect();
    let [first, second] = ["entrances[0]", "entrances[1]"];
    assert_eq!(fields, [first, first, second, second], "{errors:?}");
    assert_eq!(errors[1].1, "has no way to entrances[1]");
    assert_eq!(errors[3].1, "has no way to entrances[0]");
}

#[test]
fn the_ways_into_an_attic_are_far_apart() {
    let dir = placeholders();
    let errors = |x: f32| {
        let second = way_in([x, 20.0], [x + 2.5, 20.0]);
        let both = way_in([20.0, 20.0], [22.5, 20.0]) + &second;
        wrong_with_attic(&dir, open_attic, &both)
    };
    assert_eq!(errors(170.0), []);
    let near = error(
        "entrances[1]",
        "is 149.5 tiles from entrances[0], but must be at least 150",
    );
    assert_eq!(errors(169.5), [near]);
}

/// Each tile shows its own part of a picture that is larger than it.
#[test]
fn the_variants_of_a_floor_change_only_where_a_picture_begins() {
    let dir = placeholders();
    let errors = |floor: &dyn Fn(UVec2) -> u32| {
        let text = map_file(uvec2(8, 8), |at| [floor(at), 0], "");
        wrong_with(&dir, "maps/cellar.tmx", &text)
    };
    // The numbers of `floor_attic_a` and `_b`, which are 2×4 tiles large, and of `floor_dust_a` and
    // `_b`, which are 4×4.
    let boards = |odd: bool| if odd { 16 } else { 15 };
    let dust = |odd: bool| if odd { 20 } else { 19 };
    let is_odd = |cell: UVec2| (cell.x + cell.y) % 2 == 1;
    assert_eq!(errors(&|at| boards(is_odd(at / uvec2(2, 4)))), []);
    assert_eq!(errors(&|at| dust(is_odd(at / 4))), []);
    // A floor of another kind may begin anywhere.
    assert_eq!(errors(&|at| if is_odd(at) { 15 } else { 20 }), []);
    // So may one whose pictures are as large as a tile, like `floor_wood` and `floor_wood_b`.
    assert_eq!(errors(&|at| if is_odd(at) { 1 } else { 5 }), []);

    let cut = |tiles: &str, [other, first]: [&str; 2], size: &str| {
        let reason = format!(
            "{tiles}: {other:?} where a picture of {first:?} goes on, which is {size} tiles large"
        );
        [error("floor", &reason)]
    };
    let [a, b] = ["floor_attic_a", "floor_attic_b"];
    let aside = errors(&|at| boards(at.x % 4 == 3 || at.x % 4 == 0));
    assert_eq!(aside, cut("tile (1, 0) and 31 others", [a, b], "2×4"));
    let below = errors(&|at| boards(at.y >= 2));
    assert_eq!(below, cut("tile (0, 2) and 15 others", [b, a], "2×4"));
    let alone = errors(&|at| boards(at == uvec2(5, 7)));
    assert_eq!(alone, cut("tile (5, 7)", [b, a], "2×4"));
    // The two of them do not touch.
    let apart = errors(&|at| match at.to_array() {
        [0, 0] => 19,
        [3, 3] => 20,
        _ => 15,
    });
    let [a, b] = ["floor_dust_a", "floor_dust_b"];
    assert_eq!(apart, cut("tile (3, 3)", [b, a], "4×4"));
}

/// Nobody would ever get in.
#[test]
fn an_attic_has_room_for_someone() {
    let (from, to) = ("players: 50", "players: 0");
    assert_rejects("rules.ron", from, to, "attic.players");
}

#[test]
fn a_portal_says_where_it_leads_and_may_say_how_it_looks() {
    let town = &load(data_copy().path()).unwrap().maps["town"];
    let doors: Vec<_> = town.portals.iter().map(|p| (p.to, &*p.sprite)).collect();
    assert_eq!(
        doors,
        [
            (WorldKind::Arena, "portal"),
            (WorldKind::Attic, "portal_attic")
        ]
    );

    let maps = "maps/town.tmx";
    let to = r#"<property name="to" value="arena"/>"#;
    for (bad, reason) in [
        ("", "needs a string property `to`"),
        (
            r#"<property name="to" type="int" value="1"/>"#,
            "needs a string property `to`",
        ),
        (
            r#"<property name="to" value="cellar"/>"#,
            r#"`to` must be "town", "arena" or "attic", not "cellar""#,
        ),
    ] {
        let dir = data_copy();
        replace(dir.path(), maps, to, bad);
        let errors = load(dir.path()).unwrap_err();
        let error = errors
            .iter()
            .find(|e| e.field == "portal" && e.file == maps);
        let error = error.unwrap_or_else(|| panic!("{bad:?}: {errors:#?}"));
        assert_eq!(error.reason, reason);
    }
    let sprite = r#"value="portal_attic""#;
    assert_rejects(maps, sprite, r#"value="nothing""#, "portals[1].sprite");
    // It would lead nowhere.
    let home = r#"value="town""#;
    assert_rejects(maps, r#"value="attic""#, home, "portals[1].to");
}

#[test]
fn a_map_has_one_spawn() {
    let spawn = r#"  <object id="1" name="spawn" x="588" y="606">
   <point/>
  </object>
"#;
    assert_rejects("maps/town.tmx", spawn, &spawn.repeat(2), "spawn");
    assert_rejects("maps/town.tmx", spawn, "", "spawn");
}

/// The renderer lays it side by side over the whole view, and a speck would take thousands of them.
#[test]
fn a_backdrop_covers_at_least_a_tile() {
    for (size, fits) in [
        ((24, 24), true),
        ((23, 24), false),
        ((24, 23), false),
        ((1, 1), false),
    ] {
        let dir = placeholders();
        add_sprite(&dir, "moss.png", size, BLUE);
        let town = "maps/town.tmx";
        replace(dir.path(), town, "\"floor_lawn\"", "\"moss\"");
        let errors = load(dir.path()).err().unwrap_or_default();
        assert_eq!(errors.is_empty(), fits, "{size:?}: {errors:#?}");
        if let Some(error) = errors.first() {
            assert_eq!((&*error.file, &*error.field), (town, "backdrop"));
        }
    }
    // It is the size on the screen that counts, not that of the file.
    let dir = placeholders();
    add_sprite(&dir, "moss.png", (12, 12), BLUE);
    add_sprite(&dir, "moss@8x.png", (96, 96), BLUE);
    replace(dir.path(), "maps/town.tmx", "\"floor_lawn\"", "\"moss\"");
    let errors = load(dir.path()).err().unwrap_or_default();
    assert_eq!(errors.len(), 1, "{errors:#?}");
}

/// Nothing is drawn under it, so there would be a black hole.
#[test]
fn a_floor_is_not_see_through() {
    let glass = Rgba([0, 0, 255, 254]);
    let town = "maps/town.tmx";
    for (file, size) in [
        ("floor_tile.png", (24, 24)),
        ("floor_tile@8x.png", (192, 192)),
        ("wall_kitchen.png", (24, 24)),
        ("wall_kitchen.top.png", (24, 24)),
    ] {
        let dir = placeholders();
        add_sprite(&dir, file, size, glass);
        let errors = load(dir.path()).map(drop).expect_err(file);
        assert_eq!(errors.len(), 1, "{file}: {errors:#?}");
        assert_eq!((&*errors[0].file, &*errors[0].field), (town, "floor"));
        let name = file.split(['@']).next().unwrap().trim_end_matches(".png");
        assert!(errors[0].reason.contains(name), "{errors:#?}");
    }
}

#[test]
fn a_backdrop_is_not_see_through() {
    let dir = placeholders();
    add_sprite(&dir, "moss.png", (24, 24), Rgba([0, 0, 255, 254]));
    let town = "maps/town.tmx";
    replace(dir.path(), town, "\"floor_lawn\"", "\"moss\"");
    let errors = load(dir.path())
        .map(drop)
        .expect_err("the void shines through");
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert_eq!((&*errors[0].file, &*errors[0].field), (town, "backdrop"));
}

#[test]
fn empty_floor_needs_a_backdrop() {
    let arena = "maps/arena.tmx";
    let dir = data_copy();
    // The first tile of the floor.
    let floor = "<data encoding=\"csv\">\n1,1,";
    let hole = "<data encoding=\"csv\">\n1,0,";
    replace(dir.path(), arena, floor, hole);
    let backdrop = |sprite: &str| format!("<property name=\"backdrop\" value=\"{sprite}\"/>");
    let none = "<!-- no backdrop -->";
    replace(dir.path(), arena, &backdrop("floor_wood"), none);
    let errors = load(dir.path()).expect_err("there is nothing to walk on");
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert_eq!(errors[0].file, arena);
    assert_eq!(errors[0].field, "floor");
    assert!(errors[0].reason.contains("tile (1, 0)"), "{errors:#?}");
    assert!(errors[0].reason.contains("backdrop"), "{errors:#?}");

    replace(dir.path(), arena, none, &backdrop("floor_tile"));
    let map = &load(dir.path()).unwrap().maps["arena"];
    assert_eq!(map.backdrop.as_deref(), Some("floor_tile"));
    let row = [0, 1, 2].map(|x| map.name(uvec2(x, 0)));
    assert_eq!(row, ["floor_wood", "", "floor_wood"]);
    assert!(!map.is_solid(ivec2(1, 0)));

    let [from, to] = ["floor_tile", "no_such_floor"].map(backdrop);
    replace(dir.path(), arena, &from, &to);
    let errors = load(dir.path()).unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert_eq!(errors[0].field, "backdrop");
}

/// The same floor on both sides, so there is nothing to see of where the map ends.
#[test]
fn the_floor_of_the_arena_goes_on_beyond_the_map() {
    let map = &load(Path::new("../data")).unwrap().maps["arena"];
    let backdrop = map.backdrop.as_ref().expect("the void is black");
    let floor = |number: &u16| &map.names[usize::from(*number)] == backdrop;
    assert!(map.tiles.iter().all(floor));
}

#[test]
fn props_are_placed_like_decals() {
    let arena = "maps/arena.tmx";
    let decal = r#"name="decal" x="480" y="480""#;
    // Unlike a decal, it may stand beyond the edge of the map.
    let prop = r#"name="prop" x="60" y="-36""#;
    let map = &load_with(arena, decal, prop).unwrap().maps["arena"];
    assert_eq!(map.props, Picture::sorted([(vec2(2.5, -1.5), "rug")]));
    assert_eq!(map.decals, []);

    let nowhere = r#"name="prop" x="60" y="nan""#;
    assert_rejects(arena, decal, nowhere, "props[0].y");
    let nothing = r#"name="prop" x="60" y="60"><point/></object><object id="3" "#;
    let nothing = &format!("{nothing}{decal}");
    assert_rejects(arena, decal, nothing, "props[0]");
    let dir = data_copy();
    replace(dir.path(), arena, decal, prop);
    replace(
        dir.path(),
        arena,
        r#"value="rug""#,
        r#"value="no_such_thing""#,
    );
    assert_eq!(load(dir.path()).unwrap_err()[0].field, "props[0]");
}

/// The arena with these objects added, and with pictures for a cabinet.
fn arena_with(objects: &str) -> TempDir {
    let dir = placeholders();
    add_sprite(&dir, "cabinet.png", (24, 24), BLUE);
    add_sprite(&dir, "cabinet.top.png", (144, 96), BLUE);
    let end = " </objectgroup>";
    replace(dir.path(), ARENA, end, &format!("{objects}{end}"));
    dir
}

const ARENA: &str = "maps/arena.tmx";

/// An obstacle of `size` points at `place`.
fn block([x, y]: [&str; 2], [width, height]: [&str; 2]) -> String {
    format!(
        r#"<object id="9" name="block" x="{x}" y="{y}" width="{width}" height="{height}">
   <properties><property name="sprite" value="cabinet"/></properties>
  </object>
"#
    )
}

#[test]
fn a_block_takes_whole_tiles_of_the_map() {
    // The second one is above the first, and as large as one may be.
    let blocks = [
        block(["240", "192"], ["144", "96"]),
        block(["480", "24"], ["192", "192"]).replace("cabinet", "chest"),
    ];
    let dir = arena_with(&blocks.concat());
    add_sprite(&dir, "chest.png", (24, 24), BLUE);
    add_sprite(&dir, "chest.top.png", (192, 192), BLUE);
    let map = &load(dir.path()).unwrap().maps["arena"];
    let places = map.blocks.iter().map(|b| (b.corner, b.size));
    let places: Vec<_> = places.collect();
    let cabinet = (uvec2(10, 8), uvec2(6, 4));
    assert_eq!(places, [(uvec2(20, 1), uvec2(8, 8)), cabinet]);

    let cabinet = map.blocks[1];
    assert_eq!(map.names[usize::from(cabinet.name)], "cabinet");
    let covered = |tile: &UVec2| map.is_block(*tile) && map.is_solid(tile.as_ivec2());
    assert_eq!(cabinet.tiles().filter(covered).count(), 24);
    let all = map.tiles.iter().filter(|number| **number == BLOCK).count();
    assert_eq!(all, 24 + 64);
    for beside in [ivec2(9, 8), ivec2(16, 8), ivec2(10, 7), ivec2(10, 12)] {
        assert!(!map.is_solid(beside), "{beside}");
    }
}

#[test]
fn a_block_that_cannot_be_there_is_refused() {
    // A wall on the second tile of the map.
    let first = "name=\"walls\" width=\"40\" height=\"40\">\n  <data encoding=\"csv\">\n0,";
    let wall = format!("{first}11,");
    let cabinet = block(["240", "192"], ["144", "96"]);
    let on_tiles = "must begin and end at the edges of tiles";
    let sides = "must have from 1 to 8 tiles each way";
    let beyond = "reaches beyond the map";
    for (place, size, reason) in [
        (["241", "192"], ["144", "96"], on_tiles),
        (["240", "180"], ["144", "96"], on_tiles),
        (["240", "192"], ["140", "96"], on_tiles),
        (["240", "192"], ["144", "96.5"], on_tiles),
        (["nan", "192"], ["144", "96"], on_tiles),
        (["inf", "192"], ["144", "96"], on_tiles),
        (["240", "192"], ["216", "96"], sides),
        (["240", "192"], ["144", "216"], sides),
        (["240", "192"], ["0", "96"], sides),
        (["240", "192"], ["144", "-24"], sides),
        (["-24", "192"], ["144", "96"], beyond),
        (["240", "-96"], ["144", "96"], beyond),
        (["840", "192"], ["144", "96"], beyond),
        (["240", "888"], ["144", "96"], beyond),
        (["1e30", "192"], ["144", "96"], beyond),
        (["0", "0"], ["48", "24"], "is on a wall or another block"),
        (
            ["360", "264"],
            ["48", "48"],
            "is on a wall or another block",
        ),
    ] {
        let dir = arena_with(&[cabinet.clone(), block(place, size)].concat());
        replace(dir.path(), ARENA, &format!("{first}0,"), &wall);
        let errors = load(dir.path()).map(drop).expect_err(reason);
        assert_eq!(errors.len(), 1, "{place:?}, {size:?}: {errors:#?}");
        let ContentError {
            file,
            field,
            reason: said,
        } = &errors[0];
        assert_eq!((&**file, &**field), (ARENA, "blocks[1]"));
        assert!(said.contains(reason), "{place:?}, {size:?}: {said}");
    }
}

#[test]
fn a_block_has_pictures_that_hide_the_floor() {
    let cabinet = block(["240", "192"], ["144", "96"]);
    let refused = |change: &dyn Fn(&TempDir), field: &str| {
        let dir = arena_with(&cabinet);
        change(&dir);
        let errors = load(dir.path()).map(drop).expect_err(field);
        assert_eq!(errors.len(), 1, "{errors:#?}");
        assert_eq!((&*errors[0].file, &*errors[0].field), (ARENA, field));
    };
    let named = r#"<property name="sprite" value="cabinet"/>"#;
    for other in [
        "",
        r#"<property name="sprite" type="int" value="1"/>"#,
        r#"<property name="sprite" value=""/>"#,
    ] {
        let change = |dir: &TempDir| replace(dir.path(), ARENA, named, other);
        refused(&change, "blocks[0]");
    }
    let unknown = r#"<property name="sprite" value="nothing"/>"#;
    let change = |dir: &TempDir| replace(dir.path(), ARENA, named, unknown);
    refused(&change, "blocks");
    // No floor is drawn under it, so there would be a black hole.
    for (file, size) in [("cabinet.png", (24, 24)), ("cabinet.top.png", (144, 96))] {
        let change = |dir: &TempDir| add_sprite(dir, file, size, Rgba([0, 0, 255, 254]));
        refused(&change, "blocks");
    }
}

/// Its pictures are stretched over its tiles, so those of another size would be out of shape.
#[test]
fn a_block_has_pictures_of_its_size() {
    let cabinet = block(["240", "192"], ["144", "96"]);
    let errors = |objects: &str, change: &dyn Fn(&TempDir)| {
        let dir = arena_with(objects);
        change(&dir);
        let errors = load(dir.path()).map(drop).err().unwrap_or_default();
        let errors = errors.into_iter().map(|error| {
            assert_eq!((&*error.file, &*error.field), (ARENA, "blocks"));
            error.reason
        });
        Vec::from_iter(errors)
    };
    let sized = |file: &'static str, size| move |dir: &TempDir| add_sprite(dir, file, size, BLUE);
    let nothing = |_: &TempDir| {};
    assert_eq!(errors(&cabinet, &nothing), [""; 0]);

    let bare = |dir: &TempDir| fs::remove_file(dir.path().join("sprites/cabinet.top.png")).unwrap();
    assert_eq!(
        errors(&cabinet, &bare),
        [r#"unknown sprite "cabinet.top", the top of a block"#]
    );
    // A tile too many and too few, and right but for the last point.
    for (width, height) in [(168, 96), (144, 72), (143, 96), (24, 24)] {
        let expected = format!(
            "cabinet.top.png is {width}×{height}, but the block at tile (10, 8) has 6×4 tiles \
             and needs 144×96"
        );
        let change = sized("cabinet.top.png", (width, height));
        assert_eq!(errors(&cabinet, &change), [expected]);
    }
    for (width, height) in [(48, 24), (24, 96), (12, 12)] {
        let expected =
            format!("cabinet.png is {width}×{height}, but the side of a block needs 24×24");
        let change = sized("cabinet.png", (width, height));
        assert_eq!(errors(&cabinet, &change), [expected]);
    }
    // It is the size on the screen that counts, not that of the file.
    let detailed = |dir: &TempDir| add_sprite(dir, "cabinet.top@4x.png", (576, 384), BLUE);
    assert_eq!(errors(&cabinet, &detailed), [""; 0]);

    // One of another size needs another name. However many there are, they are one mistake.
    let others = ["480", "600", "720"].map(|x| block([x, "192"], ["96", "144"]));
    let other =
        "cabinet.top.png is 144×96, but the block at tile (20, 8) has 4×6 tiles and needs 96×144";
    assert_eq!(errors(&(others.concat() + &cabinet), &nothing), [other]);
}

/// The tiles under it do not turn with it.
#[test]
fn a_block_is_not_turned() {
    let cabinet = block(["240", "192"], ["144", "96"]);
    let turned = |by: &str| cabinet.replace(" width=", &format!(" rotation=\"{by}\" width="));
    for by in ["90", "-0.5", "360", "nan"] {
        let dir = arena_with(&(cabinet.replace("240", "480") + &turned(by)));
        let errors = load(dir.path()).map(drop).expect_err(by);
        assert_eq!(errors.len(), 1, "{by}: {errors:#?}");
        assert_eq!((&*errors[0].file, &*errors[0].field), (ARENA, "blocks[1]"));
        assert_eq!(errors[0].reason, "must not be turned");
    }
    load(arena_with(&turned("0")).path()).unwrap();
}

/// It lies over the world as a grid, so every tile has to show a whole part of it.
#[test]
fn a_floor_is_made_of_whole_tiles() {
    let town = "maps/town.tmx";
    for (size, fits) in [
        ((24, 24), true),
        ((48, 96), true),
        ((96, 96), true),
        ((240, 24), true),
        ((36, 24), false),
        ((24, 100), false),
        ((12, 12), false),
        ((95, 96), false),
    ] {
        let dir = placeholders();
        add_sprite(&dir, "floor_tile.png", size, BLUE);
        let errors = load(dir.path()).map(drop).err().unwrap_or_default();
        assert_eq!(errors.is_empty(), fits, "{size:?}: {errors:#?}");
        if let [error, others @ ..] = &errors[..] {
            assert_eq!(others, [], "{size:?}");
            assert_eq!((&*error.file, &*error.field), (town, "floor"));
            let (width, height) = size;
            let reason = format!(
                "floor_tile.png is {width}×{height}, but a floor needs whole tiles of 24×24"
            );
            assert_eq!(error.reason, reason);
        }
    }
}

/// The renderer looks no further than that for what lies or stands at the edge of the screen.
#[test]
fn a_picture_on_a_map_is_not_too_large() {
    let errors = |map: &str, sprite: &str, size| {
        let dir = placeholders();
        add_sprite(&dir, "moss.png", size, BLUE);
        replace(dir.path(), map, &format!("{sprite:?}"), "\"moss\"");
        let errors = load(dir.path()).map(drop).err().unwrap_or_default();
        let errors = errors.into_iter().map(|e| (e.file, e.field, e.reason));
        Vec::from_iter(errors)
    };
    let town = "maps/town.tmx";
    // In the town, 10 other pictures come before this mat, and 38 before this animal.
    for (sprite, field) in [("mat_round", "decals[10]"), ("hedgehog", "props[38]")] {
        for size in [(288, 288), (288, 1), (24, 288)] {
            assert_eq!(errors(town, sprite, size), [], "{sprite} of {size:?}");
        }
        for (width, height) in [(289, 24), (24, 289), (912, 912)] {
            let reason =
                format!("moss.png is {width}×{height}, but no side may be longer than 288");
            let expected = (town.to_owned(), field.to_owned(), reason);
            assert_eq!(errors(town, sprite, (width, height)), [expected]);
        }
    }
    // The rug is as large as the circle of the arena, which is 36 tiles wide.
    assert_eq!(errors(ARENA, "rug", (48 * 24, 48 * 24)), []);
    let large = errors(ARENA, "rug", (48 * 24 + 1, 24));
    assert_eq!(large.len(), 1, "{large:#?}");
    assert_eq!((&*large[0].0, &*large[0].1), (ARENA, "decals[0]"));
}

/// The list of a map is sorted to find them, but they cover each other as in the file.
#[test]
fn pictures_keep_the_order_of_the_file() {
    let dir = data_copy();
    let town = &load(dir.path()).unwrap().maps["town"];
    let text = fs::read_to_string(dir.path().join("maps/town.tmx")).unwrap();
    for (kind, pictures) in [("decal", &town.decals), ("prop", &town.props)] {
        assert!(Picture::are_sorted(pictures));
        let mut laid: Vec<_> = pictures.iter().collect();
        laid.sort_by_key(|picture| picture.order);
        let names: Vec<_> = laid.iter().map(|picture| &*picture.sprite).collect();
        let kind = format!("name=\"{kind}\"");
        let in_file = text.split(&kind).skip(1).map(|object| {
            let (_, name) = object.split_once("name=\"sprite\" value=\"").unwrap();
            name.split('"').next().unwrap()
        });
        assert_eq!(names, Vec::from_iter(in_file));
        assert!(names.len() > 20);
    }
    // The mat before the door covers the end of the runner, though it lies further up.
    let of = |name: &str| {
        let decals = town.decals.iter().filter(|p| p.sprite == name);
        Vec::from_iter(decals.map(|p| (p.order, p.pos.y)))
    };
    let (runner, mat) = (of("runner"), of("mat_portal"));
    let covers = |(a, _): &(u32, f32)| runner.iter().all(|(b, _)| a > b);
    assert!(mat.iter().all(covers), "{runner:?} {mat:?}");
    assert!(mat[0].1 < runner[0].1, "{runner:?} {mat:?}");
}

#[test]
fn bundle_survives_the_wire() {
    let bundle = load(Path::new("../data")).unwrap();
    let bytes = postcard::to_stdvec(&bundle).unwrap();
    assert_eq!(postcard::from_bytes::<Bundle>(&bytes).unwrap(), bundle);
}

#[test]
fn reports_every_error_at_once() {
    let dir = data_copy();
    replace(dir.path(), "patterns.ron", "speed: 4.0", "speed: 9.0");
    replace(dir.path(), "rules.ron", "radius: 0.3", "radius: 0.5");
    let errors = load(dir.path()).unwrap_err();
    assert_eq!(errors.len(), 2, "{errors:#?}");
}

#[test]
fn map_circle_and_walls_block() {
    let maps = load(Path::new("../data")).unwrap().maps;
    let m = maps["arena"].clone();
    let (c, r) = m.circle.unwrap();
    assert!(!m.blocked(c, 0.3));
    assert!(m.blocked(c + vec2(r - 0.2, 0.0), 0.3));
    assert!(!m.blocked(m.spawn, 0.3));
    assert_eq!(m.decals, Picture::sorted([(c, "rug")]));
}

// --- Sprites ---

const RED: Rgba<u8> = Rgba([255, 0, 0, 255]);
const BLUE: Rgba<u8> = Rgba([0, 0, 255, 255]);

/// The shipped content without the detailed sprites.
fn placeholders() -> TempDir {
    let dir = data_copy();
    for entry in fs::read_dir(dir.path().join("sprites")).unwrap() {
        let path = entry.unwrap().path();
        if path.to_str().unwrap().contains('@') {
            fs::remove_file(path).unwrap();
        }
    }
    dir
}

fn add_sprite(dir: &TempDir, file: &str, (width, height): (u32, u32), colour: Rgba<u8>) {
    let path = dir.path().join("sprites").join(file);
    let sprite = RgbaImage::from_pixel(width, height, colour);
    sprite.save(path).unwrap();
}

fn pages(bundle: &Bundle) -> Vec<RgbaImage> {
    let pages = bundle.pages.iter().map(|page| {
        let strips = page.strips.iter();
        let strips = strips.map(|file| image::load_from_memory(file).unwrap().to_rgba8());
        // One below the other.
        let together = |page: RgbaImage, strip: RgbaImage| {
            let (width, height) = (page.width(), page.height() + strip.height());
            let pixels = [page.into_raw(), strip.into_raw()].concat();
            RgbaImage::from_raw(width, height, pixels).unwrap()
        };
        strips.reduce(together).unwrap()
    });
    pages.collect()
}

/// The file that a sprite is taken from.
fn source(name: &str, sprite: &Sprite) -> RgbaImage {
    let file = match sprite.density {
        1 => format!("{name}.png"),
        density => format!("{name}@{density}x.png"),
    };
    let source = image::open(format!("../data/sprites/{file}")).unwrap();
    source.to_rgba8()
}

/// How much the colours differ where they can be seen, on average and of 255.
fn difference<'a>(pixels: impl Iterator<Item = (&'a Rgba<u8>, &'a Rgba<u8>)>) -> f64 {
    let (mut sum, mut weight) = (0.0, 0.0);
    for (a, b) in pixels {
        let alpha = f64::from(a[3]) / 255.0;
        let colours = (0..3).map(|i| f64::from(a[i].abs_diff(b[i])));
        sum += colours.sum::<f64>() / 3.0 * alpha;
        weight += alpha;
    }
    sum / f64::max(weight, 1.0)
}

#[test]
fn pages_hold_every_sprite_with_its_edge_repeated() {
    let bundle = load(Path::new("../data")).unwrap();
    let pages = pages(&bundle);
    let files = fs::read_dir("../data/sprites").unwrap();
    let names = files.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let placeholders = names.filter(|name| name.ends_with(".png") && !name.contains('@'));
    assert_eq!(bundle.sprites.len(), placeholders.count());
    let items = bundle.content.items.values();
    let icons: Vec<_> = items.map(|item| &item.sprite).collect();
    for (name, sprite) in &bundle.sprites {
        let padding = if sprite.density == 1 { 2 } else { 8 };
        let source = source(name, sprite);
        let [x, y, w, h] = sprite.rect.map(u32::from);
        assert_eq!(source.dimensions(), (w, h), "{name}");
        // Otherwise a pixel of a smaller level would be mixed from two sprites.
        assert!(sprite.density == 1 || (x % 8, y % 8) == (0, 0), "{name}");
        let places = (0..h + 2 * padding).flat_map(|j| (0..w + 2 * padding).map(move |i| (i, j)));
        let both = places.map(|(i, j)| {
            let inside = source.get_pixel(
                i.saturating_sub(padding).min(w - 1),
                j.saturating_sub(padding).min(h - 1),
            );
            let page = &pages[usize::from(sprite.page)];
            (inside, page.get_pixel(x + i - padding, y + j - padding))
        });
        assert!(both.clone().all(|(a, b)| a[3] == b[3]), "{name}");
        let lost = difference(both);
        let most = match sprite.density {
            1 => 0.0,
            // Many thin lines in little room, which is drawn several times smaller.
            _ if icons.contains(&name) => 5.0,
            _ => 3.0,
        };
        assert!(lost <= most, "{name} differs by {lost}");
    }
}

/// Icons are on the page of the floors, which loses a little of its colours and is much smaller for it.
/// What is small and seen on the rug keeps every colour.
#[test]
fn only_icons_lose_a_little() {
    let bundle = load(Path::new("../data")).unwrap();
    let floor = bundle.sprites["floor_wood"].page;
    let items = &bundle.content.items;
    assert!(items.len() > 20);
    for item in items.values() {
        assert_eq!(bundle.sprites[&item.sprite].page, floor, "{}", item.sprite);
    }
    for figure in [
        "loot_bag",
        "loot_bag_potion",
        "loot_bag_keepsake",
        "shot_player",
        "toy_soldier",
        // Wider than a small figure, but it is the soldier himself.
        "toy_soldier.shoot",
    ] {
        assert_ne!(bundle.sprites[figure].page, floor, "{figure}");
    }
    // The poses of a boss are large, whatever the boss is without one.
    assert_eq!(bundle.sprites["jack_box.out"].page, floor);

    // An icon that someone also shoots with is not only an icon.
    let dir = data_copy();
    replace(dir.path(), "items.ron", "\"shot_volley\"", "\"heal\"");
    let bundle = load(dir.path()).unwrap();
    assert_ne!(bundle.sprites["heal"].page, floor);
}

/// They are what the player has to see at once, and no colour of them is lost.
#[test]
fn bags_and_bullets_are_exact() {
    let bundle = load(Path::new("../data")).unwrap();
    let pages = pages(&bundle);
    for name in [
        "loot_bag",
        "loot_bag_potion",
        "loot_bag_keepsake",
        "bullet_enemy",
        "shot_player",
        "shot_volley",
    ] {
        let sprite = &bundle.sprites[name];
        let source = source(name, sprite);
        let [x, y, ..] = sprite.rect.map(u32::from);
        let page = &pages[usize::from(sprite.page)];
        for (i, j, wanted) in source.enumerate_pixels() {
            let packed = page.get_pixel(x + i, y + j);
            // What cannot be seen has no colour.
            let same = packed == wanted || (packed[3], wanted[3]) == (0, 0);
            assert!(same, "{name} at {i}, {j}: {packed:?} instead of {wanted:?}");
        }
    }
}

/// The bars are drawn with it.
#[test]
fn white_stays_white() {
    let bundle = load(Path::new("../data")).unwrap();
    let sprite = bundle.sprites["white"];
    let [x, y, w, h] = sprite.rect.map(u32::from);
    let page = &pages(&bundle)[usize::from(sprite.page)];
    let pixels = (x..x + w).flat_map(|x| (y..y + h).map(move |y| page.get_pixel(x, y)));
    assert!(pixels.clone().count() > 0);
    assert!(pixels.clone().all(|pixel| *pixel == Rgba([255; 4])));
}

/// The colour of what cannot be seen is nobody's business, but a page that loses a little of its
/// colours would mix it into the edges.
#[test]
fn figures_have_no_coloured_edge() {
    let dir = placeholders();
    let (red, blue) = (Rgba([200, 60, 50, 255]), Rgba([40, 70, 160, 255]));
    let hidden = [
        [0, 0, 0, 0],
        [255, 255, 255, 0],
        [0, 255, 0, 0],
        [255, 0, 255, 0],
    ];
    let disc = |colour, hidden| {
        RgbaImage::from_fn(480, 480, |x, y| {
            let far = (f64::from(x) - 239.5).hypot(f64::from(y) - 239.5) - 200.0;
            match far {
                ..0.0 => colour,
                0.0..1.0 => Rgba([colour[0], colour[1], colour[2], 128]),
                _ => Rgba(hidden),
            }
        })
    };
    let mut discs = Vec::new();
    for (i, hidden) in hidden.into_iter().enumerate() {
        for (name, colour) in [("red", red), ("blue", blue)] {
            let name = format!("{name}{i}");
            add_sprite(&dir, &format!("{name}.png"), (60, 60), colour);
            let file = dir.path().join(format!("sprites/{name}@8x.png"));
            disc(colour, hidden).save(file).unwrap();
            discs.push((name, colour));
        }
    }
    let bundle = load(dir.path()).unwrap();
    let pages = pages(&bundle);
    for (name, colour) in discs {
        let sprite = bundle.sprites[&name];
        let [x, y, w, h] = sprite.rect.map(u32::from);
        let page = &pages[usize::from(sprite.page)];
        for (x, y) in (x..x + w).flat_map(|x| (y..y + h).map(move |y| (x, y))) {
            let there = page.get_pixel(x, y);
            let shift = (0..3).map(|i| there[i].abs_diff(colour[i])).max().unwrap();
            assert!(
                there[3] == 0 || shift <= 10,
                "{name}: {there:?} at {x}, {y}"
            );
        }
    }
}

#[test]
fn detailed_file_replaces_the_placeholder() {
    let dir = placeholders();
    add_sprite(&dir, "toy_soldier@2x.png", (42, 48), RED);
    add_sprite(&dir, "toy_soldier@8x.png", (168, 192), BLUE);
    add_sprite(&dir, "wall_house.top@4x.png", (96, 96), RED);
    let bundle = load(dir.path()).unwrap();
    let pages = pages(&bundle);
    for (name, density, size, colour) in [
        ("toy_soldier", 8, vec2(21.0, 24.0), BLUE),
        ("wall_house.top", 4, vec2(24.0, 24.0), RED),
    ] {
        let sprite = bundle.sprites[name];
        assert_eq!((sprite.density, sprite.size()), (density, size));
        let [x, y, ..] = sprite.rect.map(u32::from);
        let there = pages[usize::from(sprite.page)].get_pixel(x, y);
        assert!(
            difference([(&colour, there)].into_iter()) <= 1.0,
            "{there:?}"
        );
    }
    assert_eq!(bundle.sprites["plush_king"].density, 1);
    assert!(bundle.sprites.keys().all(|name| !name.contains('@')));
}

#[test]
fn wrong_size_or_density_is_named() {
    for (file, size, expected) in [
        ("toy_soldier@3x.png", (63, 72), "168×192"),
        ("toy_soldier@1x.png", (21, 24), "168×192"),
        ("toy_soldier@.png", (168, 192), "168×192"),
        ("toy_soldier@8x.png", (167, 192), "168×192"),
        ("toy_soldier@2x.png", (168, 192), "42×48"),
        ("toy_dog@8x.png", (168, 192), "21×24"),
        ("toy_dog@3x.png", (168, 192), "@8x"),
    ] {
        let dir = placeholders();
        // That there is a good one does not make a bad one good.
        add_sprite(&dir, "toy_soldier@4x.png", (84, 96), BLUE);
        add_sprite(&dir, file, size, RED);
        let errors = load(dir.path()).map(drop).expect_err(file);
        assert_eq!(errors.len(), 1, "{errors:#?}");
        assert_eq!(errors[0].file, format!("sprites/{file}"));
        assert!(errors[0].reason.contains(expected), "{}", errors[0].reason);
    }
}

#[test]
fn only_png_files_count() {
    let dir = data_copy();
    let clean = load(dir.path()).unwrap();
    for file in [".DS_Store", "toy_soldier@8x.psd", "notes"] {
        fs::write(dir.path().join("sprites").join(file), "no picture").unwrap();
    }
    assert!(load(dir.path()).unwrap() == clean);
}

/// Every client downloads the pages before it can walk.
#[test]
fn pages_are_smaller_than_the_files_they_are_made_from() {
    let dir = Path::new("../data/sprites");
    let bundle = load(Path::new("../data")).unwrap();
    let sources = bundle.sprites.iter().map(|(name, sprite)| {
        let file = match sprite.density {
            1 => format!("{name}.png"),
            density => format!("{name}@{density}x.png"),
        };
        fs::metadata(dir.join(file)).unwrap().len()
    });
    let sources: u64 = sources.sum();
    let strips = bundle.pages.iter().flat_map(|page| &page.strips);
    let pages: usize = strips.map(Vec::len).sum();
    assert!(
        pages as u64 <= sources * 2 / 5,
        "{pages} bytes of pages from {sources} bytes of sprites"
    );
}

/// The only map that needs the page of each of these sprites.
fn places<'a>(bundle: &'a Bundle, names: &[&str]) -> Vec<Option<&'a str>> {
    let places = names.iter().map(|name| {
        let page = bundle.sprites[*name].page;
        bundle.pages[usize::from(page)].map.as_deref()
    });
    places.collect()
}

/// The game holds only the pages of the place where the player is.
#[test]
fn what_only_one_map_names_is_on_its_own_pages() {
    let bundle = load(Path::new("../data")).unwrap();
    let town = [
        "floor_lawn",
        "floor_lawn_b",
        "floor_tile",
        "wall_house",
        "wall_house.top",
        "yard_tree",
        "yard_flower",
        "sheet_big",
        "lamp_glow",
    ];
    assert_eq!(places(&bundle, &town), [Some("town"); 9]);
    assert_eq!(places(&bundle, &["rug"]), [Some("arena")]);
    let common = [
        // On both maps.
        "floor_wood",
        // Named by the tables: a class, enemies and the looks of them, items, shots and patterns.
        "toy_soldier",
        "windup_mouse",
        "windup_mouse.still",
        "jack_box.out",
        "musket",
        "pot_hp",
        "shot_volley",
        "bullet_enemy",
        // By nobody but the interface.
        "heal",
    ];
    assert_eq!(places(&bundle, &common), [None; 10]);
    for sprite in OwnSprite::ALL {
        assert_eq!(places(&bundle, &[sprite.name()]), [None], "{sprite:?}");
    }
}

/// On the page of a map, it would be missing wherever else it is drawn.
#[test]
fn what_is_needed_elsewhere_too_is_on_a_common_page() {
    let place = |name: &str, sprite: &str| {
        let dir = placeholders();
        replace(
            dir.path(),
            "maps/arena.tmx",
            "\"rug\"",
            &format!("{name:?}"),
        );
        let bundle = load(dir.path()).unwrap();
        places(&bundle, &[sprite])[0].map(str::to_owned)
    };
    assert_eq!(place("rug", "rug").as_deref(), Some("arena"));
    // Another map, the code, and the tables: a class, an enemy, one of its looks, an item, what is
    // shot with it, and a pattern.
    for name in [
        "floor_tile",
        "portal",
        "digit_7",
        "loot_bag_keepsake",
        "toy_soldier",
        "plush_king",
        "jack_box.box",
        "musket",
        "shot_player",
        "bullet_enemy",
    ] {
        assert_eq!(place(name, name), None, "{name}");
    }
    // Nobody names it any more.
    assert_eq!(place("floor_tile", "rug"), None);
}

/// With its padding, a larger one would not fit into the 4096 pixels that every browser has.
#[test]
fn a_sprite_that_is_too_large_for_a_texture_is_refused_by_name() {
    for (size, fits) in [
        ((4080, 8), true),
        ((8, 4080), true),
        ((4081, 8), false),
        ((8, 4081), false),
    ] {
        let dir = placeholders();
        add_sprite(&dir, "long.png", size, RED);
        let errors = match load(dir.path()) {
            Ok(bundle) => {
                let sizes = pages(&bundle);
                let sides = sizes.iter().map(|page| page.width().max(page.height()));
                assert!(sides.max() <= Some(4096), "{size:?}");
                Vec::new()
            }
            Err(errors) => errors,
        };
        assert_eq!(errors.is_empty(), fits, "{size:?}: {errors:#?}");
        if let [error] = &errors[..] {
            assert_eq!(error.file, "sprites/long.png");
            assert!(error.reason.contains("4080"), "{}", error.reason);
        }
    }
}

#[test]
fn sprites_that_would_fill_the_graphics_card_are_refused() {
    let dir = placeholders();
    for i in 0..4 {
        let path = dir.path().join("sprites").join(format!("huge{i}.png"));
        image::GrayImage::new(4080, 4080).save(path).unwrap();
    }
    let errors = load(dir.path()).err();
    let errors = errors.expect("the sprites are accepted");
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert_eq!(errors[0].file, "sprites");
    assert!(errors[0].reason.contains("pixels"), "{}", errors[0].reason);
}

#[test]
fn a_huge_sprite_gets_its_own_page() {
    let dir = data_copy();
    add_sprite(&dir, "rug@4x.png", (3648, 3648), RED);
    let bundle = load(dir.path()).unwrap();
    let rug = bundle.sprites["rug"];
    assert_eq!((rug.density, rug.rect), (4, [8, 8, 3648, 3648]));
    let page = &pages(&bundle)[usize::from(rug.page)];
    assert_eq!(page.dimensions(), (3664, 3664));
    let others = bundle.sprites.iter().filter(|(name, _)| *name != "rug");
    for (name, sprite) in others {
        assert_ne!(sprite.page, rug.page, "{name}");
    }
}

/// What is empty takes as much memory as the rest.
#[test]
fn little_of_a_page_is_empty() {
    let bundle = load(Path::new("../data")).unwrap();
    for (number, page) in pages(&bundle).iter().enumerate() {
        let sprites = bundle.sprites.iter();
        let there = sprites.filter(|(_, sprite)| usize::from(sprite.page) == number);
        let filled = there.clone().map(|(_, sprite)| {
            let padding = if sprite.density == 1 { 2 } else { 8 };
            let [_, _, w, h] = sprite.rect.map(u32::from);
            (w + 2 * padding) * (h + 2 * padding)
        });
        let share = f64::from(filled.sum::<u32>()) / f64::from(page.width() * page.height());
        let (tallest, _) = there.max_by_key(|(_, sprite)| sprite.rect[3]).unwrap();
        assert!(
            share >= 0.75,
            "page {number} is filled to {share:.2}. Its sprites stand on shelves, the tallest \
             first, and one that is much taller than the next ones leaves its shelf empty. The \
             tallest is {tallest:?}: make it smaller, or lower `HUGE` in content/src/atlas.rs \
             below its longer side, and it gets a page of its own"
        );
    }
}

#[test]
fn a_page_ends_with_its_last_sprites() {
    let dir = placeholders();
    // As wide as nothing else, and as high.
    add_sprite(&dir, "a.png", (2048, 8), RED);
    add_sprite(&dir, "b.png", (8, 2048), RED);
    let bundle = load(dir.path()).unwrap();
    for (number, page) in pages(&bundle).iter().enumerate() {
        let sprites = bundle.sprites.values();
        let there = sprites.filter(|sprite| usize::from(sprite.page) == number);
        let ends = there.map(|sprite| {
            let [x, y, w, h] = sprite.rect.map(u32::from);
            (x + w, y + h)
        });
        let right = ends.clone().map(|end| end.0).max().unwrap();
        let bottom = ends.map(|end| end.1).max().unwrap();
        // With nothing but their padding.
        let (width, height) = page.dimensions();
        assert!((right + 2..right + 18).contains(&width), "{width}");
        assert!((bottom + 2..bottom + 18).contains(&height), "{height}");
    }

    // Two of them fit neither beside nor below each other.
    add_sprite(&dir, "c.png", (2048, 2048), RED);
    add_sprite(&dir, "d.png", (2048, 2048), RED);
    let errors = load(dir.path()).unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert!(errors[0].reason.contains("4096×4096"), "{errors:#?}");
}
