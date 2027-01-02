use glam::{Vec2, vec2};
use serde::{Deserialize, Serialize};

use crate::bullets::{Emission, bullet_pos, fan_angle, flown};
use crate::character::{Character, Item, effective_stats};
use crate::defs::{Content, ItemDefId, ItemKind, PlayerRules, ShotDef, Stats};
use crate::map::Map;
use crate::math::{Angle, secs};
use crate::{EntityId, TICK_RATE, Tick};

pub const SHOOT: u8 = 1;
pub const ABILITY: u8 = 2;
pub const HEAL: u8 = 4;

const WEAPON_SLOT: usize = 0;
const ABILITY_SLOT: usize = 1;
/// Keeps a body pushed back from the rug's edge clear of it despite rounding.
const EDGE_MARGIN: f32 = 1e-4;
/// Keeps rounding from hiding a bullet that only just touches: much more than it can amount to on a
/// map, and much less than a bullet.
const RING_MARGIN: f32 = 0.01;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerState {
    pub tick: Tick,
    pub pos: Vec2,
    pub hp: f32,
    pub mp: f32,
    /// Including gear.
    pub stats: Stats,
    pub heals: u8,
    /// Fractional, so that every point of dexterity counts.
    pub next_shot: f64,
    pub next_ability: Tick,
    pub next_heal: Tick,
    pub shot_seq: u32,
    /// Enemy bullets, as `(emission, index)`, that have already hit this player.
    pub taken: Vec<(u32, u16)>,
    /// The number of the last `CombatEvent::Resumed` of this player, `u32::MAX` before the first.
    /// Lost ticks and new content leave the player where its client does not show it, so nothing hurts
    /// until the client has seen this event, and with it the correction.
    pub resumed_event: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct InputFrame {
    pub tick: Tick,
    pub seen_event: u32,
    pub mv: Option<Angle>,
    pub aim: Angle,
    pub buttons: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerShot {
    /// Number of the volley; `index` tells its bullets apart.
    pub seq: u32,
    pub owner: EntityId,
    pub tick: Tick,
    pub origin: Vec2,
    pub angle: Angle,
    pub item: ItemDefId,
    pub index: u16,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlayerStep {
    pub shots: Vec<PlayerShot>,
    pub hits: Vec<Hit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hit {
    pub emission: u32,
    pub index: u16,
    pub enemy: EntityId,
    pub damage: u32,
}

pub struct Env<'a> {
    /// The player being stepped.
    pub owner: EntityId,
    pub map: &'a Map,
    pub content: &'a Content,
    /// Every emission that can still have a live bullet at the tick being stepped: a bullet that is
    /// missing here can neither hit nor be remembered as having hit.
    pub emissions: &'a [Emission],
    /// The town: enemy bullets do not hurt.
    pub safe: bool,
}

impl PlayerState {
    pub fn enter(c: &Character, content: &Content, pos: Vec2, tick: Tick) -> Self {
        let stats = effective_stats(&c.base, &c.gear, content);
        Self {
            tick,
            pos,
            hp: stats.hp as f32,
            mp: stats.mp as f32,
            stats,
            heals: c.heals,
            next_shot: f64::from(tick),
            next_ability: tick,
            next_heal: tick,
            shot_seq: 0,
            taken: Vec::new(),
            resumed_event: u32::MAX,
        }
    }

    /// Whether an input that has seen the events up to `seen_event` is safe from bullets.
    pub fn shielded(&self, seen_event: u32) -> bool {
        seen_event < self.resumed_event
    }
}

/// Advances one player by the tick `input.tick`. The server and the predicting client both run
/// this, so it depends on nothing but its arguments.
pub fn step_player(
    p: &mut PlayerState,
    gear: &[Option<Item>; 4],
    input: &InputFrame,
    env: &Env,
) -> PlayerStep {
    debug_assert_eq!(input.tick, p.tick + 1, "ticks must follow each other");
    p.tick = input.tick;
    let mut step = PlayerStep::default();
    let rules = &env.content.rules.player;

    if let Some(mv) = input.mv {
        walk(p, mv, rules, env.map);
    }
    if input.buttons & HEAL != 0 {
        heal(p, rules);
    }
    if input.buttons & ABILITY != 0 {
        use_ability(p, &gear[ABILITY_SLOT], input.aim, env, &mut step);
    }
    if input.buttons & SHOOT != 0 {
        shoot(p, &gear[WEAPON_SLOT], input.aim, env, &mut step);
    }
    take_hits(p, input.seen_event, env, &mut step);
    regenerate(p, rules);
    step
}

fn walk(p: &mut PlayerState, mv: Angle, rules: &PlayerRules, map: &Map) {
    let extra = p.stats.spd as f32 - rules.stat_origin as f32;
    let speed = (rules.speed_base + rules.speed_per_point * extra).clamp(0.0, rules.speed_max);
    let full = mv.dir() * speed / TICK_RATE as f32;
    // Against an obstacle, the axis that is still free carries the body along it.
    let free = [full, vec2(full.x, 0.0), vec2(0.0, full.y)]
        .into_iter()
        .map(|step| inside_circle(p.pos + step, rules.radius, map))
        .find(|&to| !map.blocked(to, rules.radius));
    if let Some(to) = free {
        p.pos = to;
    }
}

/// The nearest place to `pos` where a body of `radius` is on the rug, if there is one.
pub(crate) fn inside_circle(pos: Vec2, radius: f32, map: &Map) -> Vec2 {
    let Some((centre, limit)) = map.circle else {
        return pos;
    };
    let reach = limit - radius - EDGE_MARGIN;
    let offset = pos - centre;
    let distance = offset.length();
    if distance > reach {
        centre + offset * (reach / distance)
    } else {
        pos
    }
}

fn heal(p: &mut PlayerState, rules: &PlayerRules) {
    let max = p.stats.hp as f32;
    if p.heals > 0 && p.tick >= p.next_heal && p.hp > 0.0 && p.hp < max {
        p.hp = (p.hp + rules.heal_amount as f32).min(max);
        p.heals -= 1;
        p.next_heal = p.tick + secs(rules.heal_cooldown);
    }
}

fn use_ability(
    p: &mut PlayerState,
    slot: &Option<Item>,
    aim: Angle,
    env: &Env,
    step: &mut PlayerStep,
) {
    let Some((item, def)) = shot_of(slot, env.content) else {
        return;
    };
    if p.tick >= p.next_ability && p.mp >= def.mana as f32 {
        p.mp -= def.mana as f32;
        p.next_ability = p.tick + secs(env.content.rules.player.ability_cooldown);
        volley(p, item, def, aim, env.owner, step);
    }
}

fn shoot(p: &mut PlayerState, slot: &Option<Item>, aim: Angle, env: &Env, step: &mut PlayerStep) {
    let Some((item, def)) = shot_of(slot, env.content) else {
        return;
    };
    let now = f64::from(p.tick);
    if p.next_shot > now {
        return;
    }
    // A whole tick behind means the trigger was released: that time is not saved up.
    if p.next_shot <= now - 1.0 {
        p.next_shot = now;
    }
    let rules = &env.content.rules.player;
    let per_second =
        f64::from(rules.shots_base) + f64::from(rules.shots_per_dex) * f64::from(p.stats.dex);
    p.next_shot += f64::from(TICK_RATE) / per_second;
    volley(p, item, def, aim, env.owner, step);
}

fn shot_of<'a>(
    slot: &'a Option<Item>,
    content: &'a Content,
) -> Option<(&'a ItemDefId, &'a ShotDef)> {
    let id = &slot.as_ref()?.def;
    Some((id, shot_def(id, content)?))
}

pub fn shot_def<'a>(item: &ItemDefId, content: &'a Content) -> Option<&'a ShotDef> {
    match &content.items.get(item)?.kind {
        ItemKind::Gear { shot, .. } => shot.as_ref(),
        _ => None,
    }
}

