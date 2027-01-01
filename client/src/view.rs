//! What is on the screen, in world coordinates. The renderer and the bots see nothing else.

use glam::Vec2;
use protocol::DeathReport;
use sim::arena::ArenaPhase;
use sim::character::CharacterSummary;
use sim::defs::{ClassId, EnemyDefId};
use sim::loot::{BAG_REACH, Bag};
use sim::math::Angle;
use sim::world::WorldKind;
use sim::{EntityId, TICK_RATE};

#[derive(Debug, Clone, PartialEq)]
pub enum Screen {
    Connecting,
    ServerDown,
    WrongVersion,
    Characters(Vec<CharacterSummary>),
    World,
    Dead(DeathReport),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewState {
    pub screen: Screen,
    /// Whether the server has still to answer what the player has asked for. Until then, nothing
    /// more can be asked for.
    pub waiting: bool,
    /// This and everything up to `numbers` means something only on `Screen::World`.
    pub world: WorldKind,
    /// The moment that is shown, between two ticks most of the time.
    pub tick: f64,
    pub phase: ArenaPhase,
    /// The first one is number 0.
    pub lap: u32,
    pub me: MeView,
    pub others: Vec<OtherView>,
    pub enemies: Vec<EnemyView>,
    pub bullets: Vec<BulletView>,
    /// Every bag that the player may see, near or far.
    pub loot: Vec<Bag>,
    pub numbers: Vec<NumberView>,
    /// For the player, in Russian.
    pub notice: Option<String>,
    pub rtt_ms: f32,
    /// How many ticks before their time the last inputs came to the server. Negative is late.
    pub slack: i16,
    pub bad_link: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MeView {
    pub class: ClassId,
    pub pos: Vec2,
    pub hp: f32,
    pub max_hp: f32,
    pub mp: f32,
    pub max_mp: f32,
    pub heals: u8,
    /// While it shoots and a little longer.
    pub shooting: Option<Side>,
}

/// Where a shooting hero holds its weapon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    /// The half that `aim` points into. Straight up and straight down count as right.
    pub fn of(aim: Angle) -> Self {
        const QUARTER: u16 = 1 << 14;
        if aim.0 > QUARTER && aim.0 < 3 * QUARTER {
            Self::Left
        } else {
            Self::Right
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OtherView {
    pub id: EntityId,
    pub class: ClassId,
    pub pos: Vec2,
    /// The share of health left.
    pub hp: f32,
    /// While it shoots and a little longer.
    pub shooting: Option<Side>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnemyView {
    pub kind: EnemyDefId,
    pub pos: Vec2,
    /// What its picture is called after the dot. Empty for the usual one.
    pub pose: String,
    /// The share of health left.
    pub hp: f32,
    /// Whether it is the one that this round is about.
    pub boss: bool,
    /// While it warns of an attack: from 0 to 1, when the first shot comes, and 1 up to the last.
    pub warning: Option<f32>,
    /// Whether the shots of that attack come as far as the player.
    pub reaches: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BulletView {
    pub sprite: String,
    pub pos: Vec2,
    /// Fired by an enemy, not by a player.
    pub hostile: bool,
    /// Fired by this very player.
    pub mine: bool,
}

/// Damage that rises from above a head.
#[derive(Debug, Clone, PartialEq)]
pub struct NumberView {
    pub text: String,
    /// What kind of enemy it was dealt to, `None` for the player.
    pub enemy: Option<EnemyDefId>,
    pub pos: Vec2,
    /// In seconds.
    pub age: f32,
}

/// The bag that the player reaches into: what a boss has left comes first, then what it has put down
/// for itself, then what is for everyone. Of a kind it is the nearest. `None` if all of them are empty
/// or too far away.
pub fn nearest_bag(view: &ViewState) -> Option<&Bag> {
    let way = |bag: &Bag| bag.pos.distance(view.me.pos);
    let kind = |bag: &Bag| (bag.until.is_some(), bag.owner.is_none());
    let bags = view.loot.iter();
    let bags = bags.filter(|bag| bag.has_any() && way(bag) <= BAG_REACH);
    bags.min_by(|a, b| {
        let nearer = way(a).total_cmp(&way(b));
        kind(a).cmp(&kind(b)).then(nearer).then(a.id.cmp(&b.id))
    })
}

impl ViewState {
    /// Where the boss will appear.
    pub fn mark(&self) -> Option<Vec2> {
        match self.phase {
            // The news that it is there may come later than the boss itself.
            ArenaPhase::Countdown { boss_at, until, .. } if self.tick < f64::from(until) => {
                Some(boss_at)
            }
            _ => None,
        }
    }

    /// Whole seconds until the boss appears or until the pause after it is over, the one that is
    /// running included.
    pub fn countdown(&self) -> Option<u32> {
        let (ArenaPhase::Countdown { until, .. } | ArenaPhase::Loot { until, .. }) = self.phase
        else {
            return None;
        };
        let left = (f64::from(until) - self.tick) / f64::from(TICK_RATE);
        Some(left.ceil().max(0.0) as u32)
    }
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            screen: Screen::Connecting,
            waiting: false,
            world: WorldKind::Town,
            tick: 0.0,
            phase: ArenaPhase::Empty,
            lap: 0,
            me: MeView {
                class: ClassId(String::new()),
                pos: Vec2::ZERO,
                hp: 0.0,
                max_hp: 0.0,
                mp: 0.0,
                max_mp: 0.0,
                heals: 0,
                shooting: None,
            },
            others: Vec::new(),
            enemies: Vec::new(),
            bullets: Vec::new(),
            loot: Vec::new(),
            numbers: Vec::new(),
            notice: None,
            rtt_ms: 0.0,
            slack: 0,
            bad_link: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use sim::math::Angle;

    use super::Side;

    #[test]
    fn a_side_is_the_half_that_the_aim_points_into() {
        for (aim, side) in [
            (0, Side::Right),
            (16383, Side::Right),
            // Straight down.
            (16384, Side::Right),
            (16385, Side::Left),
            (32768, Side::Left),
            (49151, Side::Left),
            // Straight up.
            (49152, Side::Right),
            (65535, Side::Right),
        ] {
            assert_eq!(Side::of(Angle(aim)), side, "{aim}");
        }
    }
}
