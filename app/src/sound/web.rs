//! Through the browser. It mixes the sounds on a thread of its own, so a slow frame does not disturb
//! them. Without it, or with a browser that does not know the format, nothing is heard.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use anyhow::anyhow;
use js_sys::Uint8Array;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{AudioBuffer, AudioContext, AudioContextState, GainNode};

use super::{FILES, HUSH, Played};
use crate::web::page;

pub(crate) struct Speaker(Rc<Shared>);

#[derive(Default)]
struct Shared {
    context: RefCell<Option<AudioContext>>,
    /// They come one by one once there is a context.
    files: RefCell<[Option<AudioBuffer>; FILES.len()]>,
    /// What every sound goes through, until one is heard alone: then the next ones get a new one.
    voices: RefCell<Option<GainNode>>,
    /// The browser has refused. Asking again with every key would not help.
    refused: Cell<bool>,
    /// How many sounds have begun.
    #[cfg(feature = "e2e")]
    count: Cell<u32>,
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
            && let Err(error) = hush(context, &voices)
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

    #[cfg(feature = "e2e")]
    pub fn count(&self) -> u32 {
        self.0.count.get()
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

fn hush(context: &AudioContext, voices: &GainNode) -> Result<(), JsValue> {
    let (gain, now) = (voices.gain(), context.current_time());
    gain.set_value_at_time(1.0, now)?;
    gain.linear_ramp_to_value_at_time(0.0, now + f64::from(HUSH))?;
    Ok(())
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
    let decoded = async {
        let decoded = JsFuture::from(context.decode_audio_data(&file)?).await?;
        decoded.dyn_into::<AudioBuffer>()
    };
    match decoded.await.map_err(|error| anyhow!("{error:?}")) {
        Ok(decoded) => shared.files.borrow_mut()[number] = Some(decoded),
        Err(error) => log::warn!("the browser cannot play file {number}: {error:#}"),
    }
}
