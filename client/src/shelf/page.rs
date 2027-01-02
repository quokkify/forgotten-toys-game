//! The shelf of the browser: a cache of the page, with one entry for every pack. The browser keeps the
//! caches of every server apart, and it works on them between the frames.

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::{Array, ArrayBuffer, Promise, Uint8Array};
use protocol::{MAX_CONTENT, PackHash};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, future_to_promise, spawn_local};
use web_sys::{Cache, Request, Response};
use web_time::Instant;

use super::Shelf;
use super::answers::Answers;

const CACHE: &str = "packs";

/// Whatever the browser refuses costs a download and one line in the log.
pub struct PageShelf {
    answers: Rc<RefCell<Answers>>,
    /// Settled once everything is done that has been put or forgotten so far.
    last_change: Promise,
}

impl Default for PageShelf {
    fn default() -> Self {
        Self {
            answers: Rc::new(RefCell::new(Answers::new(Instant::now()))),
            last_change: Promise::resolve(&JsValue::UNDEFINED),
        }
    }
}

impl PageShelf {
    /// One after the other. If they overtook each other, an old list could remove the packs of a new one.
    fn change(&mut self, change: impl Future<Output = Result<(), JsValue>> + 'static) {
        let (answers, last) = (self.answers.clone(), self.last_change.clone());
        self.last_change = future_to_promise(async move {
            JsFuture::from(last).await?;
            if let Err(error) = change.await {
                answers.borrow_mut().note(format_args!("{error:?}"));
            }
            Ok(JsValue::UNDEFINED)
        });
    }
}

impl Shelf for PageShelf {
    fn look(&mut self, hash: PackHash) {
        self.answers.borrow_mut().expect(hash);
        let answers = self.answers.clone();
        spawn_local(async move {
            let found = read(hash).await;
            let mut answers = answers.borrow_mut();
            let packed = found.unwrap_or_else(|error| {
                answers.note(format_args!("{error:?}"));
                None
            });
            answers.give(hash, packed);
        });
    }

    fn put(&mut self, hash: PackHash, packed: Vec<u8>) {
        self.change(write(hash, packed));
    }

    fn keep(&mut self, hashes: &[PackHash]) {
        self.change(forget_others(hashes.to_vec()));
    }

    fn poll(&mut self) -> Option<(PackHash, Option<Vec<u8>>)> {
        self.answers.borrow_mut().next(Instant::now())
    }
}

/// An entry needs an address, though nothing is ever asked from there. Of what a server sends, only the
/// digits of the hash get into it.
fn address(hash: PackHash) -> String {
    format!("/packs/{hash}")
}

async fn cache() -> Result<Cache, JsValue> {
    let window = web_sys::window().ok_or("there is no page")?;
    let caches = window.caches()?;
    // Only pages that come over HTTPS or from the same computer have them.
    if caches.is_undefined() {
        return Err("there are no caches for this page".into());
    }
    JsFuture::from(caches.open(CACHE)).await?.dyn_into()
}

async fn read(hash: PackHash) -> Result<Option<Vec<u8>>, JsValue> {
    let found = cache().await?.match_with_str(&address(hash));
    let found = JsFuture::from(found).await?;
    if found.is_undefined() {
        return Ok(None);
    }
    let found: Response = found.dyn_into()?;
    let bytes = JsFuture::from(found.array_buffer()?).await?;
    let bytes: ArrayBuffer = bytes.dyn_into()?;
    if bytes.byte_length() as usize > MAX_CONTENT {
        return Err("something too large has the name of a pack".into());
    }
    Ok(Some(Uint8Array::new(&bytes).to_vec()))
}

async fn write(hash: PackHash, mut packed: Vec<u8>) -> Result<(), JsValue> {
    let packed = Response::new_with_opt_u8_array(Some(&mut packed))?;
    JsFuture::from(cache().await?.put_with_str(&address(hash), &packed)).await?;
    Ok(())
}

async fn forget_others(hashes: Vec<PackHash>) -> Result<(), JsValue> {
    let kept = Vec::from_iter(hashes.into_iter().map(address));
    let cache = cache().await?;
    let entries: Array = JsFuture::from(cache.keys()).await?.dyn_into()?;
    for entry in entries.iter() {
        let entry: Request = entry.dyn_into()?;
        // That one has the address of the page in front of it.
        let url = entry.url();
        if !kept.iter().any(|address| url.ends_with(address)) {
            JsFuture::from(cache.delete_with_request(&entry)).await?;
        }
    }
    Ok(())
}
