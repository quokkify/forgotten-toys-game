//! The connection to the server, one interface for the app and the browser. Nothing here waits:
//! what has happened is picked up with `poll`.

mod lag;
#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
mod web;

pub use lag::{FakeLag, LagQueue};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SocketEvent {
    Open,
    Message(Vec<u8>),
    /// Also when there never was a connection. Nothing follows it.
    Closed,
}

/// Dropping it ends the connection, or the attempt to get one, which may take however long it likes.
pub trait Socket {
    /// Only for a socket that is open.
    fn send(&mut self, bytes: Vec<u8>);
    /// Everything that has happened since the last call.
    fn poll(&mut self) -> Vec<SocketEvent>;
}

pub fn connect(url: &str, lag: Option<FakeLag>) -> Box<dyn Socket> {
    #[cfg(not(target_arch = "wasm32"))]
    let socket = Box::new(native::NativeSocket::new(url));
    #[cfg(target_arch = "wasm32")]
    let socket = Box::new(web::WebSocket::new(url));
    match lag {
        Some(lag) => Box::new(lag::Lagged::new(socket, lag)),
        None => socket,
    }
}
