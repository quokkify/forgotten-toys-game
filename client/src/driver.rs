use protocol::{ClientMsg, encode};

use crate::clock::MAX_BREAK;
use crate::{Client, Intent, ShelfAsk, Socket, SocketEvent};

/// Seconds from one attempt to connect to the next.
const RETRY_EVERY: f64 = 1.0;
/// For how many seconds an attempt may go without an answer. Only after that can the next one begin.
const CONNECT_LIMIT: f64 = 5.0;

/// Keeps a client connected. The app and the bot call `pump` once per frame.
pub struct Driver {
    pub client: Client,
    connect: Box<dyn FnMut() -> Box<dyn Socket>>,
    socket: Option<Box<dyn Socket>>,
    retry_at: Option<f64>,
    /// How many seconds `socket` has been waiting for the connection, `None` once it is there.
    waited: Option<f64>,
    /// The time of the last `pump`.
    now: f64,
}

impl Driver {
    pub fn new(profile: String, connect: Box<dyn FnMut() -> Box<dyn Socket>>) -> Self {
        Self {
            client: Client::new(profile),
            connect,
            socket: None,
            retry_at: None,
            waited: None,
            now: 0.0,
        }
    }

    pub fn pump(&mut self, now: f64, intent: &Intent) {
        // After a longer sleep, the answer may be there and the browser has not told of it yet.
        let passed = (now - self.now).clamp(0.0, MAX_BREAK);
        self.now = now;
        self.waited = self.waited.map(|secs| secs + passed);
        let due = self.retry_at.is_none_or(|at| now >= at);
        if self.socket.is_none() && !self.client.has_given_up() && due {
            self.retry_at = Some(now + RETRY_EVERY);
            self.socket = Some((self.connect)());
            self.waited = Some(0.0);
        }
        let events = self.socket.as_mut().map(|socket| socket.poll());
        for event in events.unwrap_or_default() {
            match event {
                SocketEvent::Open => {
                    self.waited = None;
                    for message in self.client.on_open() {
                        self.send(message);
                    }
                }
                SocketEvent::Message(bytes) => {
                    if let Err(error) = self.client.on_message(now, &bytes) {
                        self.hang_up();
                        self.client.notify(now, error.text());
                        break;
                    }
                }
                SocketEvent::Closed => self.hang_up(),
            }
        }
        if self.waited.is_some_and(|secs| secs >= CONNECT_LIMIT) {
            self.hang_up();
        }
        self.answer_for_the_shelf();
        for message in self.client.frame(now, intent) {
            self.send(message);
        }
    }

    /// There is no shelf: nothing is kept, and whatever the client looks for is not there.
    fn answer_for_the_shelf(&mut self) {
        for ask in self.client.shelf_asks() {
            if let ShelfAsk::Look(hash) = ask {
                self.client.on_shelf(hash, None);
            }
        }
    }

    /// What is sent without a connection is lost: it was meant for the one that is gone.
    pub fn send(&mut self, m: ClientMsg) {
        let goes = self.client.on_ask(self.now, &m);
        if let Some(socket) = self.socket.as_mut().filter(|_| goes) {
            socket.send(encode(&m));
        }
    }

    /// Ends the connection for as long as `pump` is not called. The next call begins another.
    pub fn leave(&mut self) {
        self.drop_socket();
        self.retry_at = None;
        self.client.on_leave();
    }

    fn hang_up(&mut self) {
        self.drop_socket();
        self.client.on_close();
    }

    fn drop_socket(&mut self) {
        self.socket = None;
        self.waited = None;
    }
}
