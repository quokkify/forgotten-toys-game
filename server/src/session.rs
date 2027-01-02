//! One connection: what its client asks for, and the way of its character between the worlds and
//! the disk. All writes of a character go through here one after another, so an older state can
//! never land on top of a newer one.

use std::collections::{BTreeSet, VecDeque};
use std::fmt::Display;
use std::future::pending;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};
use std::vec;

use axum::body::Bytes;
use axum::extract::ws::Message;
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use protocol::{
    ClientMsg, DeathReport, Notice, PROTOCOL_VERSION, PackHash, PackInfo, PackKind, Refusal,
    ServerMsg, decode, encode, is_profile_name,
};
use sim::EntityId;
use sim::character::{Character, CharacterId};
use sim::defs::{ClassDef, ClassId};
use sim::loot::BagId;
#[cfg(feature = "dev")]
use sim::world::DevCommand;
use sim::world::{Death, WorldKind};
use tokio::sync::mpsc::{self, UnboundedReceiver};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::task::{JoinHandle, spawn_blocking};
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, sleep_until, timeout};

use crate::store::{CreateError, DeathRecord, ProfileId, SaveError, Store};
use crate::world_thread::{Closed, Command, Link, WorldEvent};
use crate::{Claim, LiveContent, Shared, StopReason, Visit};

/// Messages that may wait for a client: about eight seconds of snapshots.
const QUEUE_LIMIT: usize = 256;
/// Commands of one client that may wait in the worlds: about four seconds of inputs, all of which
/// come at once after a stall of the network.
const COMMAND_LIMIT: usize = 256;
/// Actions with things that may be on their way through the world to the disk. Each is a write of its
/// own, and nobody clicks that far ahead of the disk.
const ACTION_LIMIT: usize = 32;
/// How often a player may do something with its things, again and again.
const ACTION_EVERY: Duration = Duration::from_millis(100);
/// How many actions may come at once after a rest.
const ACTION_RESERVE: u32 = 32;
/// How often a player is told that this was too much. One that does not listen must not drown in
/// answers.
const TOLD_EVERY: Duration = Duration::from_secs(1);
/// How many pings go out in the time a client has to answer one of them.
const PINGS_IN_TIME: u32 = 3;
/// How long a connection has to be silent before its player may go on with the character over another
/// one. A client that runs speaks at least once a second, but a browser may slow down a page that
/// nobody sees further than that: then its character can be taken over too.
const SILENCE: Duration = Duration::from_millis(1500);
/// How long a connection that seems silent may still be heard. A server that has stood still has yet to
/// read what was said in the meantime.
const LAST_MOMENT: Duration = Duration::from_millis(50);
/// How long the old connection may take to let go of it.
const HANDOVER_LIMIT: Duration = Duration::from_secs(5);
/// How long a client may take to read the last messages and close its side.
const GOODBYE_LIMIT: Duration = Duration::from_secs(1);

/// Why a connection is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Closed,
    Malformed,
    WrongVersion,
    /// The client does not read what it is sent.
    Slow,
    /// The client sends more than the worlds can take.
    Flood,
    /// The client does not answer pings.
    Silent,
    /// The client was silent, and its player has come again.
    Replaced,
    WorldGone,
    SaveFailed,
    ServerStops,
}

/// Something that waits to be sent to a client.
#[derive(Debug)]
pub(crate) enum Parcel {
    Message(Bytes),
    /// Of the packs of new content. What is left of the old ones does not go out any more.
    List(Bytes),
    /// What is behind it in the queue may go before its parts and between them.
    Pack {
        hash: PackHash,
        parts: Vec<Bytes>,
        /// It goes before all packs that are not.
        urgent: bool,
    },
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

    /// Whether the client has confirmed what nobody can do without: to be shown a character and to
    /// go to town with it.
    fn has_first_packs(&self) -> bool {
        let town = PackKind::Map(WorldKind::Town.map().to_owned());
        let first = [PackKind::Numbers, PackKind::Common, town];
        first.iter().all(|kind| {
            let pack = self.content.as_ref().and_then(|c| c.pack(kind));
            pack.is_some_and(|pack| self.have.contains(&pack.hash))
        })
    }
}

/// Messages on their way to one client. Sending never waits: a client that does not keep up loses
/// its connection.
#[derive(Clone)]
pub(crate) struct Outgoing {
    queue: mpsc::Sender<Parcel>,
    overflow: Arc<Notify>,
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

