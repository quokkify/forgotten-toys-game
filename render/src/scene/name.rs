//! What the sprites of a scene are called.

use glam::UVec2;
use sim::defs::OwnSprite;
use sim::map::{Block, Map};

/// Made from an `OwnSprite`, a `String` of the content, or a tile or a block of a map. One that is
/// written out in the code does not compile: `content` would not know of it when it decides which map
/// needs a sprite. It knows every `OwnSprite`. What the content names, it has to collect in
/// `sprites_of` and `Map::sprites`, and that includes what `Scene::variant` and `EnemyView::sprite`
/// put together.
#[derive(Clone, Copy)]
pub(super) struct Name<'a>(&'a str);

impl<'a> Name<'a> {
    pub fn of_tile(map: &'a Map, tile: UVec2) -> Self {
        Self(map.name(tile))
    }

    pub fn of_block(map: &'a Map, block: &Block) -> Self {
        Self(&map.names[usize::from(block.name)])
    }

    pub fn get(self) -> &'a str {
        self.0
    }
}

impl<'a> From<&'a String> for Name<'a> {
    fn from(name: &'a String) -> Self {
        Self(name)
    }
}

impl From<OwnSprite> for Name<'_> {
    fn from(sprite: OwnSprite) -> Self {
        Self(sprite.name())
    }
}
