//! Through the browser. It mixes the sounds on a thread of its own, so a slow frame does not disturb
//! them. Without it, or with a browser that does not know the format, nothing is heard.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use anyhow::anyhow;
use js_sys::{ArrayBuffer, Uint8Array, WeakRef};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AudioBuffer, AudioBufferSourceNode, AudioContext, AudioContextState, AudioScheduledSourceNode,
    GainNode,
};

use super::{BEGIN, FILES, HUSH, MUSIC, Music, Played};
use crate::web::page;

pub(crate) struct Speaker(Rc<Shared>);

#[derive(Default)]
struct Shared {
    context: RefCell<Option<AudioContext>>,
    /// They come one by one once there is a context.
    files: RefCell<[Option<AudioBuffer>; FILES.len()]>,
    /// What every sound goes through, until one is heard alone: then the next ones get a new one.
    voices: RefCell<Option<GainNode>>,
    tune: RefCell<Tune>,
    /// The music as it has come, once the browser has unpacked it.
    packed: RefCell<Option<ArrayBuffer>>,
    /// The browser takes its time to clear away what nobody needs any more. Whoever comes back before
    /// that gets the same again, or there would soon be several of them.
    unpacked: RefCell<Option<WeakRef<AudioBuffer>>>,
    /// The browser has refused. Asking again with every key would not help.
    refused: Cell<bool>,
    /// How many sounds have begun.
    #[cfg(feature = "e2e")]
    count: Cell<u32>,
}

/// How far it is with the music. Unpacked, it takes about 65 MB, so that is only there while the
/// player is where it belongs.
#[derive(Default)]
enum Tune {
    #[default]
    Absent,
    /// It is being loaded or unpacked, even if the player has left in the meantime.
    Awaited,
    Ready(AudioBuffer),
    Playing {
        source: AudioBufferSourceNode,
        volume: GainNode,
        gain: f32,
    },
    /// There is no other attempt until the player comes the next time.
    Failed,
}

impl Speaker {
    /// A browser lets a page be heard only after the player has pressed something.
    pub fn new() -> Self {
        let shared = Rc::new(Shared::default());
        let woken = shared.clone();
        page::on_press(move || wake(&woken));
        Self(shared)
    }

    pub fn play(&mut self, played: &[Played]) {
        let context = self.0.context.borrow();
        let running = |context: &&AudioContext| context.state() == AudioContextState::Running;
        let Some(context) = context.as_ref().filter(running) else {
            return;
        };
        if played.iter().any(|played| played.alone)
            && let Some(voices) = self.0.voices.take()
            && let Err(error) = glide(context, &voices, [1.0, 0.0], HUSH)
        {
            log::warn!("the other sounds go on: {error:?}");
        }
        let files = self.0.files.borrow();
        for Played { file, gain, .. } in played {
            let Some(file) = &files[*file] else {
                continue;
            };
            let voices = self.0.voices(context);
            match voices.and_then(|voices| start(context, file, *gain, &voices)) {
                #[cfg(feature = "e2e")]
                Ok(()) => self.0.count.set(self.0.count.get() + 1),
                #[cfg(not(feature = "e2e"))]
                Ok(()) => {}
                Err(error) => log::warn!("a sound is not played: {error:?}"),
            }
        }
    }

    /// For every frame.
    pub fn music(&mut self, music: Music) {
        let context = self.0.context.borrow();
        let Some(context) = &*context else {
            return;
        };
        let mut tune = self.0.tune.borrow_mut();
        match (music, &mut *tune) {
            (_, Tune::Awaited) | (Music::Plays { .. }, Tune::Failed) => {}
            (Music::Silent { within }, _) => {
                if let Tune::Playing {
                    source,
                    volume,
                    gain,
                } = std::mem::take(&mut *tune)
                    && let Err(error) = stop(context, &source, &volume, gain, within)
                {
                    log::warn!("the music stops at once, if at all: {error:?}");
                }
            }
            (Music::Plays { gain: new }, Tune::Playing { volume, gain, .. }) => {
                let old = std::mem::replace(gain, new);
                if new != old
                    && let Err(error) = glide(context, volume, [old, new], HUSH)
                {
                    log::warn!("the music stays as loud as it was: {error:?}");
                }
            }
            // The browser has put the sound to sleep. It will wake up with the next key.
            (Music::Plays { .. }, _) if context.state() != AudioContextState::Running => {}
            (Music::Plays { .. }, Tune::Absent) => {
                *tune = Tune::Awaited;
                spawn_local(prepare(self.0.clone(), context.clone()));
            }
            (Music::Plays { gain }, Tune::Ready(file)) => {
                *tune = begin(context, file, gain).unwrap_or_else(|error| {
                    log::warn!("the music is not played: {error:?}");
                    Tune::Failed
                });
            }
        }
    }

    #[cfg(feature = "e2e")]
    pub fn count(&self) -> u32 {
        self.0.count.get()
    }

    #[cfg(feature = "e2e")]
    pub fn has_music(&self) -> bool {
        matches!(*self.0.tune.borrow(), Tune::Playing { .. })
    }
}