    pub fn send_pack(&self, hash: PackHash, parts: Vec<Bytes>, urgent: bool) {
        self.push(Parcel::Pack {
            hash,
            parts,
            urgent,
        });
    }

    /// Whether packs that are not urgent go out too. They do until this says otherwise, and go on
    /// from where they have stopped.
    #[cfg_attr(not(test), expect(dead_code, reason = "no world asks for it yet"))]
    pub fn allow_background(&self, allowed: bool) {
        self.push(Parcel::Background(allowed));
    }

    /// The client has this pack. Of an older list, that says nothing any more.
    fn confirm(&self, hash: PackHash) {
        let mut told = self.told();
        if told.pack(hash).is_some() {
            told.have.insert(hash);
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

/// Serves one client until the connection is over and its character is on disk.
pub(crate) async fn run<E>(
    mut incoming: impl Stream<Item = Result<Message, E>> + Unpin,
    outgoing: impl Sink<Message> + Unpin + Send + 'static,
    visit: Visit,
) {
    let server = &*visit.server;
    let (out, parcels) = Outgoing::new();
    let ping_every = server.pong_limit() / PINGS_IN_TIME;
    let mut writer = tokio::spawn(write(outgoing, parcels, ping_every));
    let mut session = Session::new(server, out);
    let end = session.play(&mut incoming).await;
    session.finish(end).await;
    tracing::info!(reason = ?end, "disconnected");

    if !matches!(end, End::Slow | End::Flood | End::Silent | End::Replaced) {
        // The writer stops after the last message. Then the messages of the client are read to the
        // end: a socket closed with unread data destroys what the client has not read yet either.
        let goodbye = async {
            let _ = (&mut writer).await;
            while let Some(Ok(_)) = incoming.next().await {}
        };
        let _ = timeout(GOODBYE_LIMIT, goodbye).await;
    }
    writer.abort();
}

/// A pack on its way to a client.
struct Underway {
    hash: PackHash,
    /// Those that are left.
    parts: vec::IntoIter<Bytes>,
    urgent: bool,
}

/// Sends until nobody can put anything into the queue any more. Packs go out one after another and
/// only as far as there is nothing else to send, and what is left of them at the end does not go at all.
async fn write(
    mut socket: impl Sink<Message> + Unpin,
    mut parcels: mpsc::Receiver<Parcel>,
    ping_every: Duration,
) {
    let mut ping = interval(ping_every);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut packs: VecDeque<Underway> = VecDeque::new();
    let mut background = true;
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
                Some(Parcel::Pack { hash, parts, urgent }) => {
                    // However often a client asks, no pack waits twice.
                    match packs.iter_mut().find(|pack| pack.hash == hash) {
                        Some(pack) => pack.urgent |= urgent,
                        None => packs.push_back(Underway {
                            hash,
                            parts: parts.into_iter(),
                            urgent,
                        }),
                    }
                    continue;
                }
                Some(Parcel::Background(allowed)) => {
                    background = allowed;
                    continue;
                }
                None => break,
            },
            Some(part) = async { next_part(&mut packs, background) } => Message::Binary(part),
        };
        if socket.send(message).await.is_err() {
            return;
        }
    }
    let _ = socket.close().await;
}

/// Of the first urgent one of `packs`. If there is none, of the first one in the `background`, as long
/// as they may go on. A pack keeps its place until its last part is taken.
fn next_part(packs: &mut VecDeque<Underway>, background: bool) -> Option<Bytes> {
    let urgent = packs.iter().position(|pack| pack.urgent);
    let place = urgent.or(background.then_some(0))?;
    let parts = &mut packs.get_mut(place)?.parts;
    let part = parts.next();
    if parts.as_slice().is_empty() {
        packs.remove(place);
    }
    part
}

/// When a client was last heard. `None` while the server is busy with what it has said: whoever
/// waits for an answer is not silent, however slow the disk is.
#[derive(Clone)]
struct Heard(Arc<Mutex<Option<Instant>>>);

impl Heard {
    fn now() -> Self {
        Self(Arc::new(Mutex::new(Some(Instant::now()))))
    }

    fn set(&self, at: Option<Instant>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = at;
    }

