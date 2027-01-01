use glam::{IVec2, Vec2, vec2};
use serde::{Deserialize, Serialize};

/// Points of the screen per tile.
pub const TILE: f32 = 24.0;
/// From the middle of the screen to its corner, in points: what every window shows at least. A fight
/// has to be fair for whoever sees no more.
pub const HALF: Vec2 = vec2(320.0, 180.0);
/// The panels may cover the upper corners of the screen: so much of it on either side, in points.
pub const PANEL_WIDTH: f32 = 130.0;
/// How far below its point in the world the figure of an enemy ends, in points.
pub const ENEMY_FOOT: f32 = 10.0;

/// Whether a player sees anything of a picture of `size` points that is drawn upright, with the middle
/// of its lower edge at `foot`. `half` is the way from the middle of the field to its corner, and
/// `columns` is how high the panels in its upper left and upper right corner are.
///
/// The screen and the bot both ask this: what leads to a boss appears once nothing of it is seen.
pub fn in_sight(foot: Vec2, size: Vec2, half: Vec2, columns: [f32; 2]) -> bool {
    // One that is missing has no size, but there is something all the same.
    let size = size.max(Vec2::ONE);
    let low = foot - vec2(size.x / 2.0, size.y);
    let high = low + size;
    let free = half.x - PANEL_WIDTH;
    let [left, right] = columns.map(|height| height - half.y);
    let between = (vec2(-free, -half.y), vec2(free, half.y));
    let below_left = (vec2(-half.x, left), vec2(free, half.y));
    let below_right = (vec2(-free, right), half);
    let shows = |(from, to): (Vec2, Vec2)| high.min(to).cmpgt(low.max(from)).all();
    [between, below_left, below_right].into_iter().any(shows)
}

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

#[cfg(test)]
mod tests {
    use super::*;

    /// The foot is where the middle of the lower edge is, the picture 40 points wide and 60 high.
    #[test]
    fn a_picture_is_in_sight_until_all_of_it_is_gone() {
        // The left column is 234 points high, the right one 100.
        for (x, y, columns, seen) in [
            (0.0, 0.0, [234.0, 100.0], true),
            // Over every edge.
            (0.0, -179.0, [234.0, 100.0], true),
            (0.0, -181.0, [234.0, 100.0], false),
            (0.0, 239.0, [234.0, 100.0], true),
            (0.0, 241.0, [234.0, 100.0], false),
            (-339.0, 170.0, [234.0, 100.0], true),
            (-341.0, 170.0, [234.0, 100.0], false),
            (339.0, 170.0, [234.0, 100.0], true),
            (341.0, 170.0, [234.0, 100.0], false),
            // Over a corner of the field, where neither edge alone hides it.
            (339.0, 239.0, [234.0, 100.0], true),
            (341.0, 239.0, [234.0, 100.0], false),
            // Out from under a column, to the side and below.
            (-209.0, -60.0, [234.0, 100.0], true),
            (-211.0, -60.0, [234.0, 100.0], false),
            (-260.0, 55.0, [234.0, 100.0], true),
            (-260.0, 53.0, [234.0, 100.0], false),
            (209.0, -90.0, [234.0, 100.0], true),
            (211.0, -90.0, [234.0, 100.0], false),
            (260.0, -79.0, [234.0, 100.0], true),
            (260.0, -81.0, [234.0, 100.0], false),
            // Without columns, the upper corners are free.
            (-339.0, -179.0, [0.0; 2], true),
            (339.0, -179.0, [0.0; 2], true),
            (341.0, -179.0, [0.0; 2], false),
            // One down to the lower edge leaves nothing below it.
            (-260.0, 200.0, [360.0, 0.0], false),
            (-260.0, 200.0, [380.0, 0.0], false),
        ] {
            let size = vec2(40.0, 60.0);
            let shown = in_sight(vec2(x, y), size, HALF, columns);
            assert_eq!(shown, seen, "{x}, {y} with {columns:?}");
        }
    }

    /// Nobody knows how large it is.
    #[test]
    fn a_picture_that_is_missing_is_in_sight_where_it_stands() {
        for (y, seen) in [
            (-181.0, false),
            (-170.0, true),
            (179.0, true),
            (190.0, false),
        ] {
            let shown = in_sight(vec2(0.0, y), Vec2::ZERO, HALF, [0.0; 2]);
            assert_eq!(shown, seen, "{y}");
        }
    }
}
