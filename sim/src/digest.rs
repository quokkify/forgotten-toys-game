//! A minute of combat as one number. The browser and the server play the same rules, and if they
//! count alike to the last bit, they come to the same number.

use glam::{Vec2, vec2};

use crate::bullets::{Emission, bullet_pos};
use crate::defs::{Action, Content, EnemyDefId, ItemKind, PatternId, Target};
use crate::loot::Bag;
use crate::math::Angle;
use crate::player::{ABILITY, HEAL, InputFrame, PlayerShot, SHOOT, shot_pos};
use crate::testkit;
use crate::world::{CombatEvent, World, WorldKind};
use crate::{EntityId, TICK_RATE};

/// The seed that `DIGEST` is for.
pub const DIGEST_SEED: u64 = 7;
/// What `digest(DIGEST_SEED)` has to be. It changes with the rules, and then the test tells the new
/// one.
pub const DIGEST: u64 = 0x9397_4051_2dae_130f;

const SECS: u32 = 60;
const PLAYERS: [EntityId; 2] = [EntityId(1), EntityId(2)];

/// Plays `seed` and folds the bits of every position, of the health, of the mana and of the bags
/// after every tick.
pub fn digest(seed: u64) -> u64 {
    play(seed).number
}

struct Minute {
    number: u64,
    hits: usize,
    deaths: usize,
    /// The most bullets at once, of both sides.
    bullets: [usize; 2],
    /// The most bags at once.
    bags: usize,
}

/// With a boss that comes to the players, hurts nobody and leaves a bag for each of them.
fn content() -> Content {
    let mut content = testkit::content();
    let come = vec![testkit::dash(Target::Player, 10.0), Action::Wait(0.2)];
    let mut boss = testkit::enemy(200, vec![(0.0, come)]);
    boss.loot = content.loot.keys().next().cloned();
    let id = EnemyDefId("boss".to_owned());
    content.enemies.insert(id.clone(), boss);
    content.rules.arena.rounds = vec![id];
    content
}

fn play(seed: u64) -> Minute {
    let mut minute = Minute {
        // As FNV-1a does it, but with whole words.
        number: 0xcbf2_9ce4_8422_2325,
        hits: 0,
        deaths: 0,
        bullets: [0; 2],
        bags: 0,
    };
    let mut dice = Dice(seed);
    let content = content();
    let mut world = World::new(
        WorldKind::Arena,
        testkit::field().into(),
        content.clone().into(),
        seed,
    );
    let mut headings = [None, None];
    let (mut fired, mut shots) = (Vec::<Emission>::new(), Vec::<PlayerShot>::new());
    let mut seen = 0;
    for tick in 1..=SECS * TICK_RATE {
        for id in PLAYERS {
            if world.player(id).is_none() {
                let mut soldier = testkit::soldier();
                soldier.id = id.0.into();
                soldier.gear[3] = (id == PLAYERS[1])
                    .then(|| testkit::item("skates"))
                    .flatten();
                world.join(id, soldier).expect("the player has just left");
            }
        }
        if tick % 10 == 0 {
            let target = PLAYERS[dice.below(2) as usize];
            let near = world.player(target).map_or(Vec2::ZERO, |player| player.pos);
            let pattern = ["ring", "ring", "dot", "flash"][dice.below(4) as usize];
            let emission = Emission {
                seq: 0,
                enemy: EntityId(900),
                tick: world.tick(),
                origin: near + dice.angle().dir() * dice.below(6) as f32,
                angle: dice.angle(),
                pattern: PatternId(pattern.to_owned()),
                speed_mul: 1.0 + dice.below(400) as f32 / 1000.0,
            };
            world.inject(emission, EnemyDefId("mouse".to_owned()));
        }
        for (id, heading) in PLAYERS.into_iter().zip(&mut headings) {
            if dice.below(20) == 0 {
                *heading = (dice.below(5) > 0).then(|| dice.angle());
            }
            let buttons = [(SHOOT, 2), (ABILITY, 40), (HEAL, 400)];
            let buttons = buttons.map(|(button, one_in)| match dice.below(one_in) {
                0 => button,
                _ => 0,
            });
            let input = InputFrame {
                tick: world.tick() + 1,
                seen_event: seen,
                mv: *heading,
                aim: dice.angle(),
                buttons: buttons.iter().sum(),
            };
            world
                .push_input(id, input)
                .expect("the input is for the next tick");
        }
        let output = world.step();
        minute.hits += output.hits.len();
        minute.deaths += output.deaths.len();
        for death in output.deaths {
            world.leave(death.id);
        }

        for (number, event) in world.events_since(seen) {
            seen = *number;
            match event {
                CombatEvent::Fire(emission) => fired.push(emission.clone()),
                CombatEvent::PlayerFired(shot) => shots.push(shot.clone()),
                _ => {}
            }
        }
        let now = f64::from(world.tick());
        let mut show = |pos: Vec2| {
            pos.to_array()
                .map(|side| fold(&mut minute.number, side.to_bits()))
        };
        let mut bullets = [0; 2];
        fired.retain(|emission| {
            let pattern = &content.patterns[&emission.pattern];
            let places = (0..pattern.count).filter_map(|i| bullet_pos(emission, pattern, i, now));
            let count = places.map(&mut show).count();
            bullets[0] += count;
            count > 0
        });
        shots.retain(|shot| {
            let ItemKind::Gear {
                shot: Some(def), ..
            } = &content.items[&shot.item].kind
            else {
                return false;
            };
            let place = shot_pos(shot, def, now);
            bullets[1] += usize::from(place.is_some());
            place.map(&mut show).is_some()
        });
        for (_, player, _) in world.players() {
            show(player.pos);
            show(vec2(player.hp, player.mp));
        }
        let bags: Vec<_> = PLAYERS.iter().flat_map(|id| world.bags_for(*id)).collect();
        for bag in &bags {
            show(bag.pos);
        }
        for bag in &bags {
            fold_things(&mut minute.number, bag);
        }
        minute.bags = minute.bags.max(bags.len());
        minute.bullets = [0, 1].map(|side| minute.bullets[side].max(bullets[side]));
    }
    minute
}