    fn is_long_ago(&self) -> bool {
        let at = *self.0.lock().unwrap_or_else(PoisonError::into_inner);
        at.is_some_and(|at| at.elapsed() >= SILENCE)
    }
}

/// The connection that a character belongs to.
pub(crate) struct Holder {
    profile: ProfileId,
    heard: Heard,
    /// Its player has come again and waits for the character.
    replaced: Notify,
}

struct Session<'a> {
    server: &'a Shared,
    saves: Saves,
    out: Outgoing,
    /// Those that are free for commands of this client.
    places: Arc<Semaphore>,
    /// The same for its actions with things, until they are on disk.
    actions: Arc<Semaphore>,
    pace: Pace,
    /// When the client may be told again that it is too fast.
    tell_at: Instant,
    heard: Heard,
    /// `None` until the client has introduced itself.
    profile: Option<ProfileId>,
    /// Whether the client has been shown its characters. Before that, nobody can play.
    is_welcome: bool,
    /// Whether it is to see them as soon as it has the packs for that.
    list_waits: bool,
    /// `None` at the list of characters. All saves are finished then.
    stay: Option<Stay<'a>>,
    /// Whether nothing hurts the characters of the profile.
    #[cfg(feature = "test-hooks")]
    protected: bool,
}

/// Says which actions of a player are too fast.
struct Pace {
    /// When all of the reserve is there again.
    full_at: Instant,
}

impl Pace {
    fn new() -> Self {
        let full_at = Instant::now();
        Self { full_at }
    }

    fn allows_one(&mut self) -> bool {
        let now = Instant::now();
        let full_at = self.full_at.max(now) + ACTION_EVERY;
        let allowed = full_at <= now + ACTION_EVERY * ACTION_RESERVE;
        if allowed {
            self.full_at = full_at;
        }
        allowed
    }
}

/// A character in a world.
struct Stay<'a> {
    claim: Claim<'a>,
    world: WorldKind,
    id: EntityId,
    events: UnboundedReceiver<WorldEvent>,
    /// Whether going through the portal is the last thing the client has asked for.
    wants_portal: bool,
    /// Set once the character has left `world`, or has not been let in: who it is now and where the
    /// world has sent it. It goes there when it is on disk.
    leaving: Option<(Character, WorldKind)>,
    /// What the player is to read there.
    notice: Option<Notice>,
}

impl<'a> Session<'a> {
    fn new(server: &'a Shared, out: Outgoing) -> Self {
        Self {
            server,
            saves: Saves::new(server.store.clone()),
            out,
            places: Arc::new(Semaphore::new(COMMAND_LIMIT)),
            actions: Arc::new(Semaphore::new(ACTION_LIMIT)),
            pace: Pace::new(),
            tell_at: Instant::now(),
            heard: Heard::now(),
            profile: None,
            is_welcome: false,
            list_waits: false,
            stay: None,
            #[cfg(feature = "test-hooks")]
            protected: false,
        }
    }

    async fn play<E>(
        &mut self,
        incoming: &mut (impl Stream<Item = Result<Message, E>> + Unpin),
    ) -> End {
        let server = self.server;
        let overflow = self.out.overflow.clone();
        let mut content = server.content.subscribe();
        let pong_limit = server.pong_limit();
        let mut give_up_at = Instant::now() + pong_limit;
        loop {
            let holder = self.stay.as_ref().map(|stay| stay.claim.holder.clone());
            let step = tokio::select! {
                () = server.stop.requested() => Err(End::ServerStops),
                () = overflow.notified() => Err(End::Slow),
                () = sleep_until(give_up_at) => Err(End::Silent),
                () = replaced(holder.as_deref()) => Err(End::Replaced),
                message = incoming.next() => {
                    self.heard.set(None);
                    let step = match message {
                        Some(Ok(Message::Binary(bytes))) => match decode(&bytes) {
                            Ok(message) => self.obey(message).await,
                            Err(_) => Err(End::Malformed),
                        },
                        Some(Ok(Message::Text(_))) => Err(End::Malformed),
                        Some(Ok(Message::Ping(_))) => Ok(()),
                        Some(Ok(Message::Pong(_))) => {
                            give_up_at = Instant::now() + pong_limit;
                            Ok(())
                        }
                        Some(Ok(Message::Close(_)) | Err(_)) | None => Err(End::Closed),
                    };
                    self.heard.set(Some(Instant::now()));
                    step
                }
                event = next_event(&mut self.stay) => self.react(event).await,
                saved = self.saves.next() => self.confirm(saved),
                _ = content.changed() => {
                    if self.profile.is_some() {
                        self.out.send_content(&content.borrow());
                    }
                    Ok(())
                }
            };
            if let Err(end) = step {
                return end;
            }
            self.move_on();
        }
    }

