//! What the sprites of a scene are called.

use sim::defs::OwnSprite;

/// Made from an `OwnSprite` or from a `String` of the content. One that is written out in the code
/// does not compile: `content` would not know of it when it decides which map needs a sprite. It
/// knows every `OwnSprite`. What the content names, it has to collect in `sprites_of` and
/// `Map::sprites`, and that includes what `Scene::variant` and `EnemyView::sprite` put together.
#[derive(Clone, Copy)]
pub(super) struct Name<'a>(&'a str);

impl<'a> Name<'a> {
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
