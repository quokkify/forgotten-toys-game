use protocol::{ClientMsg, encode};

use crate::{Client, Intent, Socket, SocketEvent};

/// Seconds from one attempt to connect to the next.
const RETRY_EVERY: f64 = 1.0;

/// Keeps a client connected. The app and the bot call `pump` once per frame.
pub struct Driver {
    pub client: Client,
    connect: Box<dyn FnMut() -> Box<dyn Socket>>,
    socket: Option<Box<dyn Socket>>,
    retry_at: Option<f64>,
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
            now: 0.0,
        }
    }

    pub fn pump(&mut self, now: f64, intent: &Intent) {
        self.now = now;
        let due = self.retry_at.is_none_or(|at| now >= at);
        if self.socket.is_none() && !self.client.has_given_up() && due {
            self.retry_at = Some(now + RETRY_EVERY);
            self.socket = Some((self.connect)());
        }
        let events = self.socket.as_mut().map(|socket| socket.poll());
        for event in events.unwrap_or_default() {
            match event {
                SocketEvent::Open => {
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
        for message in self.client.frame(now, intent) {
            self.send(message);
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
        self.socket = None;
        self.retry_at = None;
        self.client.on_leave();
    }

    fn hang_up(&mut self) {
        self.socket = None;
        self.client.on_close();
    }
}