    async fn finish(mut self, end: End) {
        if end == End::Malformed {
            self.out.send(&ServerMsg::Refused(Refusal::Malformed));
        }
        if end == End::SaveFailed {
            // The last good state stays on disk; nothing is written over it any more.
            if let Some(stay) = &self.stay {
                self.server.world(stay.world).send(Command::Leave(stay.id));
            }
            return;
        }
        match self.leave_world().await {
            Ok(Some((character, _))) => log_move_to_town(character.id, "closed"),
            Ok(None) => {}
            // What the world said before it broke down may still be on its way to the disk.
            Err(_) => {
                let _ = self.finish_saves().await;
            }
        }
    }

    async fn obey(&mut self, message: ClientMsg) -> Result<(), End> {
        let Some(profile) = self.profile else {
            let ClientMsg::Hello { version, profile } = message else {
                return Err(End::Malformed);
            };
            return self.greet(version, profile).await;
        };
        match message {
            ClientMsg::Hello { .. } => return Err(End::Malformed),
            ClientMsg::Ping(number) => self.out.send(&ServerMsg::Pong(number)),
            ClientMsg::Want(hash) => self.bring(hash)?,
            ClientMsg::Have(hash) => {
                self.out.confirm(hash);
                if self.list_waits {
                    self.show_characters(profile).await?;
                }
            }
            ClientMsg::Create { .. } | ClientMsg::Play { .. } if !self.is_welcome => {
                return Err(End::Malformed);
            }
            ClientMsg::Create { class } if self.stay.is_none() => {
                self.create(profile, class).await?;
            }
            ClientMsg::Play { id } if self.stay.is_none() => self.start(profile, id).await?,
            // A second click on a button that has already worked.
            ClientMsg::Create { .. } | ClientMsg::Play { .. } => {}
            // The client goes on playing in the world it has left until it hears of the next one.
            ClientMsg::Inputs { you, .. } | ClientMsg::Inv { you, .. }
                if self.stay.as_ref().is_none_or(|s| s.id != you) => {}
            ClientMsg::Inputs { frames, .. } => {
                self.tell_world(|id| Command::Inputs(id, frames))?;
            }
            ClientMsg::Inv { action, .. } => {
                if let Some(place) = self.place_for_action() {
                    self.tell_world(|id| Command::Inv(id, action, place))?;
                }
            }
            #[cfg(feature = "dev")]
            ClientMsg::Dev { .. } if !self.server.dev => self.refuse(Refusal::NoDev),
            #[cfg(feature = "dev")]
            ClientMsg::Dev { you, .. } if self.stay.as_ref().is_none_or(|s| s.id != you) => {}
            #[cfg(feature = "dev")]
            ClientMsg::Dev { command, .. } => self.develop(command).await?,
            ClientMsg::EnterPortal => {
                let closed = self.closed_doors().await?;
                if let Some(stay) = &mut self.stay {
                    stay.wants_portal = true;
                }
                self.tell_world(|id| Command::EnterPortal(id, closed))?;
            }
            ClientMsg::Escape => self.flee("escape").await?,
            ClientMsg::Hidden => {
                if self.server.bench.is_some() {
                    // For `play`, which looks for this line.
                    tracing::info!("nobody sees the game");
                }
                self.flee("hidden").await?;
            }
            ClientMsg::ToMenu => {
                // Someone who died on the way out has been shown the list already.
                if self.stay.is_none() || self.leave_world().await?.is_some() {
                    self.show_characters(profile).await?;
                }
            }
        }
        Ok(())
    }