impl Shared {
    fn voices(&self, context: &AudioContext) -> Result<GainNode, JsValue> {
        let mut voices = self.voices.borrow_mut();
        if let Some(voices) = &*voices {
            return Ok(voices.clone());
        }
        let new = context.create_gain()?;
        new.connect_with_audio_node(&context.destination())?;
        Ok(voices.insert(new).clone())
    }
}

/// Takes `node` from one volume to another in `within` seconds.
fn glide(
    context: &AudioContext,
    node: &GainNode,
    [from, to]: [f32; 2],
    within: f32,
) -> Result<(), JsValue> {
    let (gain, now) = (node.gain(), context.current_time());
    gain.set_value_at_time(from, now)?;
    gain.linear_ramp_to_value_at_time(to, now + f64::from(within))?;
    Ok(())
}

fn begin(context: &AudioContext, file: &AudioBuffer, gain: f32) -> Result<Tune, JsValue> {
    let source = context.create_buffer_source()?;
    source.set_buffer(Some(file));
    source.set_loop(true);
    // By itself, so that the player can change the volume meanwhile.
    let rise = context.create_gain()?;
    glide(context, &rise, [0.0, 1.0], BEGIN)?;
    let volume = context.create_gain()?;
    volume.gain().set_value(gain);
    source.connect_with_audio_node(&rise)?;
    rise.connect_with_audio_node(&volume)?;
    volume.connect_with_audio_node(&context.destination())?;
    source.start()?;
    Ok(Tune::Playing {
        source,
        volume,
        gain,
    })
}

fn stop(
    context: &AudioContext,
    source: &AudioScheduledSourceNode,
    volume: &GainNode,
    gain: f32,
    within: f32,
) -> Result<(), JsValue> {
    source.stop_with_when(context.current_time() + f64::from(within))?;
    glide(context, volume, [gain, 0.0], within)
}

fn start(
    context: &AudioContext,
    file: &AudioBuffer,
    gain: f32,
    voices: &GainNode,
) -> Result<(), JsValue> {
    let source = context.create_buffer_source()?;
    source.set_buffer(Some(file));
    let volume = context.create_gain()?;
    volume.gain().set_value(gain);
    source.connect_with_audio_node(&volume)?;
    volume.connect_with_audio_node(voices)?;
    source.start()
}

/// Has to be called while the browser still deals with what the player has pressed. It may also put
/// the sound to sleep later, so this is for every time.
fn wake(shared: &Rc<Shared>) {
    if shared.refused.get() {
        return;
    }
    let mut context = shared.context.borrow_mut();
    if context.is_none() {
        match AudioContext::new() {
            Ok(new) => {
                for number in 0..FILES.len() {
                    spawn_local(decode(shared.clone(), new.clone(), number));
                }
                *context = Some(new);
            }
            Err(error) => {
                shared.refused.set(true);
                log::warn!("there will be no sound: {error:?}");
            }
        }
    }
    if let Some(context) = &*context
        && context.state() != AudioContextState::Running
        && let Ok(resumed) = context.resume()
    {
        spawn_local(async move {
            if let Err(error) = JsFuture::from(resumed).await {
                log::warn!("the sound does not wake up: {error:?}");
            }
        });
    }
}

async fn decode(shared: Rc<Shared>, context: AudioContext, number: usize) {
    let file = Uint8Array::from(FILES[number]).buffer();
    match unpack(&context, &file).await {
        Ok(decoded) => shared.files.borrow_mut()[number] = Some(decoded),
        Err(error) => log::warn!("the browser cannot play file {number}: {error:#}"),
    }
}

/// Nobody can look into `file` after that: the browser takes it away.
async fn unpack(context: &AudioContext, file: &ArrayBuffer) -> anyhow::Result<AudioBuffer> {
    let unpacked = async {
        let unpacked = JsFuture::from(context.decode_audio_data(file)?).await?;
        unpacked.dyn_into::<AudioBuffer>()
    };
    unpacked.await.map_err(|error| anyhow!("{error:?}"))
}

/// The music is loaded here, so whoever never gets to it does not have to wait for it.
async fn prepare(shared: Rc<Shared>, context: AudioContext) {
    let tune = match prepared(&shared, &context).await {
        Ok(file) => Tune::Ready(file),
        Err(error) => {
            log::warn!("there is no music: {error:#}");
            Tune::Failed
        }
    };
    *shared.tune.borrow_mut() = tune;
}

async fn prepared(shared: &Shared, context: &AudioContext) -> anyhow::Result<AudioBuffer> {
    let left = shared.unpacked.borrow().as_ref().and_then(WeakRef::deref);
    if let Some(left) = left {
        return Ok(left);
    }
    let known = shared.packed.borrow().clone();
    let packed = match known {
        Some(packed) => packed,
        None => page::fetch_for_browser(MUSIC).await?,
    };
    let unpacked = unpack(context, &packed.slice(0)).await?;
    *shared.packed.borrow_mut() = Some(packed);
    *shared.unpacked.borrow_mut() = Some(WeakRef::new(&unpacked));
    Ok(unpacked)
}
