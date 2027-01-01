//! Through the system. Without a device for sound, or on a system for which the game is not made yet,
//! nothing is heard and everything else goes on.

use std::io::Cursor;

use std::fmt::Debug;

use anyhow::{Context, anyhow};
use kira::backend::Backend;
use kira::sound::static_sound::StaticSoundData;
use kira::{AudioManager, AudioManagerSettings, DefaultBackend};

use super::{FILES, Played};

pub(crate) struct Speaker(Option<Ready>);

struct Ready<B: Backend = DefaultBackend> {
    manager: AudioManager<B>,
    files: Vec<StaticSoundData>,
    /// Whether a sound could not be played. The next ones will not be better off.
    failed: bool,
}

impl Speaker {
    pub fn new() -> Self {
        let ready = Ready::new();
        Self(
            ready
                .inspect_err(|error| log::warn!("there will be no sound: {error:#}"))
                .ok(),
        )
    }

    pub fn play(&mut self, played: &[Played]) {
        if let Some(error) = self.0.as_mut().and_then(|ready| ready.play(played)) {
            log::warn!("a sound is not played: {error:#}");
        }
    }
}

impl<B: Backend> Ready<B>
where
    B::Settings: Default,
    B::Error: Debug,
{
    fn new() -> anyhow::Result<Self> {
        let manager = AudioManager::new(AudioManagerSettings::default());
        Ok(Self {
            files: decoded()?,
            manager: manager.map_err(|error| anyhow!("no device: {error:?}"))?,
            failed: false,
        })
    }

    /// Returns what has gone wrong, but only the first time.
    fn play(&mut self, played: &[Played]) -> Option<anyhow::Error> {
        let mut trouble = None;
        for Played { file, gain } in played {
            let sound = self.files[*file].volume(20.0 * gain.log10());
            if let Err(error) = self.manager.play(sound) {
                trouble = Some(anyhow!("{error}"));
            }
        }
        trouble.filter(|_| !std::mem::replace(&mut self.failed, true))
    }
}

fn decoded() -> anyhow::Result<Vec<StaticSoundData>> {
    let files = FILES.iter().enumerate().map(|(number, file)| {
        StaticSoundData::from_cursor(Cursor::new(*file))
            .with_context(|| format!("file {number} is broken"))
    });
    files.collect()
}

#[cfg(test)]
mod tests {
    use kira::backend::mock::MockBackend;

    use super::*;

    const SHOT: Played = Played { file: 0, gain: 1.0 };

    /// As they were approved: a fifth of a second each, and equally loud.
    #[test]
    fn every_file_is_decoded_as_it_was_made() {
        let files = decoded().unwrap();
        assert_eq!(files.len(), FILES.len());
        for file in files {
            assert_eq!((file.sample_rate, file.num_frames()), (48_000, 9_600));
            let peak = file.frames.iter().map(|frame| frame.left.abs());
            let peak = peak.fold(0.0, f32::max);
            assert!((0.43..0.51).contains(&peak), "{peak}");
        }
    }

    #[test]
    fn without_a_device_nothing_happens() {
        Speaker(None).play(&[SHOT]);
    }

    /// Regression guard: nothing comes to an end on a device that is gone, and there is no room for
    /// more and more. Every further shot was worth a line in the log.
    #[test]
    fn a_device_that_is_gone_is_told_of_once() {
        let mut ready = Ready::<MockBackend>::new().unwrap();
        let told = (0..1000).filter_map(|_| ready.play(&[SHOT]));
        assert_eq!(told.count(), 1);
    }
}
