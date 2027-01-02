//! What is sent to one client: messages at once, and the packs of the content behind them.

use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use std::vec;

use axum::body::Bytes;
use axum::extract::ws::Message;
use futures_util::{Sink, SinkExt};
use protocol::{PackHash, PackInfo, PackKind, ServerMsg, encode};
use sim::world::WorldKind;
use tokio::sync::{Notify, mpsc};
use tokio::time::{MissedTickBehavior, interval};

use crate::LiveContent;

/// Messages that may wait for a client: about eight seconds of snapshots.
const QUEUE_LIMIT: usize = 256;

/// Something that waits to be sent to a client.
#[derive(Debug)]
pub(crate) enum Parcel {
    Message(Bytes),
    /// Of the packs of new content. What is left of the old ones does not go out any more.
    List(Bytes),
    /// What is behind it in the queue may go before its parts and between them.
    Pack {
        hash: PackHash,
        kind: PackKind,
        parts: Vec<Bytes>,
    },
    /// The client has this pack. What is left of another copy does not go out any more.
    Confirmed(PackHash),
    /// The world whose map is urgent from now on, if there is one.
    Goal(Option<WorldKind>),
    /// Whether packs that are not urgent may go on.
    Background(bool),
}

/// What a client has been told of the packs, and what it has said of them since.
#[derive(Default)]
struct Told {
    /// Whose list was the last one. `None` before the first.
    content: Option<Arc<LiveContent>>,
    /// The packs of that list that the client has confirmed.
    have: BTreeSet<PackHash>,
    /// The packs of all lists before that.
    older: BTreeSet<PackHash>,
}

impl Told {
    /// One of the last list, and its parts.
    fn pack(&self, hash: PackHash) -> Option<&(PackInfo, Vec<Bytes>)> {
        let mut packs = self.content.iter().flat_map(|content| &content.packs);
        packs.find(|(info, _)| info.hash == hash)
    }

    /// Whether the client has confirmed this one of the last list.
    fn has(&self, kind: &PackKind) -> bool {
        let pack = self.content.as_ref().and_then(|c| c.pack(kind));
        pack.is_some_and(|pack| self.have.contains(&pack.hash))
    }
}

/// Messages on their way to one client. Sending never waits: a client that does not keep up loses
/// its connection.
#[derive(Clone)]
pub(crate) struct Outgoing {
    queue: mpsc::Sender<Parcel>,
    pub overflow: Arc<Notify>,
    /// Here and not in the session, because a world may be the first to tell of new content. An answer
    /// of the client can only be about a list that is in here.
    told: Arc<Mutex<Told>>,
}

impl Outgoing {
    pub fn new() -> (Self, mpsc::Receiver<Parcel>) {
        let (queue, parcels) = mpsc::channel(QUEUE_LIMIT);
        let outgoing = Self {
            queue,
            overflow: Arc::default(),
            told: Arc::default(),
        };
        (outgoing, parcels)
    }

    pub fn send(&self, message: &ServerMsg) {
        self.push(Parcel::Message(encode(message).into()));
    }

    /// Tells which packs there are, unless the client has been told of this content or newer already.
    /// The session and the world both tell of new content, and whoever comes second can be sure that
    /// the list is in the queue.
    pub fn send_content(&self, content: &Arc<LiveContent>) {
        let mut told = self.told();
        let last = told.content.as_ref();
        if last.is_some_and(|last| last.version >= content.version) {
            return;
        }
        if let Some(last) = told.content.replace(content.clone()) {
            told.older
                .extend(last.packs.iter().map(|(info, _)| info.hash));
        }
        told.have.clear();
        self.push(Parcel::List(content.list.clone()));
    }

    /// Sends a pack if it is one of the last list. `false` if the client has never been told of it.
    pub fn bring(&self, hash: PackHash) -> bool {
        // Held until the pack is in the queue, so that no newer list gets there before it.
        let told = self.told();
        let Some((info, parts)) = told.pack(hash) else {
            // A new list can cross with the question. Of that, the client will ask again.
            return told.older.contains(&hash);
        };
        self.push(Parcel::Pack {
            hash,
            kind: info.kind.clone(),
            parts: parts.clone(),
        });
        true
    }

    /// The character of the client is in this world or on its way there. That alone sends nothing: it
    /// only says which of the packs that the client wants cannot wait.
    pub fn head_for(&self, goal: Option<WorldKind>) {
        self.push(Parcel::Goal(goal));
    }