fn volley(
    p: &mut PlayerState,
    item: &ItemDefId,
    def: &ShotDef,
    aim: Angle,
    owner: EntityId,
    step: &mut PlayerStep,
) {
    step.shots.extend((0..def.count).map(|index| PlayerShot {
        seq: p.shot_seq,
        owner,
        tick: p.tick,
        origin: p.pos,
        angle: aim,
        item: item.clone(),
        index,
    }));
    p.shot_seq += 1;
}

fn take_hits(p: &mut PlayerState, seen_event: u32, env: &Env, step: &mut PlayerStep) {
    let tick = p.tick;
    p.taken.retain(|&(seq, _)| {
        env.emissions.iter().any(|e| {
            e.seq == seq
                && env
                    .content
                    .patterns
                    .get(&e.pattern)
                    .is_some_and(|pattern| tick <= e.tick + secs(pattern.life))
        })
    });
    if env.safe || p.shielded(seen_event) {
        return;
    }
    let rules = &env.content.rules.player;
    for e in env.emissions.iter().filter(|e| e.seq <= seen_event) {
        let Some(pattern) = env.content.patterns.get(&e.pattern) else {
            continue;
        };
        let reach = rules.radius + pattern.radius;
        // Most emissions are far from the player, and a look at every bullet takes long.
        let near = flown(e, pattern, f64::from(tick))
            .is_some_and(|flown| (e.origin.distance(p.pos) - flown).abs() < reach + RING_MARGIN);
        if !near {
            continue;
        }
        let before = p.taken.iter().filter(|&&(seq, _)| seq == e.seq).count();
        let mut left = usize::from(rules.hits_per_volley).saturating_sub(before);
        for index in 0..pattern.count {
            if left == 0 {
                break;
            }
            let touches = bullet_pos(e, pattern, index, f64::from(tick))
                .is_some_and(|at| at.distance_squared(p.pos) < reach * reach);
            if !touches || p.taken.contains(&(e.seq, index)) {
                continue;
            }
            let damage = damage_to_player(pattern.damage, p.stats.def, rules);
            p.hp = (p.hp - damage as f32).max(0.0);
            p.taken.push((e.seq, index));
            left -= 1;
            step.hits.push(Hit {
                emission: e.seq,
                index,
                enemy: e.enemy,
                damage,
            });
        }
    }
}

