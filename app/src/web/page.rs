//! What the game needs from the page around it.

use anyhow::{Context, anyhow, ensure};
use js_sys::{ArrayBuffer, Uint8Array};
use log::{Level, LevelFilter, Log, Metadata, Record};
use protocol::bench::ClientReport;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::convert::FromWasmAbi;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AddEventListenerOptions, Document, Event, EventTarget, HtmlCanvasElement, HtmlElement,
    KeyboardEvent, Location, MouseEvent, RequestInit, Response, console,
};

use crate::settings::Drawer;

const BROKEN: &str = "Игра сломалась. Перезагрузите страницу, персонаж сохранён.";

fn window() -> web_sys::Window {
    web_sys::window().expect("the game runs in a page")
}

fn document() -> Document {
    window().document().expect("a page has a document")
}

fn location() -> Location {
    window().location()
}

/// What follows the address after the `?`.
pub fn query() -> String {
    location().search().unwrap_or_default()
}

/// Of the server that the page is from.
pub fn socket_url() -> String {
    let location = location();
    let secure = location
        .protocol()
        .is_ok_and(|protocol| protocol == "https:");
    let protocol = if secure { "wss" } else { "ws" };
    format!("{protocol}://{}/ws", location.host().unwrap_or_default())
}

pub fn canvas() -> anyhow::Result<HtmlCanvasElement> {
    let element = document().get_element_by_id("game");
    let canvas = element.and_then(|element| element.dyn_into().ok());
    canvas.context("the page has no canvas")
}

/// Puts `text` over the game, with a button to load the page again.
pub fn tell(text: &str) {
    show(Some(text));
}

/// Takes away what `tell` or the page itself has put over the game.
pub fn clear() {
    show(None);
}

fn show(text: Option<&str>) {
    let document = document();
    let element = |id| {
        document
            .get_element_by_id(id)?
            .dyn_into::<HtmlElement>()
            .ok()
    };
    if let Some(board) = element("message") {
        board.set_hidden(text.is_none());
    }
    if let (Some(words), Some(text)) = (element("words"), text) {
        words.set_text_content(Some(text));
    }
    if let Some(button) = element("again") {
        button.set_hidden(false);
    }
}

/// A panic ends the game for good, so the player has to know.
pub fn report_panics() {
    std::panic::set_hook(Box::new(|panic| {
        console::error_1(&panic.to_string().into());
        tell(BROKEN);
    }));
}

/// Writes the log to the console of the browser.
struct Console;

impl Log for Console {
    fn enabled(&self, metadata: &Metadata) -> bool {
        // The libraries have a lot to say that is no trouble.
        metadata.level() <= Level::Warn || metadata.target().starts_with("app")
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!("{}: {}", record.target(), record.args()).into();
        match record.level() {
            Level::Error => console::error_1(&line),
            Level::Warn => console::warn_1(&line),
            _ => console::info_1(&line),
        }
    }

    fn flush(&self) {}
}

pub fn report_log() {
    // Fails only if there is a logger already.
    let _ = log::set_logger(&Console);
    log::set_max_level(LevelFilter::Info);
}

/// Of the server that the page is from.
pub async fn fetch(file: &str) -> anyhow::Result<Vec<u8>> {
    let bytes = fetch_for_browser(file).await?;
    Ok(Uint8Array::new(&bytes).to_vec())
}

/// The same for what the browser itself needs, so it stays out of the memory of the game.
pub async fn fetch_for_browser(file: &str) -> anyhow::Result<ArrayBuffer> {
    let response = ask(file, &RequestInit::new()).await?;
    let bytes = JsFuture::from(response.array_buffer().map_err(failure)?).await;
    bytes.map_err(failure)?.dyn_into().map_err(failure)
}

/// To a server with `--bench`. No other one takes it.
pub async fn hand_in(report: &ClientReport) -> anyhow::Result<()> {
    let request = RequestInit::new();
    request.set_method("POST");
    request.set_body(&serde_json::to_string(report)?.into());
    ask("bench-report", &request).await?;
    Ok(())
}

async fn ask(path: &str, request: &RequestInit) -> anyhow::Result<Response> {
    let response = window().fetch_with_str_and_init(path, request);
    let response = JsFuture::from(response).await.map_err(failure)?;
    let response: Response = response.dyn_into().map_err(failure)?;
    ensure!(response.ok(), "{path}: {}", response.status());
    Ok(response)
}

/// The `localStorage` of the page.
pub struct Storage;

impl Drawer for Storage {
    fn get(&self, name: &str) -> anyhow::Result<Option<String>> {
        storage()?.get_item(name).map_err(failure)
    }

    fn put(&self, name: &str, text: &str) -> anyhow::Result<()> {
        storage()?.set_item(name, text).map_err(failure)
    }
}

fn storage() -> anyhow::Result<web_sys::Storage> {
    let storage = window().local_storage().map_err(failure)?;
    storage.context("the browser keeps nothing for this page")
}

/// Calls `then` when the browser takes the graphics away from `canvas`. That happens only to
/// WebGL2; WebGPU tells it in another way, which `Renderer::draw` knows.
pub fn on_lost_graphics(canvas: &HtmlCanvasElement, then: impl Fn() + 'static) {
    listen(canvas, "webglcontextlost", move |_: Event| then());
}

/// The canvas keeps all keys from the browser, but Command+R and the like are not for the game.
/// Calls `then` with every one of them.
pub fn leave_shortcuts_to_the_browser(then: impl Fn() + 'static) {
    listen(&document(), "keydown", move |event: KeyboardEvent| {
        if event.meta_key() {
            event.stop_propagation();
            then();
        }
    });
}

/// Calls `then` with everything that counts for a browser as a wish of the player.
pub fn on_press(then: impl Fn() + Clone + 'static) {
    for event in ["keydown", "mousedown", "pointerup", "touchend"] {
        let then = then.clone();
        listen(&window(), event, move |_: Event| then());
    }
}

/// Any button of the mouse may be one of the game. So those on the side do not lead to another page
/// here, and the middle one does not scroll. That the right one opens no menu, `winit` sees to.
pub fn keep_the_mouse_from_the_browser(canvas: &HtmlCanvasElement) {
    for event in ["mousedown", "pointerup", "mouseup", "auxclick"] {
        listen(canvas, event, |event: MouseEvent| {
            if event.button() > 0 {
                event.prevent_default();
            }
        });
    }
}

/// For as long as the page is there, and before the elements inside of `target` hear of it.
fn listen<E: FromWasmAbi + 'static>(target: &EventTarget, event: &str, then: impl Fn(E) + 'static) {
    let then = Closure::<dyn Fn(E)>::new(then);
    let options = AddEventListenerOptions::new();
    options.set_capture(true);
    let added = target.add_event_listener_with_callback_and_add_event_listener_options(
        event,
        then.as_ref().unchecked_ref(),
        &options,
    );
    if let Err(error) = added {
        log::error!("cannot listen to {event}: {:#}", failure(error));
    }
    then.forget();
}

fn failure(error: JsValue) -> anyhow::Error {
    anyhow!("{error:?}")
}
