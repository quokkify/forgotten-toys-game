//! The socket of the browser. Its callbacks run between the frames.

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::{ArrayBuffer, Function, Uint8Array};
use protocol::MAX_SERVER_MESSAGE;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{BinaryType, MessageEvent};

use super::{Socket, SocketEvent};

type Events = Rc<RefCell<Vec<SocketEvent>>>;

pub(super) struct WebSocket {
    /// `None` if the browser did not accept the address.
    socket: Option<web_sys::WebSocket>,
    events: Events,
    /// The browser calls them for as long as the socket lives.
    _on_open: Closure<dyn FnMut()>,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_close: Closure<dyn FnMut()>,
}

impl WebSocket {
    pub fn new(url: &str) -> Self {
        let events = Events::default();
        let on_open = notify(&events, SocketEvent::Open);
        // Comes after every error too.
        let on_close = notify(&events, SocketEvent::Closed);
        let inbox = events.clone();
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            if let Ok(buffer) = event.data().dyn_into::<ArrayBuffer>() {
                // One that is too large is not copied: an empty message makes the client hang up
                // just as well.
                let bytes = match buffer.byte_length() as usize {
                    0..=MAX_SERVER_MESSAGE => Uint8Array::new(&buffer).to_vec(),
                    _ => Vec::new(),
                };
                inbox.borrow_mut().push(SocketEvent::Message(bytes));
            }
        });
        let socket = web_sys::WebSocket::new(url).ok();
        match &socket {
            Some(socket) => {
                socket.set_binary_type(BinaryType::Arraybuffer);
                socket.set_onopen(Some(function(&on_open)));
                socket.set_onmessage(Some(function(&on_message)));
                socket.set_onclose(Some(function(&on_close)));
            }
            None => events.borrow_mut().push(SocketEvent::Closed),
        }
        Self {
            socket,
            events,
            _on_open: on_open,
            _on_message: on_message,
            _on_close: on_close,
        }
    }
}

fn notify(events: &Events, event: SocketEvent) -> Closure<dyn FnMut()> {
    let events = events.clone();
    Closure::new(move || events.borrow_mut().push(event.clone()))
}

fn function<T: ?Sized>(closure: &Closure<T>) -> &Function {
    closure.as_ref().unchecked_ref()
}

impl Socket for WebSocket {
    fn send(&mut self, bytes: Vec<u8>) {
        if let Some(socket) = &self.socket {
            // Fails once the connection is over, and `poll` tells about that.
            let _ = socket.send_with_u8_array(&bytes);
        }
    }

    fn poll(&mut self) -> Vec<SocketEvent> {
        self.events.take()
    }
}

impl Drop for WebSocket {
    fn drop(&mut self) {
        if let Some(socket) = &self.socket {
            socket.set_onopen(None);
            socket.set_onmessage(None);
            socket.set_onclose(None);
            let _ = socket.close();
        }
    }
}