    /// Whoever calls a boss from town goes to the rug for it, even if it has left others there. So may
    /// everyone else who has.
    #[cfg(feature = "dev")]
    async fn develop(&mut self, command: DevCommand) -> Result<(), End> {
        // A switch is no action: the panel shows it as it was asked for, so it must never get lost.
        let place = match command {
            DevCommand::Switches(_) => None,
            _ => match self.place_for_action() {
                None => return Ok(()),
                place => place,
            },
        };
        tracing::info!("developer command");
        let in_town = |stay: &Stay| stay.world == WorldKind::Town;
        if matches!(command, DevCommand::Fight { .. }) && self.stay.as_ref().is_some_and(in_town) {
            let Some((character, claim)) = self.leave_world().await? else {
                return Ok(());
            };
            self.server.world(WorldKind::Arena).send(Command::Unlock);
            self.enter(WorldKind::Arena, character, claim);
        }
        self.tell_world(|id| Command::Dev(id, command, place))
    }

    async fn greet(&mut self, version: u32, name: String) -> Result<(), End> {
        if version != PROTOCOL_VERSION {
            self.refuse(Refusal::Version {
                server: PROTOCOL_VERSION,
            });
            return Err(End::WrongVersion);
        }
        if !is_profile_name(&name) {
            return Err(End::Malformed);
        }
        #[cfg(feature = "test-hooks")]
        {
            self.protected = self.server.test.invulnerable.contains(&name);
        }
        let profile = self.ask_store(move |store| store.profile(&name)).await;
        let profile = profile.map_err(|error| self.disk_failed(error))?;
        self.out.send_content(&self.server.content.borrow());
        self.show_characters(profile).await?;
        self.profile = Some(profile);
        Ok(())
    }

    /// Only a pack of the last list.
    fn bring(&self, hash: PackHash) -> Result<(), End> {
        // Held until the pack is in the queue, so that no newer list gets there before it.
        let told = self.out.told();
        match told.pack(hash) {
            Some((info, parts)) => {
                let urgent = self.is_urgent(&info.kind);
                self.out.send_pack(hash, parts.clone(), urgent);
                Ok(())
            }
            // The new list has crossed with the question. Of that, the client will ask again.
            None if told.older.contains(&hash) => Ok(()),
            None => Err(End::Malformed),
        }
    }

    /// Whether the client cannot go on without it. Everything else is for later.
    fn is_urgent(&self, kind: &PackKind) -> bool {
        let PackKind::Map(map) = kind else {
            return true;
        };
        let here = self.stay.as_ref().map(|stay| stay.world);
        *map == WorldKind::Town.map() || here.is_some_and(|world| *map == world.map())
    }

    /// At once, or as soon as the client has the first packs of the last list.
    async fn show_characters(&mut self, profile: ProfileId) -> Result<(), End> {
        self.list_waits = !self.out.told().has_first_packs();
        if self.list_waits {
            return Ok(());
        }
        let characters = self.ask_store(move |store| store.list(profile)).await;
        let characters = characters.map_err(|error| self.disk_failed(error))?;
        self.out.send(&ServerMsg::Welcome { characters });
        self.is_welcome = true;
        Ok(())
    }

    async fn create(&mut self, profile: ProfileId, class: ClassId) -> Result<(), End> {
        let rules = self.server.content.borrow().rules.clone();
        let Some(def) = rules.classes.get(&class) else {
            self.refuse(Refusal::Malformed);
            return Ok(());
        };
        let character = newcomer(class, def);
        match self
            .ask_store(move |store| store.create(profile, &character))
            .await
        {
            Ok(_) => self.show_characters(profile).await,
            Err(CreateError::Limit) => {
                self.refuse(Refusal::Limit);
                Ok(())
            }
            Err(CreateError::Storage(error)) => Err(self.disk_failed(error)),
        }
    }

    async fn start(&mut self, profile: ProfileId, id: CharacterId) -> Result<(), End> {
        // Before loading: what the character's last connection still had to save must be there.
        let Some(claim) = self.claim(profile, id).await else {
            self.refuse(Refusal::InUse);
            return Ok(());
        };
        match self.ask_store(move |store| store.load(profile, id)).await {
            Ok(Some(character)) => {
                self.enter(WorldKind::Town, character, claim);
            }
            Ok(None) => self.refuse(Refusal::NoSuchCharacter),
            Err(error) => {
                tracing::error!("cannot load a character: {error:#}");
                self.refuse(Refusal::NoSuchCharacter);
            }
        }
        Ok(())
    }

