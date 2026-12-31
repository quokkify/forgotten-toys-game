use glam::{UVec2, Vec2, vec2};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Map {
    pub size: UVec2,
    /// Sprite name of every tile, row by row. A solid tile carries the wall sprite. An empty name
    /// is a tile where only the backdrop is.
    pub floor: Vec<String>,
    pub solid: Vec<bool>,
    pub circle: Option<(Vec2, f32)>,
    pub spawn: Vec2,
    pub portal: Option<(Vec2, f32)>,
    /// Pictures that lie on the floor.
    pub decals: Vec<(Vec2, String)>,
    /// Pictures that stand upright. They are in nobody's way, and may be outside the map.
    pub props: Vec<(Vec2, String)>,
    /// The picture under everything, repeated over the whole world.
    pub backdrop: Option<String>,
}

impl Map {
    /// Whether a body of `radius` centred at `p` overlaps a wall, the map edge or the circle edge.
    pub fn blocked(&self, p: Vec2, radius: f32) -> bool {
        let (low, high) = (p - radius, p + radius);
        // Negated so that a NaN position counts as outside.
        if !(low.cmpge(Vec2::ZERO).all() && high.cmple(self.size.as_vec2()).all()) {
            return true;
        }
        if let Some((centre, limit)) = self.circle
            && p.distance(centre) + radius > limit
        {
            return true;
        }
        let first = low.floor().as_uvec2();
        let last = high.floor().as_uvec2().min(self.size - 1);
        (first.y..=last.y).any(|y| {
            (first.x..=last.x).any(|x| {
                let tile = vec2(x as f32, y as f32);
                self.solid[(y * self.size.x + x) as usize]
                    && (p.floor() == tile
                        || p.distance_squared(p.clamp(tile, tile + 1.0)) < radius * radius)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use glam::uvec2;

    use super::*;

    /// 5×4 tiles with one wall tile at (2, 1).
    fn room() -> Map {
        let mut solid = vec![false; 20];
        solid[7] = true;
        Map {
            size: uvec2(5, 4),
            floor: vec!["floor".to_owned(); 20],
            solid,
            circle: None,
            spawn: vec2(0.5, 0.5),
            portal: None,
            decals: Vec::new(),
            props: Vec::new(),
            backdrop: None,
        }
    }

    #[test]
    fn walls_block_a_body_that_overlaps_them() {
        let m = room();
        assert!(m.blocked(vec2(2.5, 1.5), 0.3));
        assert!(m.blocked(vec2(1.8, 1.5), 0.3));
        assert!(!m.blocked(vec2(1.69, 1.5), 0.3));
        assert!(!m.blocked(vec2(1.75, 0.75), 0.3));
        assert!(m.blocked(vec2(2.5, 1.5), 0.0));
    }

    #[test]
    fn everything_outside_the_map_is_blocked() {
        let m = room();
        assert!(!m.blocked(vec2(0.3, 0.3), 0.3));
        assert!(m.blocked(vec2(0.2, 2.0), 0.3));
        assert!(m.blocked(vec2(2.0, 3.8), 0.3));
        assert!(m.blocked(vec2(-3.0, 2.0), 0.0));
        assert!(m.blocked(vec2(f32::NAN, 2.0), 0.3));
    }

    #[test]
    fn circle_limits_the_body_not_just_the_centre() {
        let m = Map {
            circle: Some((vec2(2.5, 2.0), 1.5)),
            ..room()
        };
        assert!(!m.blocked(vec2(2.5, 3.19), 0.3));
        assert!(m.blocked(vec2(2.5, 3.21), 0.3));
    }
}