fn regenerate(p: &mut PlayerState, rules: &PlayerRules) {
    if p.hp <= 0.0 {
        return;
    }
    let tick = TICK_RATE as f32;
    let hp = rules.hp_regen_base + rules.hp_regen_per_vit * p.stats.vit as f32;
    let mp = rules.mp_regen_base + rules.mp_regen_per_wis * p.stats.wis as f32;
    p.hp = (p.hp + hp / tick).min(p.stats.hp as f32);
    p.mp = (p.mp + mp / tick).min(p.stats.mp as f32);
}

pub fn shot_pos(s: &PlayerShot, def: &ShotDef, tick: f64) -> Option<Vec2> {
    let age = (tick - f64::from(s.tick)) as f32;
    if s.index >= def.count || age < 0.0 || age > secs(def.life) as f32 {
        return None;
    }
    let angle = fan_angle(s.angle, def.count, def.arc_deg, s.index);
    Some(s.origin + angle.dir() * (def.speed * age / TICK_RATE as f32))
}

pub fn damage_to_player(bullet: u32, def: u32, rules: &PlayerRules) -> u32 {
    let floor = bullet as f32 * rules.min_damage_share;
    (bullet.saturating_sub(def) as f32).max(floor).round() as u32
}

pub fn damage_to_enemy(weapon: u32, atk: u32) -> u32 {
    // In integers, so that halves round up exactly.
    ((u64::from(weapon) * (100 + u64::from(atk)) + 50) / 100) as u32
}

#[cfg(test)]
mod tests {
    use glam::{uvec2, vec2};

    use super::*;
    use crate::defs::PatternId;
    use crate::testkit::{self, rules};

    const OWNER: EntityId = EntityId(42);
    const EAST: Angle = Angle(0);
    const SOUTH_EAST: Angle = Angle(8192);

    struct Sim {
        map: Map,
        content: Content,
        emissions: Vec<Emission>,
        safe: bool,
        gear: [Option<Item>; 4],
        p: PlayerState,
    }

    impl Sim {
        fn new() -> Self {
            Self::with(&testkit::soldier())
        }

