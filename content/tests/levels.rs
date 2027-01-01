//! The numbers of levels, of growth and of what an enemy is worth are checked when they are loaded.

use std::collections::BTreeSet;
use std::path::Path;

use content::{load, validate};
use sim::defs::{Bundle, ClassDef, EnemyDefId, Stat};

fn shipped() -> Bundle {
    load(Path::new("../data")).unwrap()
}

#[track_caller]
fn assert_rejects(spoil: impl FnOnce(&mut Bundle), file: &str, field: &str) {
    let mut bundle = shipped();
    spoil(&mut bundle);
    let errors = validate::check(&bundle, &BTreeSet::new());
    assert!(
        errors.iter().any(|e| e.file == file && e.field == field),
        "no error for {file} {field}: {errors:#?}"
    );
}

fn soldier(bundle: &mut Bundle) -> &mut ClassDef {
    bundle.content.classes.values_mut().next().unwrap()
}

#[test]
fn shipped_numbers_pass() {
    assert_eq!(validate::check(&shipped(), &BTreeSet::new()), []);
}

#[test]
fn level_rules_must_be_sound() {
    assert_rejects(
        |b| b.content.rules.levels.max = 0,
        "rules.ron",
        "levels.max",
    );
    assert_rejects(
        |b| b.content.rules.levels.xp_first = 0,
        "rules.ron",
        "levels.xp_first",
    );
    assert_rejects(
        |b| b.content.rules.levels.xp_step = 0,
        "rules.ron",
        "levels.xp_step",
    );
    for share in [0.0, 1.5] {
        assert_rejects(
            |b| b.content.rules.levels.kill_share = share,
            "rules.ron",
            "levels.kill_share",
        );
    }
    assert_rejects(
        |b| b.content.rules.levels.prize_share = b.content.rules.levels.kill_share / 2.0,
        "rules.ron",
        "levels.prize_share",
    );
    assert_rejects(
        |b| b.content.rules.levels.prize_share = 1.5,
        "rules.ron",
        "levels.prize_share",
    );
    assert_rejects(
        |b| b.content.rules.levels.xp_radius = 0.0,
        "rules.ron",
        "levels.xp_radius",
    );
}

#[test]
fn growth_must_not_go_backwards() {
    assert_rejects(
        |b| soldier(b).grow.atk = (2, 1),
        "classes.ron",
        "soldier.grow.atk",
    );
}

#[test]
fn base_must_not_be_above_the_cap() {
    assert_rejects(
        |b| {
            let class = soldier(b);
            class.base.def = class.cap.def + 1;
        },
        "classes.ron",
        "soldier.cap.def",
    );
}

#[test]
fn health_cannot_be_the_main_stat() {
    assert_rejects(
        |b| soldier(b).main = Stat::Hp,
        "classes.ron",
        "soldier.main",
    );
}

#[test]
fn the_main_stat_has_the_largest_cap() {
    assert_rejects(
        |b| {
            let class = soldier(b);
            class.cap.dex = class.cap.atk;
        },
        "classes.ron",
        "soldier.main",
    );
}

#[test]
fn the_main_stat_grows_the_most() {
    for other in [(1, 1), (0, 2), (1, 2)] {
        assert_rejects(
            |b| soldier(b).grow.wis = other,
            "classes.ron",
            "soldier.main",
        );
    }
}

#[test]
fn a_boss_of_the_rounds_is_worth_something() {
    let mouse = EnemyDefId("windup_mouse".to_owned());
    assert_rejects(
        |b| b.content.enemies.get_mut(&mouse).unwrap().xp = 0,
        "enemies.ron",
        "windup_mouse.xp",
    );
}