    /// `None` if the character belongs to another connection. One of the same player that has fallen
    /// silent has to let go of it first, which it does as if it were lost.
    async fn claim(&self, profile: ProfileId, id: CharacterId) -> Option<Claim<'a>> {
        let server = self.server;
        let attempt = || {
            let me = Holder {
                profile,
                heard: self.heard.clone(),
                replaced: Notify::new(),
            };
            server.claim(id, me)
        };
        let is_lost = |other: &Holder| other.profile == profile && other.heard.is_long_ago();
        match attempt() {
            Err(other) if is_lost(&other) => sleep(LAST_MOMENT).await,
            done => return done.ok(),
        }
        let lost = match attempt() {
            Err(other) if is_lost(&other) => other,
            done => return done.ok(),
        };
        lost.replaced.notify_one();
        // From here on it ends, whatever it says.
        let claimed = async {
            loop {
                let freed = server.freed.notified();
                match attempt() {
                    Ok(claim) => return Some(claim),
                    Err(other) if Arc::ptr_eq(&other, &lost) => freed.await,
                    // Someone else who has waited was quicker.
                    Err(_) => return None,
                }
            }
        };
        timeout(HANDOVER_LIMIT, claimed).await.ok().flatten()
    }

    /// Returns what stands for the character there.
    fn enter(&mut self, world: WorldKind, character: Character, claim: Claim<'a>) -> EntityId {
        // A new one every time: a world may still remember the shots of an earlier stay.
        let id = self.server.new_entity();
        let (sender, events) = mpsc::unbounded_channel();
        let link = Link {
            client: self.out.clone(),
            events: sender,
        };
        self.server.world(world).send(Command::Join {
            id,
            character: Box::new(character),
            link,
        });
        #[cfg(feature = "test-hooks")]
        if self.protected {
            self.server.world(world).send(Command::Protect(id));
        }
        // It would take the player out of the world.
        self.list_waits = false;
        self.stay = Some(Stay {
            claim,
            world,
            id,
            events,
            wants_portal: false,
            leaving: None,
            notice: None,
        });
        id
    }

    /// Which doors of the town are closed to the character. The worlds behind them are asked before it
    /// leaves the town, so that whoever is refused never does. That the arena lets someone in stays
    /// true: only those who leave it can be locked out. In the attic, someone else may take the last
    /// place meanwhile, and then `WorldEvent::Full` tells of it.
    async fn closed_doors(&self) -> Result<Closed, End> {
        let in_town = |stay: &&Stay| stay.world == WorldKind::Town;
        let Some(stay) = self.stay.as_ref().filter(in_town) else {
            return Ok(Closed::default());
        };
        let (answer, refused) = oneshot::channel();
        let question = Command::Refuses(stay.claim.character, answer);
        self.server.world(WorldKind::Arena).send(question);
        let (answer, full) = oneshot::channel();
        let question = Command::IsFull(answer);
        self.server.world(WorldKind::Attic).send(question);
        Ok(Closed {
            rug: refused.await.map_err(|_| End::WorldGone)?,
            attic: full.await.map_err(|_| End::WorldGone)?,
        })
    }

    /// Takes a character that has left its world to the next one, if it is on disk.
    fn move_on(&mut self) {
        if !self.saves.is_empty() {
            return;
        }
        let Some(Stay {
            claim,
            world,
            wants_portal,
            leaving: Some((character, to)),
            notice,
            ..
        }) = self.stay.take_if(|stay| stay.leaving.is_some())
        else {
            return;
        };
        if world != WorldKind::Town {
            let reason = match (notice, wants_portal) {
                (Some(_), _) => "full",
                (None, true) => "portal",
                (None, false) => "link",
            };
            log_move_to_town(character.id, reason);
        }
        let to = if wants_portal { to } else { WorldKind::Town };
        let id = self.enter(to, character, claim);
        if let Some(notice) = notice {
            // Through the world, so that it comes after the character has got there.
            self.server.world(to).send(Command::Tell(id, notice));
        }
    }

    /// Out of the arena or the attic; whoever is in town already stays there, even if the portal has
    /// let them through in the meantime.
    async fn flee(&mut self, reason: &str) -> Result<(), End> {
        if let Some(stay) = &mut self.stay
            && stay.world == WorldKind::Town
        {
            stay.wants_portal = false;
            return Ok(());
        }
        if let Some((character, claim)) = self.leave_world().await? {
            log_move_to_town(character.id, reason);
            self.enter(WorldKind::Town, character, claim);
        }
        Ok(())
    }

    /// Takes the character out of its world at once and waits until it is on disk. `None` if there
    /// is no character, or if it died before it could leave.
    async fn leave_world(&mut self) -> Result<Option<(Character, Claim<'a>)>, End> {
        if let Some(stay) = &self.stay {
            self.server.world(stay.world).send(Command::Leave(stay.id));
        }
        while self.stay.as_ref().is_some_and(|s| s.leaving.is_none()) {
            let event = next_event(&mut self.stay).await;
            self.react(event).await?;
        }
        self.finish_saves().await?;
        let stay = self.stay.take();
        Ok(stay.and_then(|stay| Some((stay.leaving?.0, stay.claim))))
    }

    async fn react(&mut self, event: Option<WorldEvent>) -> Result<(), End> {
        match event {
            Some(WorldEvent::Changed {
                character,
                place,
                dropped,
            }) => {
                // Remembered now: by the time this is on disk, the player may be elsewhere or dead.
                let world = self.stay.as_ref().map(|stay| stay.world);
                if world.is_none() && dropped.is_some() {
                    // Only a stay has events. Without one, the thing stays hidden from the others.
                    let character = character.id;
                    tracing::error!(character, ?dropped, "a drop in no world is never settled");
                }
                self.saves.push(character, place, world.zip(dropped));
            }
            Some(WorldEvent::Left { character, to }) => {
                self.saves.push(character.clone(), None, None);
                if let Some(stay) = &mut self.stay {
                    stay.leaving = Some((character, to));
                }
            }
            Some(WorldEvent::Full { character }) => {
                // There is nothing to save: it was on disk before it came.
                if let Some(stay) = &mut self.stay {
                    stay.leaving = Some((character, WorldKind::Town));
                    stay.notice = Some(Notice::AtticFull);
                }
            }
            Some(WorldEvent::Died { death, killer }) => self.bury(death, killer).await?,
            None => return Err(End::WorldGone),
        }
        Ok(())
    }

    async fn bury(&mut self, death: Death, killer_name: String) -> Result<(), End> {
        let stay = self.stay.take();
        self.finish_saves().await?;
        let Death {
            character,
            killer,
            rounds,
            level,
            ..
        } = death;
        tracing::info!(character = character.id, killer = killer.0, rounds, "died");
        let report = DeathReport {
            killer: killer_name,
            rounds,
            level,
            gear: character.gear.clone(),
        };
        let record = DeathRecord {
            id: character.id,
            killer,
            rounds,
            level,
            gear: character.gear,
            at: SystemTime::now(),
        };
        let buried = self.ask_store(move |store| store.bury(&record)).await;
        buried.map_err(|error| self.save_failed(error))?;
        drop(stay);
        self.out.send(&ServerMsg::Died(report));
        match self.profile {
            Some(profile) => self.show_characters(profile).await,
            None => Ok(()),
        }
    }

    async fn finish_saves(&mut self) -> Result<(), End> {
        while !self.saves.is_empty() {
            let saved = self.saves.next().await;
            self.confirm(saved)?;
        }
        Ok(())
    }

    fn confirm(&self, saved: Result<Saved, SaveError>) -> Result<(), End> {
        let (character, dropped) = saved.map_err(|error| self.save_failed(error))?;
        if let Some((world, (bag, uid))) = dropped {
            self.server.world(world).send(Command::Settled(bag, uid));
        }
        self.out.send(&ServerMsg::Character(character));
        Ok(())
    }

    fn save_failed(&self, error: SaveError) -> End {
        if let SaveError::Storage(error) = error {
            return self.disk_failed(error);
        }
        // The disk is fine, but it knows of no such living character: only this one is lost.
        tracing::error!("cannot save a character: {error}");
        self.out.send(&ServerMsg::Notice(Notice::SaveFailed));
        End::SaveFailed
    }

    /// Without the disk, playing on would only lose more.
    fn disk_failed(&self, error: anyhow::Error) -> End {
        self.out.send(&ServerMsg::Notice(Notice::SaveFailed));
        let reason = StopReason::SaveFailed(format!("{error:#}"));
        self.server.stop.request(reason);
        End::SaveFailed
    }

    /// Runs a command of the store, which blocks, off the threads that serve the connections.
    async fn ask_store<T, E>(
        &self,
        command: impl FnOnce(&Store) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<anyhow::Error> + Send + 'static,
    {
        let store = self.server.store.clone();
        let done = spawn_blocking(move || command(&store)).await;
        done.unwrap_or_else(|panic| Err(anyhow::Error::from(panic).into()))
    }

    fn tell_world(&self, command: impl FnOnce(EntityId) -> Command) -> Result<(), End> {
        // Late messages from a game that has just ended have nowhere to go.
        let Some(stay) = &self.stay else {
            return Ok(());
        };
        let place = self.places.clone().try_acquire_owned();
        let place = place.map_err(|_| End::Flood)?;
        let world = self.server.world(stay.world);
        world.send_for_client(command(stay.id), place);
        Ok(())
    }

    /// `None` if the player has done too much at once. It is told so.
    fn place_for_action(&mut self) -> Option<OwnedSemaphorePermit> {
        let place = self.actions.clone().try_acquire_owned().ok();
        let place = place.filter(|_| self.pace.allows_one());
        if place.is_none() {
            self.tell_too_fast();
        }
        place
    }

    fn tell_too_fast(&mut self) {
        let now = Instant::now();
        if now >= self.tell_at {
            self.tell_at = now + TOLD_EVERY;
            self.out.send(&ServerMsg::Notice(Notice::TooFast));
        }
    }

    fn refuse(&self, refusal: Refusal) {
        self.out.send(&ServerMsg::Refused(refusal));
    }
}

