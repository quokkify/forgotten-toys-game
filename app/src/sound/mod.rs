//! What is heard of the game: which sounds there are, which take of one comes next and how loud it is.
//! `Speaker` only plays them, through the system in the app and through the browser in a page.

use std::collections::BTreeMap;
use std::ops::Range;

use client::Client;
use sim::defs::{ItemKind, Slot};

use crate::settings::Volume;

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native::Speaker;
#[cfg(target_arch = "wasm32")]
pub(crate) use web::Speaker;

/// Only what the owner has approved: `docs/audio/README.md` has the list.
const FILES: [&[u8]; 4] = [
    include_bytes!("../../sounds/shot_1.ogg"),
    include_bytes!("../../sounds/shot_2.ogg"),
    include_bytes!("../../sounds/shot_3.ogg"),
    include_bytes!("../../sounds/shot_4.ogg"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Sound {
    /// Of the weapon, whatever number of bullets it fires at a time.
    Shot,
}

impl Sound {
    /// Places in `FILES`.
    fn takes(self) -> Range<usize> {
        match self {
            Self::Shot => 0..4,
        }
    }
}

/// What has to be heard of the last frame of `client`, each sound once.
pub(crate) fn of(client: &Client) -> Vec<Sound> {
    let Some(bundle) = client.bundle() else {
        return Vec::new();
    };
    let items = &bundle.content.items;
    let by_weapon = client.shots().iter().any(|shot| {
        let kind = items.get(&shot.item).map(|item| &item.kind);
        matches!(
            kind,
            Some(ItemKind::Gear {
                slot: Slot::Weapon,
                ..
            })
        )
    });
    by_weapon.then_some(Sound::Shot).into_iter().collect()
}

/// A file that begins to play now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Played {
    /// Its place in `FILES`.
    pub file: usize,
    /// What its samples are multiplied by.
    pub gain: f32,
}

#[derive(Default)]
pub(crate) struct Mixer {
    /// The last take of each sound.
    last: BTreeMap<Sound, usize>,
    random: u32,
}

impl Mixer {
    pub fn mix(&mut self, sounds: &[Sound], volume: Volume) -> Vec<Played> {
        let gain = volume.of_effects();
        if gain == 0.0 {
            return Vec::new();
        }
        let played = sounds.iter().map(|&sound| Played {
            file: self.take(sound),
            gain,
        });
        played.collect()
    }

    /// Any but the last one, or a long burst would sound like a machine.
    fn take(&mut self, sound: Sound) -> usize {
        let takes = sound.takes();
        let next = match self.last.get(&sound).copied() {
            Some(last) if takes.len() > 1 => {
                let further = 1 + self.random() % (takes.len() - 1);
                takes.start + (last - takes.start + further) % takes.len()
            }
            _ => takes.start,
        };
        self.last.insert(sound, next);
        next
    }

    /// The generator of Numerical Recipes. Its high bits are the better ones.
    fn random(&mut self) -> usize {
        self.random = self
            .random
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        (self.random >> 16) as usize
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;

    use sha2::{Digest, Sha256};

    use super::*;

    const LOUD: Volume = Volume {
        all: 100,
        effects: 100,
    };

    #[test]
    fn a_sound_never_has_the_same_take_twice_in_a_row() {
        let mut mixer = Mixer::default();
        let mut last = None;
        let mut heard = BTreeSet::new();
        for _ in 0..200 {
            let played = mixer.mix(&[Sound::Shot], LOUD);
            let [Played { file, gain }] = played[..] else {
                panic!("one sound expected, got {played:?}");
            };
            assert_eq!(gain, 1.0, "as loud as it was approved");
            assert_ne!(Some(file), last);
            last = Some(file);
            heard.insert(file);
        }
        assert_eq!(Vec::from_iter(heard), [0, 1, 2, 3]);
    }

    #[test]
    fn a_sound_is_as_loud_as_the_player_wants() {
        let gain = |all, effects| {
            let played = Mixer::default().mix(&[Sound::Shot], Volume { all, effects });
            played.first().map(|played| played.gain)
        };
        assert_eq!(gain(100, 50), gain(50, 100));
        assert!(gain(50, 50) < gain(50, 100) && gain(50, 100) < gain(100, 100));
        // What cannot be heard is not played.
        assert_eq!((gain(0, 100), gain(100, 0)), (None, None));
        // Whoever edits the file cannot make it louder than it is.
        assert_eq!(gain(255, 200), Some(1.0));
    }

    /// The player of the game has to hear what the owner has approved, and nothing else.
    #[test]
    fn every_file_is_one_that_is_approved() {
        let game = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
        let list = fs::read_to_string(format!("{game}/docs/audio/README.md")).unwrap();
        let files = fs::read_dir(format!("{game}/app/sounds")).unwrap();
        let mut count = 0;
        for file in files {
            let file = file.unwrap();
            let name = file.file_name().into_string().unwrap();
            let link = format!("../../app/sounds/{name}");
            let row = list.lines().find(|line| line.contains(&link));
            let row = row.unwrap_or_else(|| panic!("{name} is not in the list"));
            assert!(row.contains("| интегрирован |"), "{row}");
            let sum = Sha256::digest(fs::read(file.path()).unwrap());
            let sum: String = sum.iter().map(|byte| format!("{byte:02x}")).collect();
            assert!(row.contains(&sum), "{name} is another file now: {sum}");
            count += 1;
        }
        assert_eq!(count, FILES.len());
    }
}
