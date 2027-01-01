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
const FILES: [&[u8]; 29] = [
    include_bytes!("../../sounds/bag_1.ogg"),
    include_bytes!("../../sounds/bag_2.ogg"),
    include_bytes!("../../sounds/bag_3.ogg"),
    include_bytes!("../../sounds/bag_4.ogg"),
    include_bytes!("../../sounds/death.ogg"),
    include_bytes!("../../sounds/hit_1.ogg"),
    include_bytes!("../../sounds/hit_2.ogg"),
    include_bytes!("../../sounds/hit_3.ogg"),
    include_bytes!("../../sounds/hit_4.ogg"),
    include_bytes!("../../sounds/hurt_1.ogg"),
    include_bytes!("../../sounds/hurt_2.ogg"),
    include_bytes!("../../sounds/hurt_3.ogg"),
    include_bytes!("../../sounds/hurt_4.ogg"),
    include_bytes!("../../sounds/shot_1.ogg"),
    include_bytes!("../../sounds/shot_2.ogg"),
    include_bytes!("../../sounds/shot_3.ogg"),
    include_bytes!("../../sounds/shot_4.ogg"),
    include_bytes!("../../sounds/tea_1.ogg"),
    include_bytes!("../../sounds/tea_2.ogg"),
    include_bytes!("../../sounds/tea_3.ogg"),
    include_bytes!("../../sounds/tea_4.ogg"),
    include_bytes!("../../sounds/volley_1.ogg"),
    include_bytes!("../../sounds/volley_2.ogg"),
    include_bytes!("../../sounds/volley_3.ogg"),
    include_bytes!("../../sounds/volley_4.ogg"),
    include_bytes!("../../sounds/warning_1.ogg"),
    include_bytes!("../../sounds/warning_2.ogg"),
    include_bytes!("../../sounds/warning_3.ogg"),
    include_bytes!("../../sounds/warning_4.ogg"),
];

/// In so many seconds, the rest falls silent for a sound that is heard alone. At once, it would click.
const HUSH: f32 = 0.03;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Sound {
    /// The character is lost.
    Death,
    /// Something has hit the player.
    Hurt,
    /// An attack that reaches as far as the player is half a second away.
    Warning,
    /// The player has drunk a cup of tea and is better.
    Tea,
    /// What a beaten boss has left for the player has fallen on the rug.
    Bag,
    /// The player has used the volley.
    Volley,
    /// Of the weapon, whatever number of bullets it fires at a time.
    Shot,
    /// The player has hit an enemy.
    Hit,
}

impl Sound {
    /// Places in `FILES`.
    pub fn takes(self) -> Range<usize> {
        match self {
            Self::Bag => 0..4,
            Self::Death => 4..5,
            Self::Hit => 5..9,
            Self::Hurt => 9..13,
            Self::Shot => 13..17,
            Self::Tea => 17..21,
            Self::Volley => 21..25,
            Self::Warning => 25..29,
        }
    }

    /// For how many seconds after it has begun it is not heard again.
    fn rest(self) -> f64 {
        match self {
            // Or the blows of a whole swarm would run together into one crunch.
            Self::Hurt => 0.12,
            // As long as it is, so that the bullets of a volley do not pile up.
            Self::Hit => 0.09,
            // Half a second lies between two attacks of an enemy, and those of a swarm come anyhow.
            Self::Warning => 0.3,
            // The weapon, the volley and the tea see to it themselves. Nobody dies twice, and a boss
            // leaves one bag.
            Self::Shot | Self::Volley | Self::Tea | Self::Death | Self::Bag => 0.0,
        }
    }
}

/// What has to be heard of the last frame of `client`, each sound once and the most important first.
pub(crate) fn of(client: &Client) -> Vec<Sound> {
    let Some(bundle) = client.bundle() else {
        return Vec::new();
    };
    let items = &bundle.content.items;
    let fired = |from: Slot| {
        client.shots().iter().any(|shot| {
            let kind = items.get(&shot.item).map(|item| &item.kind);
            matches!(kind, Some(ItemKind::Gear { slot, .. }) if *slot == from)
        })
    };
    let hurt = client.hurt();
    let hit = client.dealt() > 0;
    let warned = client.warnings() > 0;
    let better = client.teas() > 0;
    let sounds = [
        (client.died(), Sound::Death),
        (hurt, Sound::Hurt),
        (warned, Sound::Warning),
        (better, Sound::Tea),
        (client.bags() > 0, Sound::Bag),
        (fired(Slot::Ability), Sound::Volley),
        (fired(Slot::Weapon), Sound::Shot),
        (hit, Sound::Hit),
    ];
    let sounds = sounds.into_iter().filter(|(heard, _)| *heard);
    sounds.map(|(_, sound)| sound).collect()
}

