//! Experience, levels and the growth that comes with them. Every number is in `LevelRules` and in
//! the class of the character.

use rand::RngExt;
use rand_pcg::Pcg32;

use crate::character::Character;
use crate::defs::{ClassDef, Content, LevelRules, Stat, Stats};

/// The experience that it takes to leave `level`. None at the last level and above it.
pub fn xp_to_leave(level: u8, rules: &LevelRules) -> Option<u32> {
    let steps = u32::from(level.saturating_sub(1));
    (level < rules.max).then(|| {
        rules
            .xp_first
            .saturating_add(rules.xp_step.saturating_mul(steps))
    })
}

/// What an enemy that is worth `price` gives to a player of `level`.
pub fn kill_xp(price: u32, prize: bool, level: u8, rules: &LevelRules) -> u32 {
    let Some(need) = xp_to_leave(level, rules) else {
        return 0;
    };
    let share = if prize {
        rules.prize_share
    } else {
        rules.kill_share
    };
    // The cast rounds down. At least 1 of anything that has a price.
    let most = (share * need as f32) as u32;
    price.min(most.max(1))
}

/// Gives experience and, with it, levels and stats. Returns the new level if it has grown.
///
/// A character of a class that the data lacks learns up to the end of its level and stays there.
pub fn gain(c: &mut Character, xp: u32, content: &Content, random: &mut Pcg32) -> Option<u8> {
    let rules = &content.rules.levels;
    let class = content.classes.get(&c.class);
    let before = c.level;
    c.xp = c.xp.saturating_add(xp);
    while let Some(need) = xp_to_leave(c.level, rules) {
        if c.xp < need {
            break;
        }
        let Some(class) = class else {
            c.xp = need;
            break;
        };
        c.xp -= need;
        c.level += 1;
        grow(&mut c.base, class, random);
    }
    if xp_to_leave(c.level, rules).is_none() {
        c.xp = 0;
    }
    (c.level > before).then_some(c.level)
}

/// Brings the level into `1..=max`, and the experience at the last level to 0.
pub fn mend(c: &mut Character, rules: &LevelRules) {
    c.level = c.level.clamp(1, rules.max);
    if c.level == rules.max {
        c.xp = 0;
    }
}