        fn with(c: &Character) -> Self {
            let (map, content) = (testkit::field(), testkit::content());
            let p = PlayerState {
                resumed_event: 0,
                ..PlayerState::enter(c, &content, map.spawn, 100)
            };
            Self {
                p,
                gear: c.gear.clone(),
                map,
                content,
                emissions: Vec::new(),
                safe: false,
            }
        }

        fn frame(&mut self, mv: Option<Angle>, buttons: u8, seen_event: u32) -> PlayerStep {
            let input = InputFrame {
                tick: self.p.tick + 1,
                seen_event,
                mv,
                aim: EAST,
                buttons,
            };
            let env = Env {
                owner: OWNER,
                map: &self.map,
                content: &self.content,
                emissions: &self.emissions,
                safe: self.safe,
            };
            step_player(&mut self.p, &self.gear, &input, &env)
        }

        fn walk(&mut self, mv: Angle, ticks: u32) {
            for _ in 0..ticks {
                self.frame(Some(mv), 0, 0);
            }
        }

        fn hold(&mut self, buttons: u8, ticks: u32) -> Vec<PlayerShot> {
            (0..ticks)
                .flat_map(|_| self.frame(None, buttons, 0).shots)
                .collect()
        }

        /// A bullet of the still pattern `dot` lying on the player from the next tick on.
        fn drop_bullet(&mut self, seq: u32) {
            self.emissions.push(Emission {
                seq,
                enemy: EntityId(7),
                tick: self.p.tick + 1,
                origin: self.p.pos,
                angle: EAST,
                pattern: PatternId("dot".to_owned()),
                speed_mul: 1.0,
            });
        }
    }

    #[track_caller]
    fn assert_close(actual: f32, expected: f32, tolerance: f32) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn damage_formulas() {
        let r = &rules().player;
        assert_eq!(damage_to_player(45, 10, r), 35);
        assert_eq!(damage_to_player(100, 95, r), 15);
        assert_eq!(damage_to_player(10, 50, r), 2);
        assert_eq!(damage_to_enemy(24, 10), 26);
    }

    #[test]
    fn entering_gives_full_health_and_mana() {
        let s = Sim::new();
        assert_eq!((s.p.hp, s.p.mp, s.p.heals), (200.0, 100.0, 2));
    }

    #[test]
    fn walks_four_tiles_per_second() {
        let mut s = Sim::new();
        s.walk(EAST, 60);
        assert_close(s.p.pos.x, 14.0, 0.001);
        assert_close(s.p.pos.y, 10.0, 0.001);
        assert_eq!(s.p.tick, 160);
    }

    #[test]
    fn speed_never_exceeds_five_tiles() {
        let mut c = testkit::soldier();
        c.gear[3] = testkit::item("skates");
        let mut s = Sim::with(&c);
        assert_eq!(s.p.stats.spd, 45);
        s.walk(EAST, 60);
        assert_close(s.p.pos.x, 15.0, 0.001);
    }

    #[test]
    fn slides_along_walls() {
        let mut s = Sim::new();
        // A wall along row 12; the body touches it at y = 11.7.
        for x in 0..40 {
            s.map.solid[12 * 40 + x] = true;
        }
        s.walk(SOUTH_EAST, 60);
        assert!(s.p.pos.y > 11.6 && s.p.pos.y <= 11.7, "{}", s.p.pos);
        let x = s.p.pos.x;
        s.walk(SOUTH_EAST, 60);
        assert_close(s.p.pos.x - x, 4.0 * std::f32::consts::FRAC_1_SQRT_2, 0.001);
        assert!(!s.map.blocked(s.p.pos, 0.3));

        let mut s = Sim::new();
        // The same with a wall along column 12.
        for y in 0..40 {
            s.map.solid[y * 40 + 12] = true;
        }
        s.walk(SOUTH_EAST, 60);
        assert!(s.p.pos.x > 11.6 && s.p.pos.x <= 11.7, "{}", s.p.pos);
        let y = s.p.pos.y;
        s.walk(SOUTH_EAST, 60);
        assert_close(s.p.pos.y - y, 4.0 * std::f32::consts::FRAC_1_SQRT_2, 0.001);
        assert!(!s.map.blocked(s.p.pos, 0.3));
    }

