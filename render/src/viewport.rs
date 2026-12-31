use glam::{UVec2, Vec2, uvec2, vec2};
use serde::{Deserialize, Serialize};

/// The widest shape of a field: monitors sold as 21:9 have up to 12:5.
const WIDEST: UVec2 = uvec2(12, 5);
const NARROWEST: UVec2 = uvec2(4, 3);

/// Where the field is in a window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// Pixels per point.
    pub scale: f32,
    /// The top left corner of the field, in pixels. On the other sides, just as much is left.
    pub origin: UVec2,
    /// The way from the middle of the field to its bottom right corner, in points.
    pub half: Vec2,
}

/// The field of a window of `window` pixels fills it, except for one of an extreme shape. Its scale
/// is the largest that leaves room for what everyone sees. The rest of the window shows more.
pub fn viewport(window: UVec2) -> Viewport {
    // One that is folded up has no pixels at all.
    let window = window.max(UVec2::ONE);
    let limit = uvec2(
        (window.y * WIDEST.x).div_ceil(WIDEST.y),
        (window.x * NARROWEST.y).div_ceil(NARROWEST.x),
    );
    let origin = window.saturating_sub(limit) / 2;
    let size = (window - 2 * origin).as_vec2();
    let scale = (size / (2.0 * Viewport::BASE_HALF)).min_element();
    Viewport {
        scale,
        origin,
        // Rounding must not take anything away.
        half: (size / (2.0 * scale)).max(Viewport::BASE_HALF),
    }
}

impl Viewport {
    /// `half` of what is seen in every window. A fight has to be fair for whoever sees no more.
    pub const BASE_HALF: Vec2 = vec2(320.0, 180.0);
    /// The panels of the app may cover the upper corners of the field: so much of it on either side.
    pub const PANEL_WIDTH: f32 = 130.0;

    /// From points from the middle of the field to pixels of the window.
    pub(crate) fn to_pixels(self, point: Vec2) -> Vec2 {
        self.origin.as_vec2() + (point + self.half) * self.scale
    }

    /// Where a sprite of `size` points stands on `foot`, the middle of its lower edge: the top left
    /// corner and the size, both in pixels of the window.
    pub fn upright(self, foot: Vec2, size: Vec2) -> [Vec2; 2] {
        // On a whole pixel, or it would shimmer while the camera moves.
        let corner = self.to_pixels(foot - vec2(size.x / 2.0, size.y)).round();
        [corner, size * self.scale]
    }

    /// From pixels of the window to points from the middle of the field.
    pub fn to_points(self, pixel: Vec2) -> Vec2 {
        (pixel - self.origin.as_vec2()) / self.scale - self.half
    }
}

/// Which bars are drawn under the figure of the player. Those of everyone else are always there.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Bars {
    #[default]
    HealthAndMana,
    Health,
    Hidden,
}

/// A field, what the app has put over it and what the player wants to see on it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Field {
    /// As in `Viewport`.
    pub half: Vec2,
    /// How high the panels in the upper left and in the upper right corner are, in points. Zero for
    /// one that is not there.
    pub columns: [f32; 2],
    pub bars: Bars,
}

/// With nothing over it.
impl From<Vec2> for Field {
    fn from(half: Vec2) -> Self {
        Self {
            half,
            columns: [0.0; 2],
            bars: Bars::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::vec2;

    use super::*;

    #[test]
    fn an_upright_sprite_stands_on_its_foot() {
        let field = viewport(uvec2(1280, 720));
        let [corner, size] = field.upright(Vec2::ZERO, vec2(21.0, 24.0));
        assert_eq!((corner, size), (vec2(619.0, 312.0), vec2(42.0, 48.0)));
    }
}
