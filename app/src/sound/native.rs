//! Through the system. Without a device for sound, or on a system for which the game is not made yet,
//! nothing is heard and everything else goes on.

use std::collections::BTreeSet;
use std::fmt::Debug;
use std::io::Cursor;
use std::time::Duration;

use anyhow::{Context, anyhow};
use kira::backend::Backend;
use kira::sound::PlaybackState;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use kira::sound::streaming::{StreamingSoundData, StreamingSoundHandle};
use kira::{AudioManager, AudioManagerSettings, DefaultBackend, Tween};

use super::tape::Tape;
use super::{BEGIN, FILES, HUSH, Music, Played};

pub(super) const RECORDING: &[u8] = include_bytes!("../../sounds/music/attic.ogg");

pub(crate) struct Speaker(Option<Ready>);

struct Ready<B: Backend = DefaultBackend> {
    manager: AudioManager<B>,
    files: Vec<StaticSoundData>,
    /// What may still be heard.
    voices: Vec<StaticSoundHandle>,
    /// As long as there has to be music.
    tune: Option<Tune>,
    /// Whether a sound could not be played. The next ones will not be better off.
    failed: bool,
    /// What the device has complained of so far.
    told: BTreeSet<String>,
}

struct Tune {
    /// `None` if it cannot be played.
    handle: Option<StreamingSoundHandle<anyhow::Error>>,
    gain: f32,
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

    /// For every frame.
    pub fn music(&mut self, music: Music) {
        let Some(ready) = &mut self.0 else {
            return;
        };
        if let Some(error) = ready.music(music) {
            log::warn!("the music is not played: {error:#}");
        }
        for complaint in ready.complaints(complaint) {
            log::warn!("the device for sound: {complaint}");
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
            tune: None,
            manager: manager.map_err(|error| anyhow!("no device: {error:?}"))?,
            failed: false,
            told: BTreeSet::new(),
        })
    }

    /// Returns what has gone wrong, but only the first time.
    fn play(&mut self, played: &[Played]) -> Option<anyhow::Error> {
        self.voices
            .retain(|voice| voice.state() != PlaybackState::Stopped);
        if played.iter().any(|played| played.alone) {
            for voice in &mut self.voices {
                voice.stop(within(HUSH));
            }
        }
        let mut trouble = None;
        for Played { file, gain, .. } in played {
            let sound = self.files[*file].volume(decibels(*gain));
            match self.manager.play(sound) {
                Ok(voice) => self.voices.push(voice),
                Err(error) => trouble = Some(anyhow!("{error}")),
            }
        }
        self.once(trouble)
    }

    /// Returns what has gone wrong, like `play`. Then there is no other attempt until the next time
    /// that the music begins.
    fn music(&mut self, music: Music) -> Option<anyhow::Error> {
        match (music, &mut self.tune) {
            (Music::Silent { within: time }, tune) => {
                if let Some(mut handle) = tune.take().and_then(|tune| tune.handle) {
                    handle.stop(within(time));
                }
                None
            }
            (Music::Plays { gain }, Some(tune)) => {
                let mut trouble = None;
                if let Some(handle) = &mut tune.handle {
                    if tune.gain != gain {
                        handle.set_volume(decibels(gain), within(HUSH));
                    }
                    trouble = handle.pop_error();
                }
                tune.gain = gain;
                self.once(trouble)
            }
            (Music::Plays { gain }, None) => {
                let (handle, trouble) = match self.begin(gain) {
                    Ok(handle) => (Some(handle), None),
                    Err(error) => (None, Some(error)),
                };
                self.tune = Some(Tune { handle, gain });
                self.once(trouble)
            }
        }
    }

    fn begin(&mut self, gain: f32) -> anyhow::Result<StreamingSoundHandle<anyhow::Error>> {
        let sound = StreamingSoundData::from_decoder(Tape::new(RECORDING)?)
            .loop_region(..)
            .volume(decibels(gain))
            .fade_in_tween(within(BEGIN));
        self.manager.play(sound).map_err(|error| anyhow!("{error}"))
    }

    /// Takes everything out of `next` and returns what the device has not said before.
    fn complaints(&mut self, mut next: impl FnMut(&mut B) -> Option<String>) -> Vec<String> {
        let mut new = Vec::new();
        while let Some(complaint) = next(self.manager.backend_mut()) {
            if self.told.insert(complaint.clone()) {
                new.push(complaint);
            }
        }
        new
    }

    fn once(&mut self, trouble: Option<anyhow::Error>) -> Option<anyhow::Error> {
        trouble.filter(|_| !std::mem::replace(&mut self.failed, true))
    }
}

/// The oldest one that nobody has asked for yet: the device is gone, say, or the sound goes to another.
#[cfg(target_os = "macos")]
fn complaint(backend: &mut DefaultBackend) -> Option<String> {
    backend.pop_error().map(|error| error.to_string())
}

/// Elsewhere there is no device.
#[cfg(not(target_os = "macos"))]
fn complaint(_: &mut DefaultBackend) -> Option<String> {
    None
}

fn within(seconds: f32) -> Tween {
    Tween {
        duration: Duration::from_secs_f32(seconds),
        ..Tween::default()
    }
}