    /// Corners at (10, 8) and (16, 12).
    fn beside_a_trunk(pos: Vec2) -> Sim {
        let mut s = Sim::new();
        s.map.put_block(uvec2(10, 8), uvec2(6, 4), "trunk").unwrap();
        s.p.pos = pos;
        s
    }

    /// How far `pos` is from the trunk.
    fn from_trunk(pos: Vec2) -> f32 {
        pos.distance(pos.clamp(vec2(10.0, 8.0), vec2(16.0, 12.0)))
    }

    #[test]
    fn a_block_stops_a_body_on_every_side() {
        const EIGHTH: u16 = 8192;
        // Where it starts, the way into the trunk in eighths of a turn, and the way along the side.
        for (start, into, along) in [
            (vec2(12.0, 7.0), 2, Vec2::X),
            (vec2(12.0, 13.0), 6, Vec2::X),
            (vec2(9.0, 9.0), 0, Vec2::Y),
            (vec2(17.0, 9.0), 4, Vec2::Y),
        ] {
            let mut s = beside_a_trunk(start);
            s.walk(Angle(into * EIGHTH), 60);
            let stop = from_trunk(s.p.pos);
            assert!((0.299..0.4).contains(&stop), "{} from {start}", s.p.pos);
            assert_close(s.p.pos.dot(along), start.dot(along), 1e-3);

            // At an angle, it slides along the side, as it does along a wall.
            for turn in [1, 7] {
                let mv = Angle((into + turn) % 8 * EIGHTH);
                let before = s.p.pos;
                s.walk(mv, 15);
                let way = s.p.pos - before;
                let expected = mv.dir().dot(along) * 4.0 * 15.0 / TICK_RATE as f32;
                assert_close(way.dot(along), expected, 1e-3);
                let stop = from_trunk(s.p.pos);
                assert!((0.299..0.4).contains(&stop), "{} from {start}", s.p.pos);
            }
        }
    }

    #[test]
    fn a_body_at_the_corner_of_a_block_neither_passes_nor_sticks() {
        const WEST: Angle = Angle(32768);
        const NORTH_WEST: Angle = Angle(40960);
        const NORTH: Angle = Angle(49152);
        // Right at the corner (16, 12), it is stopped.
        let mut s = beside_a_trunk(vec2(16.5, 12.5));
        s.walk(NORTH_WEST, 60);
        let stop = from_trunk(s.p.pos);
        assert!((0.299..0.4).contains(&stop), "{}", s.p.pos);
        // Along either of its sides, it is not.
        for (start, mv) in [(vec2(16.5, 12.31), WEST), (vec2(16.31, 12.5), NORTH)] {
            let mut s = beside_a_trunk(start);
            s.walk(mv, 60);
            assert_close(s.p.pos.distance(start), 4.0, 0.001);
        }
        // Whatever way the camera is turned, so that the keys point anywhere, it does not get in,
        // and it gets out of the corner again.
        for turn in (0..=u16::MAX).step_by(911) {
            let mut s = beside_a_trunk(vec2(16.5, 12.5));
            for tick in 0..180 {
                s.walk(Angle(turn), 1);
                let pos = s.p.pos;
                assert!(from_trunk(pos) > 0.299, "{pos} in tick {tick} of {turn}");
            }
            let before = s.p.pos;
            s.walk(SOUTH_EAST, 15);
            assert_close(s.p.pos.distance(before), 1.0, 0.001);
        }
    }

    #[test]
    fn slides_along_the_rug_edge() {
        let centre = vec2(20.0, 20.0);
        let mut s = Sim::new();
        s.map.circle = Some((centre, 18.0));
        s.p.pos = vec2(37.0, 20.0);
        for tick in 0..600 {
            // Always 45° outwards from the way along the edge.
            let out = s.p.pos - centre;
            let outward = Angle::from_radians(libm::atan2f(out.y, out.x));
            let mv = Angle(outward.0.wrapping_add(8192));
            let before = s.p.pos;
            s.frame(Some(mv), 0, 0);
            assert!(!s.map.blocked(s.p.pos, 0.3), "stuck at tick {tick}");
            assert!(s.p.pos.distance(before) > 0.04, "stopped at tick {tick}");
        }
        assert_close(s.p.pos.distance(centre), 17.7, 0.001);
    }