fn fold(number: &mut u64, bits: u32) {
    *number = (*number ^ u64::from(bits)).wrapping_mul(0x0000_0100_0000_01b3);
}

fn fold_things(number: &mut u64, bag: &Bag) {
    fold(number, bag.id.0);
    for item in &bag.items {
        let uid = item.as_ref().map_or(0, |item| item.uid);
        fold(number, uid as u32);
        fold(number, (uid >> 32) as u32);
        let def = item.iter().flat_map(|item| item.def.0.bytes());
        def.for_each(|letter| fold(number, letter.into()));
    }
}

/// SplitMix64: the same everywhere, and it stays so whatever the libraries do.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }

    fn angle(&mut self) -> Angle {
        Angle(self.next() as u16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loot::BagId;

    /// In the browser, `?selftest` compares with the same number.
    #[test]
    fn a_minute_of_combat_comes_to_the_known_number() {
        let number = digest(DIGEST_SEED);
        assert_eq!(number, DIGEST, "it is {number:#018x} now");
    }

    #[test]
    fn things_of_other_kinds_come_to_another_number() {
        let number = |def: &str| {
            let bag = Bag {
                id: BagId(3),
                pos: Vec2::ZERO,
                items: vec![None, testkit::item(def)],
                owner: None,
                until: None,
                pending: Vec::new(),
            };
            let mut number = 1;
            fold_things(&mut number, &bag);
            number
        };
        assert_eq!(number("tea"), number("tea"));
        assert_ne!(number("tea"), number("locket"));
        assert_ne!(number("pot_atk"), number("pot_def"));
    }

    #[test]
    fn the_number_is_of_a_real_fight() {
        let minute = play(DIGEST_SEED);
        assert_eq!(minute.number, play(DIGEST_SEED).number);
        assert_ne!(minute.number, digest(DIGEST_SEED + 1));
        assert!(minute.hits > 20, "{} hits", minute.hits);
        assert!(minute.deaths > 1, "{} deaths", minute.deaths);
        assert!(minute.bullets[0] > 50, "{:?}", minute.bullets);
        assert!(minute.bullets[1] > 5, "{:?}", minute.bullets);
        assert_eq!(minute.bags, PLAYERS.len());
    }
}