    /// Whether packs that are not urgent go out too. They do until this says otherwise, and go on
    /// from where they have stopped.
    pub fn allow_background(&self, allowed: bool) {
        self.push(Parcel::Background(allowed));
    }

    /// Whether the client has confirmed what nobody can do without: to be shown a character and to
    /// go to town with it.
    pub fn has_first_packs(&self) -> bool {
        self.lacks_packs_of(WorldKind::Town).is_none()
    }

    /// `None` if the client has confirmed all that it needs in `world`: the numbers, the common pages
    /// and the map. Otherwise the version of the content that it was told of last: it has to confirm
    /// the packs of that one.
    pub fn lacks_packs_of(&self, world: WorldKind) -> Option<u32> {
        let map = PackKind::Map(world.map().to_owned());
        let needed = [PackKind::Numbers, PackKind::Common, map];
        let told = self.told();
        let version = told.content.as_ref().map_or(0, |c| c.version);
        (!needed.iter().all(|kind| told.has(kind))).then_some(version)
    }

    /// The client has this pack. Of an older list, that says nothing any more.
    pub fn confirm(&self, hash: PackHash) {
        let mut told = self.told();
        if told.pack(hash).is_some() {
            told.have.insert(hash);
            self.push(Parcel::Confirmed(hash));
        }
    }

    fn told(&self) -> MutexGuard<'_, Told> {
        self.told.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn push(&self, parcel: Parcel) {
        if let Err(mpsc::error::TrySendError::Full(_)) = self.queue.try_send(parcel) {
            self.overflow.notify_one();
        }
    }
}

/// A pack on its way to a client.
struct Underway {
    hash: PackHash,
    kind: PackKind,
    /// Those that are left.
    parts: vec::IntoIter<Bytes>,
}

impl Underway {
    /// Whether the client cannot go on without it. Everything else is for later.
    fn is_urgent(&self, goal: Option<WorldKind>) -> bool {
        let PackKind::Map(map) = &self.kind else {
            return true;
        };
        *map == WorldKind::Town.map() || goal.is_some_and(|world| *map == world.map())
    }
}

/// Sends until nobody can put anything into the queue any more. Packs go out one after another and
/// only as far as there is nothing else to send, and what is left of them at the end does not go at all.
pub(crate) async fn write(
    mut socket: impl Sink<Message> + Unpin,
    mut parcels: mpsc::Receiver<Parcel>,
    ping_every: Duration,
) {
    let mut ping = interval(ping_every);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut packs: VecDeque<Underway> = VecDeque::new();
    let (mut goal, mut background) = (None, true);
    loop {
        let message = tokio::select! {
            biased;
            _ = ping.tick() => Message::Ping(Bytes::new()),
            parcel = parcels.recv() => match parcel {
                Some(Parcel::Message(message)) => Message::Binary(message),
                Some(Parcel::List(list)) => {
                    packs.clear();
                    Message::Binary(list)
                }
                Some(Parcel::Pack { hash, kind, parts }) => {
                    // However often a client asks, no pack waits twice.
                    if packs.iter().all(|pack| pack.hash != hash) {
                        let parts = parts.into_iter();
                        packs.push_back(Underway { hash, kind, parts });
                    }
                    continue;
                }
                Some(Parcel::Confirmed(hash)) => {
                    packs.retain(|pack| pack.hash != hash);
                    continue;
                }
                Some(Parcel::Goal(world)) => {
                    goal = world;
                    continue;
                }
                Some(Parcel::Background(allowed)) => {
                    background = allowed;
                    continue;
                }
                None => break,
            },
            Some(part) = async { next_part(&mut packs, goal, background) } => Message::Binary(part),
        };
        if socket.send(message).await.is_err() {
            return;
        }
    }
    let _ = socket.close().await;
}

/// Of the first one of `packs` that is urgent on the way to `goal`. If there is none, of the first one
/// in the `background`, as long as they may go on. A pack keeps its place until its last part is taken.
fn next_part(
    packs: &mut VecDeque<Underway>,
    goal: Option<WorldKind>,
    background: bool,
) -> Option<Bytes> {
    let urgent = packs.iter().position(|pack| pack.is_urgent(goal));
    let place = urgent.or(background.then_some(0))?;
    let parts = &mut packs.get_mut(place)?.parts;
    let part = parts.next();
    if parts.as_slice().is_empty() {
        packs.remove(place);
    }
    part
}