/// A file that begins to play now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Played {
    /// Its place in `FILES`.
    pub file: usize,
    /// What its samples are multiplied by.
    pub gain: f32,
    /// Whether everything else that is still heard has to stop for it.
    pub alone: bool,
}

#[derive(Default)]
pub(crate) struct Mixer {
    /// The last take of each sound, and when it began.
    last: BTreeMap<Sound, (usize, f64)>,
    random: u32,
}

impl Mixer {
    /// `now` is in seconds.
    pub fn mix(&mut self, sounds: &[Sound], volume: Volume, now: f64) -> Vec<Played> {
        let gain = volume.of_effects();
        if gain == 0.0 {
            return Vec::new();
        }
        let alone = sounds.contains(&Sound::Death);
        let sounds = if alone { &[Sound::Death] } else { sounds };
        let played = sounds.iter().filter_map(|&sound| {
            let last = self.last.get(&sound).copied();
            if last.is_some_and(|(_, began)| now - began < sound.rest()) {
                return None;
            }
            let file = self.take(sound, last.map(|(file, _)| file));
            self.last.insert(sound, (file, now));
            Some(Played { file, gain, alone })
        });
        played.collect()
    }

    /// Any but the last one, or a long burst would sound like a machine.
    fn take(&mut self, sound: Sound, last: Option<usize>) -> usize {
        let takes = sound.takes();
        match last {
            Some(last) if takes.len() > 1 => {
                let further = 1 + self.random() % (takes.len() - 1);
                takes.start + (last - takes.start + further) % takes.len()
            }
            _ => takes.start,
        }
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
        let mut all = BTreeSet::new();
        for sound in [
            Sound::Death,
            Sound::Hurt,
            Sound::Warning,
            Sound::Tea,
            Sound::Bag,
            Sound::Volley,
            Sound::Shot,
            Sound::Hit,
        ] {
            let mut mixer = Mixer::default();
            let mut last = None;
            let mut heard = BTreeSet::new();
            for second in 0..200 {
                let played = mixer.mix(&[sound], LOUD, f64::from(second));
                let [Played { file, gain, alone }] = played[..] else {
                    panic!("one sound expected, got {played:?}");
                };
                assert_eq!(gain, 1.0, "as loud as it was approved");
                assert_eq!(alone, sound == Sound::Death);
                assert!(sound.takes().len() == 1 || Some(file) != last);
                last = Some(file);
                heard.insert(file);
            }
            assert_eq!(heard.len(), sound.takes().len(), "{sound:?}: {heard:?}");
            all.extend(heard);
        }
        assert_eq!(
            all.len(),
            FILES.len(),
            "no file is for two sounds, or for none"
        );
    }

    /// Under a hail of bullets it would be one long crunch.
    #[test]
    fn blows_are_not_heard_again_at_once_but_the_shot_is() {
        let mut mixer = Mixer::default();
        let mut count = |sound, start: u32| {
            // Sixty-fourths are exact, and no time to rest is a whole number of them.
            let frames = (start..start + 64).map(|frame| f64::from(frame) / 64.0);
            let heard = frames.map(|now| mixer.mix(&[sound], LOUD, now).len());
            heard.sum::<usize>()
        };
        assert_eq!(count(Sound::Hurt, 0), 8);
        assert_eq!(count(Sound::Hit, 64), 11);
        assert_eq!(count(Sound::Shot, 128), 64);
        assert_eq!(count(Sound::Warning, 192), 4);

        // One does not silence the other.
        let both = [Sound::Hurt, Sound::Shot];
        assert_eq!(mixer.mix(&both, LOUD, 5.0).len(), 2);
        let [shot] = mixer.mix(&both, LOUD, 5.05)[..] else {
            panic!("only the shot is heard");
        };
        assert!(Sound::Shot.takes().contains(&shot.file));
    }

    /// The emptiness around it belongs to the sound.
    #[test]
    fn nothing_begins_together_with_a_death() {
        let all = [Sound::Hurt, Sound::Death, Sound::Shot, Sound::Hit];
        let played = Mixer::default().mix(&all, LOUD, 0.0);
        let [Played { file, alone, .. }] = played[..] else {
            panic!("one sound expected, got {played:?}");
        };
        assert!(Sound::Death.takes().contains(&file) && alone);
    }

    #[test]
    fn a_sound_is_as_loud_as_the_player_wants() {
        let gain = |all, effects| {
            let volume = Volume { all, effects };
            let played = Mixer::default().mix(&[Sound::Shot], volume, 0.0);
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
            let bytes = fs::read(file.path()).unwrap();
            let played = FILES.iter().filter(|known| **known == bytes);
            assert_eq!(played.count(), 1, "{name} is not played, or twice");
            let sum = Sha256::digest(&bytes);
            let sum: String = sum.iter().map(|byte| format!("{byte:02x}")).collect();
            assert!(row.contains(&sum), "{name} is another file now: {sum}");
            count += 1;
        }
        assert_eq!(count, FILES.len());
    }
}
