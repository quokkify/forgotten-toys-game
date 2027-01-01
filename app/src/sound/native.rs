//! Through the system. Without a device for sound, or on a system for which the game is not made yet,
//! nothing is heard and everything else goes on.

use std::fmt::Debug;
use std::io::Cursor;
use std::time::Duration;

use anyhow::{Context, anyhow};
use kira::backend::Backend;
use kira::sound::PlaybackState;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use kira::{AudioManager, AudioManagerSettings, DefaultBackend, Tween};

use super::{FILES, HUSH, Played};

pub(crate) struct Speaker(Option<Ready>);

struct Ready<B: Backend = DefaultBackend> {
    manager: AudioManager<B>,
    files: Vec<StaticSoundData>,
    /// What may still be heard.
    voices: Vec<StaticSoundHandle>,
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
            voices: Vec::new(),
            manager: manager.map_err(|error| anyhow!("no device: {error:?}"))?,
            failed: false,
        })
    }

    /// Returns what has gone wrong, but only the first time.
    fn play(&mut self, played: &[Played]) -> Option<anyhow::Error> {
        self.voices
            .retain(|voice| voice.state() != PlaybackState::Stopped);
        if played.iter().any(|played| played.alone) {
            let hush = Tween {
                duration: Duration::from_secs_f32(HUSH),
                ..Tween::default()
            };
            for voice in &mut self.voices {
                voice.stop(hush);
            }
        }
        let mut trouble = None;
        for Played { file, gain, .. } in played {
            let sound = self.files[*file].volume(20.0 * gain.log10());
            match self.manager.play(sound) {
                Ok(voice) => self.voices.push(voice),
                Err(error) => trouble = Some(anyhow!("{error}")),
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
    use crate::sound::Sound;

    const SHOT: Played = Played {
        file: 13,
        gain: 1.0,
        alone: false,
    };

    /// As they were approved: so long, and with such a peak.
    #[test]
    fn every_file_is_decoded_as_it_was_made() {
        let files = decoded().unwrap();
        assert_eq!(files.len(), FILES.len());
        for (sound, seconds, peaks) in [
            (Sound::Hurt, 0.3, 0.70..0.72),
            (Sound::Shot, 0.2, 0.43..0.51),
            (Sound::Hit, 0.09, 0.42..0.46),
            (Sound::Warning, 0.5, 0.42..0.46),
            (Sound::Volley, 0.4, 0.47..0.55),
            (Sound::Tea, 0.42, 0.40..0.44),
            (Sound::Death, 5.2, 0.65..0.66),
            (Sound::Bag, 0.32, 0.22..0.34),
        ] {
            for file in &files[sound.takes()] {
                assert_eq!(file.sample_rate, 48_000);
                assert_eq!(file.duration().as_secs_f32(), seconds);
                let peak = file.frames.iter().map(|frame| frame.left.abs());
                let peak = peak.fold(0.0, f32::max);
                assert!(peaks.contains(&peak), "{sound:?}: {peak}");
            }
        }
    }

    #[test]
    fn what_is_heard_alone_stops_the_rest() {
        let mut ready = Ready::<MockBackend>::new().unwrap();
        ready.manager.backend_mut().set_sample_rate(48_000);
        // So many seconds go by.
        let pass = |ready: &mut Ready<MockBackend>, seconds: f32| {
            // That is how many frames the library asks for at a time.
            for _ in 0..(seconds * 48_000.0 / 128.0) as usize {
                let backend = ready.manager.backend_mut();
                backend.on_start_processing();
                backend.process();
            }
        };
        let goes_on = |ready: &Ready<MockBackend>| {
            let states = ready.voices.iter().map(StaticSoundHandle::state);
            states
                .filter(|state| *state == PlaybackState::Playing)
                .count()
        };
        assert!(ready.play(&[SHOT, SHOT]).is_none());
        pass(&mut ready, 0.05);
        assert_eq!(goes_on(&ready), 2);
        let death = Played {
            file: Sound::Death.takes().start,
            gain: 1.0,
            alone: true,
        };
        assert!(ready.play(&[death]).is_none());
        pass(&mut ready, 0.05);
        assert_eq!(goes_on(&ready), 1);
        // Those that are over are not kept.
        assert!(ready.play(&[SHOT]).is_none());
        assert_eq!(ready.voices.len(), 2);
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
