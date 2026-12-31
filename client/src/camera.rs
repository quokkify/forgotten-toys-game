use glam::{IVec2, Vec2, vec2};
use serde::{Deserialize, Serialize};

/// Points of the screen per tile.
pub const TILE: f32 = 24.0;
/// From the middle of the screen to its corner, in points: what every window shows at least. A fight
/// has to be fair for whoever sees no more.
pub const HALF: Vec2 = vec2(320.0, 180.0);
/// The panels may cover the upper corners of the screen: so much of it on either side, in points.
pub const PANEL_WIDTH: f32 = 130.0;

/// Looks straight down at `center` and is turned by `angle` radians to the right, so the world
/// turns to the left on the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub center: Vec2,
    pub angle: f32,
    /// Where the player is on the screen, in points from its middle. The view turns around it.
    pub player: Vec2,
}

/// Where the player is on the screen when nothing moves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sight {
    /// Below the middle, to see further ahead than back.
    #[default]
    Ahead,
    Centered,
}

impl Sight {
    /// In points from the middle of the screen, the same in every window.
    pub fn place(self) -> Vec2 {
        match self {
            Self::Ahead => vec2(0.0, 60.0),
            Self::Centered => Vec2::ZERO,
        }
    }
}

impl Camera {
    /// In points from the middle of the screen, Y down.
    pub fn to_view(&self, world: Vec2) -> Vec2 {
        self.player + Vec2::from_angle(-self.angle).rotate(world - self.center) * TILE
    }

    pub fn to_world(&self, view: Vec2) -> Vec2 {
        self.center + Vec2::from_angle(self.angle).rotate((view - self.player) / TILE)
    }

    /// The world angle from the player to `cursor`, in points from the middle of the screen.
    pub fn aim_angle(&self, cursor: Vec2) -> f32 {
        (cursor - self.player).to_angle() + self.angle
    }

    /// The world angle for the direction `keys` on the screen: X to the right, Y down.
    pub fn move_angle(&self, keys: IVec2) -> Option<f32> {
        (keys != IVec2::ZERO).then(|| keys.as_vec2().to_angle() + self.angle)
    }
}
