//! The socket of the app against a real WebSocket server on a free port.

use std::net::TcpListener;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use client::{FakeLag, Socket, SocketEvent, connect};
use futures_util::{SinkExt, StreamExt};
use protocol::{ContentPart, ContentParts, ServerMsg, decode, encode};
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

/// How long anything may take before a test gives up on it.
const WAIT: Duration = Duration::from_secs(10);

/// Sends every message back to one client until that client is gone.
fn echo() -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .build()
            .unwrap();
        runtime.block_on(async {
            listener.set_nonblocking(true).unwrap();
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            while let Some(Ok(message)) = socket.next().await {
                if message.is_binary() {
                    socket.send(message).await.unwrap();
                }
            }
        });
    });
    (url, server)
}

fn next(socket: &mut dyn Socket, waiting: &mut Vec<SocketEvent>) -> SocketEvent {
    let start = Instant::now();
    while waiting.is_empty() {
        assert!(start.elapsed() < WAIT, "waited too long for the socket");
        thread::sleep(Duration::from_millis(1));
        waiting.extend(socket.poll());
    }
    waiting.remove(0)
}

#[test]
fn messages_go_there_and_back_in_order() {
    for lag in [
        None,
        Some(FakeLag {
            rtt_ms: 60,
            jitter_ms: 40,
        }),
    ] {
        let (url, server) = echo();
        let mut socket = connect(&url, lag);
        let mut waiting = Vec::new();
        assert_eq!(next(&mut *socket, &mut waiting), SocketEvent::Open);
        let start = Instant::now();
        for n in 0..50 {
            socket.send(vec![n; 3]);
        }
        for n in 0..50 {
            let answer = next(&mut *socket, &mut waiting);
            assert_eq!(answer, SocketEvent::Message(vec![n; 3]));
        }
        if lag.is_some() {
            assert!(start.elapsed() >= Duration::from_millis(60));
        }
        // A socket that is dropped says goodbye, and that ends the server.
        drop(socket);
        server.join().unwrap();
    }
}

#[test]
fn a_refused_connection_is_closed() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    drop(listener);
    for url in [&url, "not a url"] {
        let mut socket = connect(url, None);
        assert_eq!(next(&mut *socket, &mut Vec::new()), SocketEvent::Closed);
        assert_eq!(socket.poll(), []);
    }
}

#[test]
fn an_attempt_without_an_answer_is_given_up() {
    // Lets connections in and says nothing.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let start = Instant::now();
    let mut socket = connect(&url, None);
    assert_eq!(next(&mut *socket, &mut Vec::new()), SocketEvent::Closed);
    assert!(start.elapsed() >= Duration::from_secs(5));
    assert_eq!(socket.poll(), []);
}

/// Every library has its own limit for a message, and sprites may weigh more than any of them.
#[tokio::test]
async fn a_bundle_of_40_mb_arrives() {
    let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../data");
    let mut bundle = content::load(data.as_ref()).unwrap();
    // What comes after the end of a WebP file does not make it another picture.
    bundle.pages[0].strips[0].resize(40 << 20, 7);
    let content = encode(&ServerMsg::Content(Box::new(bundle.clone())));
    let parts: Vec<_> = ContentPart::split(&content).collect();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = accept_async(stream).await.unwrap();
        for part in parts {
            let part = Message::binary(encode(&ServerMsg::Part(part)));
            socket.send(part).await.unwrap();
        }
        // Until the client is gone.
        while let Some(Ok(_)) = socket.next().await {}
    });

    let received = tokio::task::spawn_blocking(move || {
        let (mut socket, mut waiting) = (connect(&url, None), Vec::new());
        assert_eq!(next(&mut *socket, &mut waiting), SocketEvent::Open);
        let mut together = ContentParts::default();
        loop {
            let SocketEvent::Message(message) = next(&mut *socket, &mut waiting) else {
                panic!("the connection is closed");
            };
            let Ok(ServerMsg::Part(part)) = decode(&message) else {
                panic!("something else has come");
            };
            if let Some(bundle) = together.add(part).unwrap() {
                return bundle;
            }
        }
    });
    assert!(*received.await.unwrap() == bundle);
    server.await.unwrap();
}
