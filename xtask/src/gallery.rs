//! One page with every picture of `data/sprites`, to look at them all at once.
// Until the command that uses it is there.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use sim::defs::{Action, Bundle, ItemKind, OwnSprite, Sprite};

pub struct File {
    /// With the extension, as it is in the folder.
    pub file: String,
    /// `None` if the picture cannot be read.
    pub size: Option<(u32, u32)>,
    pub bytes: u64,
}

#[derive(Default)]
pub struct Entry {
    /// The key in the game: `windup_mouse`, `windup_mouse.still`.
    pub name: String,
    pub placeholder: Option<File>,
    /// By the density, the smallest first: 2, 4, 8.
    pub ready: Vec<(u8, File)>,
    /// Files of this name with anything else after `@`.
    pub odd: Vec<File>,
}

/// Every picture of the folder with all of its files, whatever is wrong with them: the content
/// refuses a folder with one bad file, and this is where to see which. Sorted by the name, so a
/// pose stands right after its picture.
pub fn scan(dir: &Path) -> io::Result<Vec<Entry>> {
    let mut entries: BTreeMap<String, Entry> = BTreeMap::new();
    for item in fs::read_dir(dir)? {
        let path = item?.path();
        if !path.is_file() || path.extension().is_none_or(|e| e != "png") {
            continue;
        }
        let (Some(stem), Some(file)) = (path.file_stem(), path.file_name()) else {
            continue;
        };
        let stem = stem.to_string_lossy();
        let file = File {
            file: file.to_string_lossy().into_owned(),
            size: image::image_dimensions(&path).ok(),
            bytes: fs::metadata(&path).map_or(0, |data| data.len()),
        };
        let (name, suffix) = match stem.rsplit_once('@') {
            Some((name, suffix)) => (name, Some(suffix)),
            None => (&*stem, None),
        };
        let entry = entries.entry(name.to_owned()).or_default();
        let mut known = Sprite::DENSITIES[1..].iter();
        match suffix {
            None => entry.placeholder = Some(file),
            Some(suffix) => match known.find(|density| suffix == format!("{density}x")) {
                Some(&density) => entry.ready.push((density, file)),
                None => entry.odd.push(file),
            },
        }
    }
    Ok(entries
        .into_iter()
        .map(|(name, mut entry)| {
            entry.name = name;
            entry.ready.sort_by_key(|(density, _)| *density);
            entry.odd.sort_by(|a, b| a.file.cmp(&b.file));
            entry
        })
        .collect())
}

/// In the order of the sections of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Class,
    Enemy,
    Item,
    Bullet,
    Map,
    Code,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Self::Class => "Классы",
            Self::Enemy => "Враги",
            Self::Item => "Вещи",
            Self::Bullet => "Пули",
            Self::Map => "Карты",
            Self::Code => "Рисует код",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Use {
    pub group: Group,
    /// Whose it is, for the caption: the name of a class, an enemy or an item as the player
    /// reads it, the id of a pattern, the name of a map. Empty for `Code`.
    pub what: String,
}

/// By the name of the sprite. Every list is sorted and has nothing twice.
pub type Uses = BTreeMap<String, Vec<Use>>;