    #[test]
    fn a_fixed_heading_slides_round_the_rug_to_where_it_points() {
        let mut s = Sim::new();
        s.map.circle = Some((vec2(20.0, 20.0), 18.0));
        s.p.pos = vec2(37.0, 20.0);
        s.walk(SOUTH_EAST, 2400);
        let corner = vec2(20.0, 20.0) + SOUTH_EAST.dir() * 17.7;
        assert!(s.p.pos.distance(corner) < 0.1, "{}", s.p.pos);
        assert!(!s.map.blocked(s.p.pos, 0.3));
    }

    #[test]
    fn holds_fire_rate() {
        let mut s = Sim::new();
        let shots = s.hold(SHOOT, 60);
        assert_eq!(shots.len(), 3);
        assert_eq!(shots.iter().map(|s| s.seq).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(shots[1].tick - shots[0].tick, 20);
        assert_eq!(shots[0].item, ItemDefId("musket".to_owned()));
        assert_eq!(shots[0].origin, s.p.pos);
        assert!(shots.iter().all(|shot| shot.owner == OWNER));
    }

    #[test]
    fn fractional_fire_intervals_keep_the_average_rate() {
        let mut c = testkit::soldier();
        c.base.dex = 11;
        // 3.05 shots a second for 20 seconds.
        assert_eq!(Sim::with(&c).hold(SHOOT, 1200).len(), 61);
    }

    #[test]
    fn a_pause_does_not_save_up_shots() {
        let mut s = Sim::new();
        s.hold(SHOOT, 1);
        s.hold(0, 600);
        assert_eq!(s.hold(SHOOT, 20).len(), 1);
        assert_eq!(s.hold(SHOOT, 1).len(), 1);
    }

    #[test]
    fn tapping_is_no_faster_than_holding() {
        let mut s = Sim::new();
        let shots: usize = (0..60)
            .map(|tick| s.hold(if tick % 2 == 0 { SHOOT } else { 0 }, 1).len())
            .sum();
        assert_eq!(shots, 3);
    }

    #[test]
    fn volley_costs_mana() {
        let mut s = Sim::new();
        let shots = s.hold(ABILITY, 1);
        assert_eq!(shots.len(), 7);
        assert!(shots.iter().all(|shot| shot.seq == 0));
        assert_eq!(
            shots.iter().map(|shot| shot.index).collect::<Vec<_>>(),
            [0, 1, 2, 3, 4, 5, 6]
        );
        assert_close(s.p.mp, 60.0, 0.1);

        let mut poor = Sim::new();
        poor.p.mp = 39.0;
        assert!(poor.hold(ABILITY, 1).is_empty());
        assert_close(poor.p.mp, 39.0, 0.1);

        let mut held = Sim::new();
        assert_eq!(held.hold(ABILITY, 30).len(), 7);
        assert_eq!(held.hold(ABILITY, 1).len(), 7);
    }

    #[test]
    fn heal_potion() {
        let mut s = Sim::new();
        s.p.hp = 100.0;
        s.hold(HEAL, 1);
        assert_close(s.p.hp, 180.0, 0.1);
        assert_eq!(s.p.heals, 1);
        s.p.hp = 100.0;
        s.hold(HEAL, 29);
        assert_eq!(s.p.heals, 1);
        s.hold(HEAL, 1);
        assert_eq!(s.p.heals, 0);
        s.hold(0, 30);
        s.p.hp = 100.0;
        s.hold(HEAL, 1);
        assert_close(s.p.hp, 100.0, 0.1);

        let mut full = Sim::new();
        full.hold(HEAL, 1);
        assert_eq!(full.p.heals, 2);
    }

    #[test]
    fn health_and_mana_regenerate_up_to_the_maximum() {
        let mut s = Sim::new();
        (s.p.hp, s.p.mp) = (100.0, 50.0);
        s.hold(0, 60);
        assert_close(s.p.hp, 101.0, 0.001);
        assert_close(s.p.mp, 53.0, 0.001);
        (s.p.hp, s.p.mp) = (199.999, 99.999);
        s.hold(0, 1);
        assert_eq!((s.p.hp, s.p.mp), (200.0, 100.0));
    }

    #[test]
    fn the_dead_neither_regenerate_nor_heal() {
        let mut s = Sim::new();
        (s.p.hp, s.p.mp) = (0.0, 0.0);
        s.hold(HEAL, 60);
        assert_eq!((s.p.hp, s.p.mp, s.p.heals), (0.0, 0.0, 2));
    }

    #[test]
    fn each_bullet_hits_once() {
        let mut s = Sim::new();
        s.drop_bullet(3);
        let hits: Vec<Hit> = (0..5).flat_map(|_| s.frame(None, 0, 3).hits).collect();
        assert_eq!(
            hits,
            [Hit {
                emission: 3,
                index: 0,
                enemy: EntityId(7),
                damage: 35,
            }]
        );
        assert_close(s.p.hp, 165.0, 0.1);
    }

    /// Around the player and away from it, so that all twelve bullets start on it.
    fn ring(seq: u32, tick: Tick, origin: Vec2) -> Emission {
        Emission {
            seq,
            enemy: EntityId(7),
            tick,
            origin,
            angle: EAST,
            pattern: PatternId("ring".to_owned()),
            speed_mul: 1.0,
        }
    }

    #[test]
    fn only_the_first_bullets_of_a_volley_hurt() {
        let mut s = Sim::new();
        let (now, at) = (s.p.tick, s.p.pos);
        s.emissions = vec![ring(1, now + 1, at), ring(2, now + 3, at)];
        let mut hits = Vec::new();
        for _ in 0..10 {
            let step = s.frame(None, 0, 2);
            let which = step.hits.iter().map(|hit| (hit.emission, hit.index));
            hits.push(which.collect::<Vec<_>>());
        }
        // The second ring counts for itself.
        let mut expected = vec![vec![]; 10];
        expected[0] = vec![(1, 0), (1, 1)];
        expected[2] = vec![(2, 0), (2, 1)];
        assert_eq!(hits, expected);
        assert_close(s.p.hp, 60.0, 0.5);
    }

    #[test]
    fn bullets_of_a_volley_count_together_whenever_they_come() {
        let mut s = Sim::new();
        // Three of the bullets meet the player one after another, as it goes from one to the next.
        s.emissions = vec![ring(1, s.p.tick + 1, s.p.pos + vec2(-3.0, 0.0))];
        let born = s.p.tick + 1;
        let mut hits = Vec::new();
        for (index, age) in [(3, 20), (6, 30), (9, 40)] {
            let pattern = &s.content.patterns[&PatternId("ring".to_owned())];
            let at = bullet_pos(&s.emissions[0], pattern, index, f64::from(born + age));
            s.p.pos = at.unwrap();
            s.p.tick = born + age - 1;
            hits.extend(s.frame(None, 0, 1).hits.iter().map(|hit| hit.index));
        }
        assert_eq!(hits, [3, 6]);
    }

    #[test]
    fn a_hit_bullet_is_remembered_until_its_emission_burns_out() {
        let mut s = Sim::new();
        s.drop_bullet(3);
        // The pattern lives for 60 ticks after the tick it was fired on.
        for _ in 0..61 {
            s.frame(None, 0, 3);
        }
        assert_eq!(s.p.taken, [(3, 0)]);
        s.frame(None, 0, 3);
        assert!(s.p.taken.is_empty());
    }

    #[test]
    fn health_stops_at_zero_but_every_hit_is_recorded() {
        let mut s = Sim::new();
        s.p.hp = 10.0;
        s.drop_bullet(1);
        s.drop_bullet(2);
        assert_eq!(s.frame(None, 0, 2).hits.len(), 2);
        assert_eq!(s.p.hp, 0.0);
    }

    #[test]
    fn a_hit_needs_the_circles_to_overlap() {
        for (gap, hits) in [(0.49, 1), (0.51, 0)] {
            let mut s = Sim::new();
            s.drop_bullet(1);
            s.p.pos.x += gap;
            assert_eq!(s.frame(None, 0, 1).hits.len(), hits, "gap {gap}");
        }
    }

    #[test]
    fn every_bullet_that_touches_the_player_hits_it() {
        let mut s = Sim::new();
        let unhurt = s.p.clone();
        let pattern = s.content.patterns[&PatternId("ring".to_owned())].clone();
        let reach = s.content.rules.player.radius + pattern.radius;
        let mut hurt = 0;
        for turn in 0..2000u32 {
            let age = turn % (secs(pattern.life) + 1);
            let e = Emission {
                angle: Angle::from_radians(turn as f32),
                ..ring(1, unhurt.tick + 1, vec2(20.0, 20.0))
            };
            // All along the way of a bullet, from well before it to well behind it.
            let bullet = |index| bullet_pos(&e, &pattern, index, f64::from(e.tick + age)).unwrap();
            let off = ((turn % 401) as f32 / 200.0 - 1.0) * 1.2 * reach;
            let heading = fan_angle(e.angle, pattern.count, pattern.arc_deg, 3).dir();
            s.p = PlayerState {
                tick: e.tick + age - 1,
                pos: bullet(3) + heading * off,
                ..unhurt.clone()
            };
            let touching: Vec<u16> = (0..pattern.count)
                .filter(|&index| bullet(index).distance_squared(s.p.pos) < reach * reach)
                .take(2)
                .collect();
            s.emissions = vec![e];
            let hits = s.frame(None, 0, 1).hits;
            let hits: Vec<u16> = hits.iter().map(|hit| hit.index).collect();
            assert_eq!(hits, touching, "{age} ticks after the shot, off by {off}");
            hurt += usize::from(!hits.is_empty());
        }
        assert!((500..1900).contains(&hurt), "hurt {hurt} times out of 2000");
    }

    #[test]
    fn ignores_bullets_the_client_has_not_seen() {
        let mut s = Sim::new();
        s.drop_bullet(5);
        assert!(s.frame(None, 0, 4).hits.is_empty());
        assert_close(s.p.hp, 200.0, 0.0);
        assert_eq!(s.frame(None, 0, 5).hits.len(), 1);
    }

    #[test]
    fn town_is_safe() {
        let mut s = Sim::new();
        s.safe = true;
        s.drop_bullet(1);
        assert!(s.frame(None, 0, 1).hits.is_empty());
        assert_eq!(s.p.hp, 200.0);
        assert_eq!(s.frame(None, SHOOT, 1).shots.len(), 1);
    }

    #[test]
    fn missing_items_and_patterns_do_nothing() {
        let mut s = Sim::new();
        s.gear = [testkit::item("gone"), None, None, None];
        s.drop_bullet(1);
        s.emissions[0].pattern = PatternId("gone".to_owned());
        let step = s.frame(None, SHOOT | ABILITY, 1);
        assert_eq!(step, PlayerStep::default());
        assert_eq!(s.p.mp, 100.0);
    }

    #[test]
    fn volley_fans_out_around_the_aim() {
        let mut s = Sim::new();
        let shots = s.hold(ABILITY, 1);
        let def = testkit::content();
        let ItemKind::Gear {
            shot: Some(def), ..
        } = &def.items[&shots[0].item].kind
        else {
            panic!("the volley shoots");
        };
        let born = f64::from(shots[0].tick);
        let at = |i: usize| shot_pos(&shots[i], def, born + 30.0).unwrap() - shots[i].origin;
        assert!(at(3).distance(vec2(6.0, 0.0)) < 0.001);
        for (i, degrees) in [(0, -20.0_f32), (6, 20.0)] {
            let r = degrees.to_radians();
            let edge = vec2(libm::cosf(r), libm::sinf(r)) * 6.0;
            assert!(at(i).distance(edge) < 0.001, "{}", at(i));
        }
        assert_eq!(shot_pos(&shots[0], def, born - 1.0), None);
        assert!(shot_pos(&shots[0], def, born + 42.0).is_some());
        assert_eq!(shot_pos(&shots[0], def, born + 43.0), None);
    }
}