fn decibels(gain: f32) -> f32 {
    20.0 * gain.log10()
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
    use std::thread;

    use kira::Frame;
    use kira::backend::mock::MockBackend;
    use kira::sound::streaming::Decoder;

    use super::*;
    use crate::sound::{LEAVE, Sound};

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
    fn the_music_begins_once_and_falls_silent_in_time() {
        let mut ready = Ready::<MockBackend>::new().unwrap();
        ready.manager.backend_mut().set_sample_rate(48_000);
        let plays = Music::Plays { gain: 0.5 };
        // So many frames of the game go by, and how many sounds are played then.
        let mut pass = |music, frames: usize| {
            for _ in 0..frames {
                assert!(ready.music(music).is_none());
                // Nearly a sixtieth of a second.
                for _ in 0..6 {
                    let backend = ready.manager.backend_mut();
                    backend.on_start_processing();
                    backend.process();
                }
            }
            ready.manager.main_track().num_sounds()
        };
        assert_eq!(pass(plays, 60), 1);
        assert_eq!(pass(Music::Plays { gain: 1.0 }, 60), 1, "only louder");
        // With a death, and on the way home.
        for (time, still, over) in [(HUSH, 1, 4), (LEAVE, 25, 10)] {
            assert_eq!(pass(plays, 1), 1);
            let silent = Music::Silent { within: time };
            assert_eq!(pass(silent, still), 1, "{time}");
            assert_eq!(pass(silent, over), 0, "{time}");
        }
    }

    /// `tape.rs` proves that one round goes into the next. Here it is that there is a next one.
    #[test]
    fn after_a_round_the_music_goes_on_with_the_beginning() {
        let mut ready = Ready::<MockBackend>::new().unwrap();
        // So few frames a second that a round is over at once.
        ready.manager.backend_mut().set_sample_rate(240);
        // Goes on until the music is at such a place, in seconds.
        let mut pass = |is_there: fn(f64) -> bool| {
            loop {
                assert!(ready.music(Music::Plays { gain: 1.0 }).is_none());
                let backend = ready.manager.backend_mut();
                backend.on_start_processing();
                backend.process();
                let handle = ready.tune.as_ref().and_then(|tune| tune.handle.as_ref());
                let handle = handle.unwrap();
                assert_eq!(handle.state(), PlaybackState::Playing);
                if is_there(handle.position()) {
                    break;
                }
                // It is unpacked on another thread.
                thread::sleep(Duration::from_millis(1));
            }
        };
        pass(|position| position > 160.0);
        pass(|position| position < 80.0);
    }

    #[test]
    fn a_recording_that_breaks_off_is_told_of_once() {
        struct Torn;
        impl Decoder for Torn {
            type Error = anyhow::Error;

            fn sample_rate(&self) -> u32 {
                48_000
            }

            fn num_frames(&self) -> usize {
                48_000
            }

            fn decode(&mut self) -> anyhow::Result<Vec<Frame>> {
                Err(anyhow!("torn"))
            }

            fn seek(&mut self, _: usize) -> anyhow::Result<usize> {
                Ok(0)
            }
        }

        let mut ready = Ready::<MockBackend>::new().unwrap();
        let sound = StreamingSoundData::from_decoder(Torn);
        let handle = Some(ready.manager.play(sound).unwrap());
        ready.tune = Some(Tune { handle, gain: 1.0 });
        // It is unpacked on another thread.
        let told = (0..200).filter_map(|_| {
            thread::sleep(Duration::from_millis(1));
            ready.music(Music::Plays { gain: 1.0 })
        });
        let told: Vec<_> = told.map(|error| error.to_string()).collect();
        assert_eq!(told, ["torn"]);
    }

    /// It may say the same many times a second.
    #[test]
    fn what_the_device_complains_of_is_told_once() {
        let mut ready = Ready::<MockBackend>::new().unwrap();
        let mut told = |complaints: &[&str]| {
            let mut complaints = complaints.iter();
            ready.complaints(|_| complaints.next().map(ToString::to_string))
        };
        assert!(told(&[]).is_empty());
        assert_eq!(told(&["late", "late", "gone"]), ["late", "gone"]);
        assert_eq!(told(&["gone", "late", "other"]), ["other"]);
    }

    #[test]
    fn without_a_device_nothing_happens() {
        let mut speaker = Speaker(None);
        speaker.play(&[SHOT]);
        speaker.music(Music::Plays { gain: 1.0 });
    }

    /// Regression guard: nothing comes to an end on a device that is gone, and there is no room for
    /// more and more. Every further shot was worth a line in the log.
    #[test]
    fn a_device_that_is_gone_is_told_of_once() {
        let mut ready = Ready::<MockBackend>::new().unwrap();
        let told = (0..1000).filter_map(|_| ready.play(&[SHOT]));
        assert_eq!(told.count(), 1);
        for _ in 0..3 {
            assert!(ready.music(Music::Plays { gain: 1.0 }).is_none());
            assert!(ready.music(Music::Silent { within: LEAVE }).is_none());
        }
    }
}