/// Returns when somebody else waits for the character. Never if there is none.
async fn replaced(holder: Option<&Holder>) {
    match holder {
        Some(holder) => holder.replaced.notified().await,
        None => pending().await,
    }
}

/// `None` if the world has dropped the character without a word. Waits forever if the character is
/// in no world.
async fn next_event(stay: &mut Option<Stay<'_>>) -> Option<WorldEvent> {
    match stay {
        Some(stay) if stay.leaving.is_none() => stay.events.recv().await,
        _ => pending().await,
    }
}

/// What a player has put down for everyone: the world it lies in, the bag there and the number of the
/// thing in it. That world has to hear when the character is on disk without it.
type Dropped = (WorldKind, (BagId, u64));

/// A character that is on disk, and the thing whose drop was saved with this write.
type Saved = (Character, Option<Dropped>);

/// The writes of a character, each started only when the one before it is finished. None is left out
/// because a newer one is waiting already, but after one that fails, the rest are given up.
struct Saves {
    store: Store,
    /// Each with the place of the action that it comes from, if it was one, and what that has dropped.
    waiting: VecDeque<(Character, Option<OwnedSemaphorePermit>, Option<Dropped>)>,
    /// Never `None` while something is waiting.
    running: Option<JoinHandle<Result<Saved, SaveError>>>,
}