/// What one level adds. Every stat takes its roll, so that potions do not shift the dice.
fn grow(base: &mut Stats, class: &ClassDef, random: &mut Pcg32) {
    for stat in Stat::ALL {
        let (from, to) = class.grow.get(stat);
        let roll = random.random_range(from..=to);
        let cap = class.cap.get(stat);
        let value = base.get_mut(stat);
        if *value < cap {
            *value = value.saturating_add(roll).min(cap);
        }
    }
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;
    use rand_pcg::Pcg32;

    use super::*;
    use crate::defs::ClassId;
    use crate::testkit;

    /// The caps of the testkit are too low to see nineteen levels of growth.
    fn content() -> Content {
        let mut content = testkit::content();
        for class in content.classes.values_mut() {
            class.cap = Stats {
                hp: 480,
                mp: 190,
                atk: 30,
                def: 30,
                spd: 20,
                dex: 50,
                vit: 30,
                wis: 30,
            };
        }
        content
    }

    fn dice(seed: u64) -> Pcg32 {
        Pcg32::seed_from_u64(seed)
    }

    fn grown(seed: u64) -> Character {
        let mut c = testkit::soldier();
        gain(&mut c, 14_820, &content(), &mut dice(seed));
        c
    }

    #[test]
    fn every_level_takes_more_than_the_one_before() {
        let rules = testkit::rules().levels;
        let all: [(u8, Option<u32>); 6] = [
            (1, Some(60)),
            (4, Some(300)),
            (19, Some(1500)),
            (20, None),
            (0, Some(60)),
            (200, None),
        ];
        for (level, need) in all {
            assert_eq!(xp_to_leave(level, &rules), need, "level {level}");
        }
        let total: u32 = (1..=19).filter_map(|l| xp_to_leave(l, &rules)).sum();
        assert_eq!(total, 14_820);
    }

    #[test]
    fn a_kill_gives_no_more_than_a_share_of_the_level() {
        let rules = testkit::rules().levels;
        for (price, prize, level, xp) in [
            (120, true, 1, 24),
            (120, true, 4, 120),
            (40, false, 1, 4),
            (40, false, 7, 40),
            (40, false, 6, 36),
            (1, false, 1, 1),
            (0, true, 1, 0),
            (120, true, 20, 0),
        ] {
            assert_eq!(
                kill_xp(price, prize, level, &rules),
                xp,
                "{price} {prize} at {level}"
            );
        }
    }

    #[test]
    fn experience_fills_a_level_and_the_rest_goes_on() {
        let content = content();
        let mut random = dice(1);
        let mut c = testkit::soldier();
        assert_eq!(gain(&mut c, 59, &content, &mut random), None);
        assert_eq!((c.level, c.xp), (1, 59));
        assert_eq!(c.base, testkit::soldier().base);
        assert_eq!(gain(&mut c, 1, &content, &mut random), Some(2));
        assert_eq!((c.level, c.xp), (2, 0));

        let mut c = testkit::soldier();
        assert_eq!(gain(&mut c, 60 + 140 + 5, &content, &mut random), Some(3));
        assert_eq!((c.level, c.xp), (3, 5));
    }

    #[test]
    fn nineteen_levels_stay_within_the_growth_of_the_class() {
        let content = content();
        let class = &content.classes[&testkit::soldier().class];
        for seed in 0..20 {
            let c = grown(seed);
            assert_eq!((c.level, c.xp), (20, 0));
            for stat in Stat::ALL {
                let (from, to) = class.grow.get(stat);
                let start = class.base.get(stat);
                let cap = class.cap.get(stat);
                let now = c.base.get(stat);
                assert!(now >= (start + 19 * from).min(cap), "{stat:?} {now}");
                assert!(now <= (start + 19 * to).min(cap), "{stat:?} {now}");
            }
            assert!(c.base.dex >= class.base.dex + 19);
        }
    }

    #[test]
    fn one_seed_gives_one_character() {
        assert_eq!(grown(7), grown(7));
        assert_ne!(grown(7), grown(8));
    }

    /// Every stat of every level in turn: another order would make other characters of one seed.
    #[test]
    fn the_dice_are_thrown_in_a_fixed_order() {
        let mut c = testkit::soldier();
        gain(&mut c, 60 + 140, &content(), &mut dice(3));
        let expected = Stats {
            hp: 219,
            mp: 104,
            atk: 11,
            def: 10,
            spd: 11,
            dex: 12,
            vit: 11,
            wis: 12,
        };
        assert_eq!((c.level, c.base), (3, expected));
    }

    #[test]
    fn a_stat_at_its_cap_takes_its_roll_all_the_same() {
        let mut capped = testkit::soldier();
        capped.base.hp = 480;
        let mut free = testkit::soldier();
        let (mut one, mut other) = (dice(3), dice(3));
        gain(&mut capped, 60, &content(), &mut one);
        gain(&mut free, 60, &content(), &mut other);
        assert_eq!(one, other);
        assert_eq!(capped.base.wis, free.base.wis);
        assert_eq!(capped.base.hp, 480);
    }

    #[test]
    fn a_stat_above_its_cap_is_left_alone() {
        let mut c = testkit::soldier();
        c.base.atk = 30 + 3;
        gain(&mut c, 14_820, &content(), &mut dice(1));
        assert_eq!((c.level, c.base.atk), (20, 33));
    }

    #[test]
    fn no_amount_of_experience_goes_past_the_last_level() {
        let content = content();
        let mut random = dice(1);
        let mut c = testkit::soldier();
        c.xp = 5;
        assert_eq!(gain(&mut c, u32::MAX, &content, &mut random), Some(20));
        assert_eq!((c.level, c.xp), (20, 0));
        assert_eq!(gain(&mut c, u32::MAX, &content, &mut random), None);
        assert_eq!((c.level, c.xp), (20, 0));
    }

    #[test]
    fn a_level_of_an_old_save_is_brought_within_the_rules() {
        let rules = testkit::rules().levels;
        for (level, xp, mended) in [
            (0, 7, (1, 7)),
            (25, 7, (20, 0)),
            (20, 7, (20, 0)),
            (5, 7, (5, 7)),
        ] {
            let mut c = Character {
                level,
                xp,
                ..testkit::soldier()
            };
            mend(&mut c, &rules);
            assert_eq!((c.level, c.xp), mended, "level {level}");
        }
    }

    #[test]
    fn a_class_that_the_data_lacks_learns_but_does_not_grow() {
        let mut c = Character {
            class: ClassId("no_such_class".to_owned()),
            ..testkit::soldier()
        };
        let before = c.base;
        let mut random = dice(1);
        assert_eq!(gain(&mut c, 40, &content(), &mut random), None);
        assert_eq!((c.level, c.xp), (1, 40));
        assert_eq!(gain(&mut c, u32::MAX, &content(), &mut random), None);
        assert_eq!((c.level, c.xp, c.base), (1, 60, before));
        assert_eq!(random, dice(1));
    }
}