/// Where the game that loads this content draws every sprite.
pub fn uses(bundle: &Bundle) -> Uses {
    let mut uses = Uses::new();
    let mut add = |sprite: &str, group: Group, what: &str| {
        let what = what.to_owned();
        uses.entry(sprite.to_owned())
            .or_default()
            .push(Use { group, what });
    };
    let content = &bundle.content;
    for class in content.classes.values() {
        add(&class.sprite, Group::Class, &class.name);
    }
    for enemy in content.enemies.values() {
        add(&enemy.sprite, Group::Enemy, &enemy.name);
        for action in enemy.phases.iter().flat_map(|phase| &phase.actions) {
            // As `content` names the sprite of a pose. An empty one is the usual look.
            if let Action::Pose(pose) = action
                && !pose.is_empty()
            {
                let sprite = format!("{}.{pose}", enemy.sprite);
                add(&sprite, Group::Enemy, &enemy.name);
            }
        }
    }
    for item in content.items.values() {
        add(&item.sprite, Group::Item, &item.name);
        if let ItemKind::Gear {
            shot: Some(shot), ..
        } = &item.kind
        {
            add(&shot.sprite, Group::Item, &item.name);
        }
    }
    for (id, pattern) in &content.patterns {
        add(&pattern.sprite, Group::Bullet, &id.0);
    }
    for (name, map) in &bundle.maps {
        // With the tops of its walls, also of those that have none.
        for sprite in map.sprites() {
            add(&sprite, Group::Map, name);
        }
    }
    for sprite in OwnSprite::ALL {
        add(sprite.name(), Group::Code, "");
    }
    for list in uses.values_mut() {
        list.sort();
        list.dedup();
    }
    uses
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use image::RgbaImage;
    use tempfile::TempDir;

    use super::*;

    fn png(dir: &Path, file: &str, width: u32, height: u32) {
        RgbaImage::new(width, height).save(dir.join(file)).unwrap();
    }

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.name.as_str()).collect()
    }

    #[test]
    fn a_picture_gathers_its_files() {
        let dir = TempDir::new().unwrap();
        png(dir.path(), "toy.png", 21, 24);
        png(dir.path(), "toy@8x.png", 168, 192);
        png(dir.path(), "toy@2x.png", 42, 48);
        png(dir.path(), "toy.still.png", 21, 24);

        let entries = scan(dir.path()).unwrap();

        assert_eq!(names(&entries), ["toy", "toy.still"]);
        let toy = &entries[0];
        let placeholder = toy.placeholder.as_ref().unwrap();
        assert_eq!(placeholder.size, Some((21, 24)));
        assert!(placeholder.bytes > 0);
        let ready: Vec<_> = toy.ready.iter().map(|(d, f)| (*d, f.size)).collect();
        assert_eq!(ready, [(2, Some((42, 48))), (8, Some((168, 192)))]);
    }

    #[test]
    fn what_is_wrong_is_shown_and_not_fatal() {
        let dir = TempDir::new().unwrap();
        png(dir.path(), "dog@8x.png", 168, 192);
        png(dir.path(), "toy.png", 21, 24);
        png(dir.path(), "toy@3x.png", 63, 72);
        fs::write(dir.path().join("bad.png"), b"no").unwrap();
        fs::write(dir.path().join("notes.txt"), b"no").unwrap();
        fs::create_dir(dir.path().join("old")).unwrap();

        let entries = scan(dir.path()).unwrap();

        assert_eq!(names(&entries), ["bad", "dog", "toy"]);
        assert_eq!(entries[0].placeholder.as_ref().unwrap().size, None);
        assert!(entries[1].placeholder.is_none());
        assert_eq!(entries[1].ready[0].0, 8);
        assert_eq!(entries[2].odd[0].file, "toy@3x.png");
    }

    fn bundle() -> Bundle {
        content::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../data")).unwrap()
    }

    #[test]
    fn the_game_says_where_a_sprite_is_used() {
        let bundle = bundle();
        let uses = uses(&bundle);
        let groups = |name: &str| {
            let mut groups: Vec<_> = uses[name].iter().map(|u| u.group).collect();
            groups.dedup();
            groups
        };
        assert_eq!(uses["shot_player"].len(), 5, "every musket fires it");
        assert_eq!(groups("toy_soldier"), [Group::Class]);
        assert_eq!(groups("windup_mouse.still"), [Group::Enemy]);
        assert_eq!(groups("shot_player"), [Group::Item]);
        assert_eq!(groups("bullet_enemy"), [Group::Bullet]);
        assert_eq!(groups("shadow"), [Group::Code]);
        assert!(groups("floor_wood").contains(&Group::Map));
        assert!(uses["floor_wood"].iter().any(|u| u.what == "arena"));
        // Every sprite of the game is used somewhere: nothing is loaded for nothing.
        for name in bundle.sprites.keys() {
            assert!(uses.contains_key(name), "{name}");
        }
    }
}