impl Saves {
    fn new(store: Store) -> Self {
        Self {
            store,
            waiting: VecDeque::new(),
            running: None,
        }
    }

    fn push(
        &mut self,
        character: Character,
        place: Option<OwnedSemaphorePermit>,
        dropped: Option<Dropped>,
    ) {
        self.waiting.push_back((character, place, dropped));
        if self.running.is_none() {
            self.start_next();
        }
    }

    fn start_next(&mut self) {
        self.running = self.waiting.pop_front().map(|(character, place, dropped)| {
            let store = self.store.clone();
            spawn_blocking(move || {
                let _until_written = place;
                store.save(&character).map(|()| (character, dropped))
            })
        });
    }

    fn is_empty(&self) -> bool {
        self.running.is_none()
    }

    /// The outcome of the next write; waits forever while there is none. Dropping the future
    /// halfway loses nothing.
    async fn next(&mut self) -> Result<Saved, SaveError> {
        let Some(running) = &mut self.running else {
            return pending().await;
        };
        let saved = running.await;
        let saved = saved.unwrap_or_else(|panic| Err(SaveError::Storage(panic.into())));
        if saved.is_err() {
            // A failure ends the connection, and no write may outlive its claim on the character.
            self.waiting.clear();
        }
        self.start_next();
        saved
    }
}

/// The store assigns the real id.
pub(crate) fn newcomer(class: ClassId, def: &ClassDef) -> Character {
    Character::new(class, def, rand::random)
}

fn log_move_to_town(character: CharacterId, reason: impl Display) {
    tracing::info!(character, %reason, "to_town");
}

#[cfg(test)]
mod tests;
