//! The socket of the app against a real WebSocket server on a free port.

use std::fs;
use std::io::Read;
use std::net::TcpListener;
use std::path::Path;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use client::{DiskShelf, Driver, FakeLag, Intent, Screen, Socket, SocketEvent, connect};
use futures_util::{SinkExt, StreamExt};
use protocol::{
    ClientMsg, Held, MAX_CONTENT, Pack, PackPart, PackParts, ServerMsg, cut, decode, encode,
};
use tempfile::tempdir;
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
            ..FakeLag::default()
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

/// The driver drops the socket when that takes too long.
#[test]
fn an_attempt_ends_with_its_socket() {
    // Lets a connection in and says nothing.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let mut socket = connect(&url, None);
    let (mut client, _) = listener.accept().unwrap();
    client.set_read_timeout(Some(WAIT)).unwrap();
    // The question to which there is no answer.
    assert!(client.read(&mut [0; 4096]).unwrap() > 0);
    assert_eq!(socket.poll(), []);
    let start = Instant::now();
    drop(socket);
    while client.read(&mut [0; 4096]).unwrap() > 0 {}
    assert!(start.elapsed() < Duration::from_secs(1), "goes on alone");
}

/// It is far larger than any single message may be.
#[tokio::test]
async fn the_largest_content_arrives() {
    let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../data");
    let mut bundle = content::load(data.as_ref()).unwrap();
    // The packs say a little more than the bundle.
    let room = MAX_CONTENT * 99 / 100 - encode(&bundle).len();
    let strip = &mut bundle.pages[0].strips[0];
    // What comes after the end of a WebP file does not make it another picture. Like one, it gets no
    // smaller on its way.
    let mut state = 0x9e37_79b9_u32;
    strip.extend((0..room).map(|_| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state >> 24) as u8
    }));
    let packs = cut(&bundle).unwrap();
    let sizes = packs.iter().map(|pack| pack.packed.len());
    assert!(sizes.sum::<usize>() > MAX_CONTENT * 9 / 10);
    let list = packs.iter().map(|pack| pack.info.clone()).collect();
    let parts: Vec<_> = packs.iter().flat_map(PackPart::split).collect();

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
        let (mut together, mut held) = (PackParts::default(), Held::new(list).unwrap());
        loop {
            let SocketEvent::Message(message) = next(&mut *socket, &mut waiting) else {
                panic!("the connection is closed");
            };
            let Ok(ServerMsg::Part(part)) = decode(&message) else {
                panic!("something else has come");
            };
            if let Some((_, packed)) = together.add(part).unwrap() {
                held.add(&packed).unwrap();
                if held.list().iter().all(|info| held.has(&info.kind)) {
                    return held.bundle().unwrap();
                }
            }
        }
    });
    assert!(received.await.unwrap() == bundle);
    server.await.unwrap();
}

/// Serves these packs to one client after another. None of them has a character.
async fn hand_out(packs: Vec<Pack>, listener: tokio::net::TcpListener) {
    let list = Vec::from_iter(packs.iter().map(|pack| pack.info.clone()));
    loop {
        let (stream, _) = listener.accept().await.unwrap();
        let (mut socket, mut confirmed) = (accept_async(stream).await.unwrap(), 0);
        while let Some(Ok(message)) = socket.next().await {
            if !message.is_binary() {
                continue;
            }
            let answers = match decode(&message.into_data()).unwrap() {
                ClientMsg::Hello { .. } => vec![ServerMsg::Packs(list.clone())],
                ClientMsg::Want(hash) => {
                    let pack = packs.iter().find(|pack| pack.info.hash == hash);
                    let parts = PackPart::split(pack.unwrap()).into_iter();
                    parts.map(ServerMsg::Part).collect()
                }
                ClientMsg::Have(_) => {
                    confirmed += 1;
                    let characters = Vec::new();
                    let welcome = ServerMsg::Welcome { characters };
                    Vec::from_iter((confirmed == packs.len()).then_some(welcome))
                }
                _ => Vec::new(),
            };
            for answer in answers {
                let answer = Message::binary(encode(&answer));
                socket.send(answer).await.unwrap();
            }
        }
    }
}

/// How many packs a client wants that keeps them in this folder, up to the list of characters.
fn wanted(url: &str, shelf: &Path) -> u32 {
    let (url, start) = (url.to_owned(), Instant::now());
    let connect = Box::new(move || connect(&url, None));
    let shelf = Box::new(DiskShelf::new(shelf.to_owned()));
    let mut driver = Driver::new("owner".to_owned(), connect, shelf);
    while driver.client.view().screen != Screen::Characters(Vec::new()) {
        assert!(start.elapsed() < WAIT, "waited too long for the list");
        driver.pump(start.elapsed().as_secs_f64(), &Intent::NOTHING);
        thread::sleep(Duration::from_millis(1));
    }
    driver.client.wanted()
}

#[tokio::test]
async fn the_second_connection_wants_nothing() {
    let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../content/tests/data");
    let packs = cut(&content::load(data.as_ref()).unwrap()).unwrap();
    let infos = Vec::from_iter(packs.iter().map(|pack| pack.info.clone()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(hand_out(packs, listener));
    let player = tokio::task::spawn_blocking(move || {
        let temp = tempdir().unwrap();
        let dir = temp.path().join("server");
        assert_eq!(wanted(&url, &dir) as usize, infos.len());
        assert_eq!(wanted(&url, &dir), 0);
        // One of them is too short, one too long, and one has a wrong byte.
        let files = infos.iter().map(|info| dir.join(info.hash.to_string()));
        for (i, file) in files.take(3).enumerate() {
            let mut packed = fs::read(&file).unwrap();
            match i {
                0 => packed.truncate(packed.len() / 2),
                1 => packed.push(0),
                _ => *packed.last_mut().unwrap() ^= 1,
            }
            fs::write(file, packed).unwrap();
        }
        assert_eq!(wanted(&url, &dir), 3);
        assert_eq!(wanted(&url, &dir), 0);
    });
    player.await.unwrap();
    assert!(!server.is_finished(), "{:?}", server.await);
}
