//! The socket of the app and the bot: a thread that does nothing but talk to the server.

use std::io;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use protocol::MAX_SERVER_MESSAGE;
use tokio::runtime;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::timeout;
use tokio_tungstenite::connect_async_with_config;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

use super::{Socket, SocketEvent};

/// How long an attempt to connect may take. Only after that can the next one begin.
const CONNECT_LIMIT: Duration = Duration::from_secs(5);

/// Dropping it closes the connection and ends the thread.
pub(super) struct NativeSocket {
    outgoing: UnboundedSender<Vec<u8>>,
    events: Receiver<SocketEvent>,
}

impl NativeSocket {
    pub fn new(url: &str) -> Self {
        let (outgoing, messages) = unbounded_channel();
        let (sender, events) = channel();
        let (url, closed) = (url.to_owned(), sender.clone());
        let thread = thread::Builder::new().name("socket".to_owned());
        let spawned = thread.spawn(move || {
            // Whatever the reason, the game shows it as a server that cannot be reached.
            let _ = run(url, messages, &sender);
            let _ = sender.send(SocketEvent::Closed);
        });
        if spawned.is_err() {
            let _ = closed.send(SocketEvent::Closed);
        }
        Self { outgoing, events }
    }
}

impl Socket for NativeSocket {
    fn send(&mut self, bytes: Vec<u8>) {
        // Fails once the connection is over, and `poll` tells about that.
        let _ = self.outgoing.send(bytes);
    }

    fn poll(&mut self) -> Vec<SocketEvent> {
        self.events.try_iter().collect()
    }
}

fn run(
    url: String,
    messages: UnboundedReceiver<Vec<u8>>,
    events: &Sender<SocketEvent>,
) -> io::Result<()> {
    let runtime = runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(talk(url, messages, events));
    Ok(())
}

async fn talk(url: String, mut messages: UnboundedReceiver<Vec<u8>>, events: &Sender<SocketEvent>) {
    // Without Nagle's algorithm: inputs are small and must not wait for each other.
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_SERVER_MESSAGE))
        .max_frame_size(Some(MAX_SERVER_MESSAGE));
    let attempt = connect_async_with_config(url, Some(config), true);
    let Ok(Ok((mut socket, _))) = timeout(CONNECT_LIMIT, attempt).await else {
        return;
    };
    let _ = events.send(SocketEvent::Open);
    loop {
        tokio::select! {
            message = messages.recv() => match message {
                Some(bytes) => {
                    if socket.send(Message::binary(bytes)).await.is_err() {
                        return;
                    }
                }
                None => {
                    let _ = socket.close(None).await;
                    return;
                }
            },
            message = socket.next() => match message {
                Some(Ok(Message::Binary(bytes))) => {
                    let _ = events.send(SocketEvent::Message(bytes.into()));
                }
                // The library answers pings by itself.
                Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Text(_) | Message::Frame(_))) => {}
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
            },
        }
    }
}
