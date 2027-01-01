//! Every phase of every enemy of the game can be looked at without fighting up to it.

use std::path::Path;
use std::sync::Arc;

use content::load;
use sim::arena::ArenaPhase;
use sim::character::Character;
use sim::defs::EnemyDefId;
use sim::math::Angle;
use sim::player::InputFrame;
use sim::world::{CombatEvent, DevCommand, Switches, World, WorldKind};
use sim::{EntityId, TICK_RATE, Tick};

const ME: EntityId = EntityId(1);
/// By the clock of the world.
const SOON: Tick = 5 * TICK_RATE;

/// Calls the boss and plays until the arena fights one that has begun a phase.
fn fight(w: &mut World, boss: &EnemyDefId, phase: u8) -> (EnemyDefId, usize) {
    let (called, boss) = (w.last_event(), boss.clone());
    w.dev(ME, &DevCommand::Fight { boss, phase }).unwrap();
    for _ in 0..SOON {
        let input = InputFrame {
            tick: w.tick() + 1,
            seen_event: w.last_event(),
            mv: None,
            aim: Angle(0),
            buttons: 0,
        };
        w.push_input(ME, input).unwrap();
        w.step();
        let fights = |event: &CombatEvent| {
            let CombatEvent::Arena { phase, .. } = event else {
                return false;
            };
            matches!(phase, ArenaPhase::Fight { .. })
        };
        if let Some((boss, phase)) = w.boss_phase()
            && w.events_since(called).iter().any(|(_, e)| fights(e))
        {
            return (boss.clone(), phase);
        }
    }
    panic!("no fight after five seconds");
}

#[test]
fn every_phase_of_every_enemy_begins_within_five_seconds() {
    let bundle = load(Path::new("../data")).unwrap();
    let (rules, map) = (
        Arc::new(bundle.content),
        Arc::new(bundle.maps["arena"].clone()),
    );
    let (class, def) = rules.classes.first_key_value().unwrap();
    let arena = || {
        let mut w = World::new(WorldKind::Arena, map.clone(), rules.clone(), 7);
        let me = Character::new(class.clone(), def, || 1);
        w.join(ME, me).unwrap();
        let safe = DevCommand::Switches(Switches {
            safe: true,
            still: false,
        });
        w.dev(ME, &safe).unwrap();
        w
    };
    // One after another, each in the middle of the fight before it.
    let mut running = arena();
    for (boss, def) in &rules.enemies {
        for phase in 0..def.phases.len() {
            let wanted = (boss.clone(), phase);
            // The player has only just come.
            assert_eq!(fight(&mut arena(), boss, phase as u8), wanted);
            assert_eq!(fight(&mut running, boss, phase as u8), wanted);
        }
    }
}
