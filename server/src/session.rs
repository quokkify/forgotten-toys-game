//! One connection: what its client asks for, and the way of its character between the worlds and
//! the disk. All writes of a character go through here one after another, so an older state can
//! never land on top of a newer one.

use std::collections::VecDeque;
use std::fmt::Display;
use std::future::pending;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use axum::body::Bytes;
use axum::extract::ws::Message;
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use protocol::{
    ClientMsg, DeathReport, Notice, PROTOCOL_VERSION, Refusal, ServerMsg, decode, encode,
    is_profile_name,
};
use sim::EntityId;
use sim::character::{Character, CharacterId};
use sim::defs::{ClassDef, ClassId};
use sim::world::{Death, WorldKind};
use tokio::sync::mpsc::{self, UnboundedReceiver};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::task::{JoinHandle, spawn_blocking};
use tokio::time::{Instant, MissedTickBehavior, interval, sleep_until, timeout};

use crate::store::{CreateError, DeathRecord, ProfileId, SaveError, Store};
use crate::world_thread::{Command, Link, WorldEvent};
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
    WorldGone,
    SaveFailed,
    ServerStops,
}

/// Something that waits to be sent to a client.
#[derive(Debug)]
pub(crate) enum Parcel {
    Message(Bytes),
    /// In parts. What is behind them in the queue may go between them, but not before the first: from
    /// there on, the client knows that something new is coming.
    Content(Vec<Bytes>),
}

/// Messages on their way to one client. Sending never waits: a client that does not keep up loses
/// its connection.
#[derive(Clone)]
pub(crate) struct Outgoing {
    queue: mpsc::Sender<Parcel>,
    overflow: Arc<Notify>,
    /// The version of the last content sent, `None` before the first.
    content: Arc<Mutex<Option<u32>>>,
}

impl Outgoing {
    pub fn new() -> (Self, mpsc::Receiver<Parcel>) {
        let (queue, parcels) = mpsc::channel(QUEUE_LIMIT);
        let outgoing = Self {
            queue,
            overflow: Arc::default(),
            content: Arc::default(),
        };
        (outgoing, parcels)
    }

    pub fn send(&self, message: &ServerMsg) {
        self.push(Parcel::Message(encode(message).into()));
    }

    /// Unless the client has been sent this content or newer already. The session and the world both
    /// tell of new content, and whoever comes second can be sure that it is in the queue.
    pub fn send_content(&self, content: &LiveContent) {
        let mut sent = self.content.lock().unwrap_or_else(PoisonError::into_inner);
        if sent.is_none_or(|version| version < content.version) {
            *sent = Some(content.version);
            self.push(Parcel::Content(content.parts.clone()));
        }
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

    if !matches!(end, End::Slow | End::Flood | End::Silent) {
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

/// Sends until nobody can put anything into the queue any more. Content goes out only as far as there
/// is nothing else to send, and what is left of it at the end does not go at all.
async fn write(
    mut socket: impl Sink<Message> + Unpin,
    mut parcels: mpsc::Receiver<Parcel>,
    ping_every: Duration,
) {
    let mut ping = interval(ping_every);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut parts = Vec::new().into_iter();
    loop {
        let message = tokio::select! {
            biased;
            _ = ping.tick() => Message::Ping(Bytes::new()),
            parcel = parcels.recv() => match parcel {
                Some(Parcel::Message(message)) => Message::Binary(message),
                Some(Parcel::Content(newer)) => {
                    parts = newer.into_iter();
                    let Some(first) = parts.next() else { continue };
                    Message::Binary(first)
                }
                None => break,
            },
            Some(part) = async { parts.next() } => Message::Binary(part),
        };
        if socket.send(message).await.is_err() {
            return;
        }
    }
    let _ = socket.close().await;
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
    /// `None` until the client has introduced itself.
    profile: Option<ProfileId>,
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
    /// Set once the character has left `world`: who it is now and where the world has sent it. It
    /// goes there when it is on disk.
    leaving: Option<(Character, WorldKind)>,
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
            profile: None,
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
            let step = tokio::select! {
                () = server.stop.requested() => Err(End::ServerStops),
                () = overflow.notified() => Err(End::Slow),
                () = sleep_until(give_up_at) => Err(End::Silent),
                message = incoming.next() => match message {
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
                },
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
                let place = self.actions.clone().try_acquire_owned().ok();
                match place.filter(|_| self.pace.allows_one()) {
                    Some(place) => self.tell_world(|id| Command::Inv(id, action, place))?,
                    None => self.tell_too_fast(),
                }
            }
            ClientMsg::EnterPortal => {
                if self.is_locked_out().await? {
                    self.refuse(Refusal::ArenaLocked);
                    return Ok(());
                }
                if let Some(stay) = &mut self.stay {
                    stay.wants_portal = true;
                }
                self.tell_world(Command::EnterPortal)?;
            }
            ClientMsg::Escape => self.flee("escape").await?,
            ClientMsg::Hidden => self.flee("hidden").await?,
            ClientMsg::ToMenu => {
                // Someone who died on the way out has been shown the list already.
                if self.stay.is_none() || self.leave_world().await?.is_some() {
                    self.show_characters(profile).await?;
                }
            }
        }
        Ok(())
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
        self.show_characters(profile).await?;
        self.out.send_content(&self.server.content.borrow());
        self.profile = Some(profile);
        Ok(())
    }

    async fn show_characters(&mut self, profile: ProfileId) -> Result<(), End> {
        let characters = self.ask_store(move |store| store.list(profile)).await;
        let characters = characters.map_err(|error| self.disk_failed(error))?;
        self.out.send(&ServerMsg::Welcome { characters });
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
        let Some(claim) = self.server.claim(id) else {
            self.refuse(Refusal::InUse);
            return Ok(());
        };
        match self.ask_store(move |store| store.load(profile, id)).await {
            Ok(Some(character)) => self.enter(WorldKind::Town, character, claim),
            Ok(None) => self.refuse(Refusal::NoSuchCharacter),
            Err(error) => {
                tracing::error!("cannot load a character: {error:#}");
                self.refuse(Refusal::NoSuchCharacter);
            }
        }
        Ok(())
    }

    fn enter(&mut self, world: WorldKind, character: Character, claim: Claim<'a>) {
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
        self.stay = Some(Stay {
            claim,
            world,
            id,
            events,
            wants_portal: false,
            leaving: None,
        });
    }

    /// Whether the arena would send the character back. It is asked before the character leaves the
    /// town, which then keeps its place there. The answer holds: only someone who leaves the arena
    /// can be locked out of it.
    async fn is_locked_out(&self) -> Result<bool, End> {
        let in_town = |stay: &&Stay| stay.world == WorldKind::Town;
        let Some(stay) = self.stay.as_ref().filter(in_town) else {
            return Ok(false);
        };
        let (answer, refused) = oneshot::channel();
        let question = Command::Refuses(stay.claim.character, answer);
        self.server.world(WorldKind::Arena).send(question);
        refused.await.map_err(|_| End::WorldGone)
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
            ..
        }) = self.stay.take_if(|stay| stay.leaving.is_some())
        else {
            return;
        };
        if world == WorldKind::Arena {
            log_move_to_town(character.id, "link");
        }
        let to = if wants_portal { to } else { WorldKind::Town };
        self.enter(to, character, claim);
    }

    /// Out of the arena; whoever is in town already stays there, even if the portal has let them
    /// through in the meantime.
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
            Some(WorldEvent::Changed { character, place }) => self.saves.push(character, place),
            Some(WorldEvent::Left { character, to }) => {
                self.saves.push(character.clone(), None);
                if let Some(stay) = &mut self.stay {
                    stay.leaving = Some((character, to));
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
            ..
        } = death;
        tracing::info!(character = character.id, killer = killer.0, rounds, "died");
        let report = DeathReport {
            killer: killer_name,
            rounds,
            gear: character.gear.clone(),
        };
        let record = DeathRecord {
            id: character.id,
            killer,
            rounds,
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

    fn confirm(&self, saved: Result<Character, SaveError>) -> Result<(), End> {
        let character = saved.map_err(|error| self.save_failed(error))?;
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

/// `None` if the world has dropped the character without a word. Waits forever if the character is
/// in no world.
async fn next_event(stay: &mut Option<Stay<'_>>) -> Option<WorldEvent> {
    match stay {
        Some(stay) if stay.leaving.is_none() => stay.events.recv().await,
        _ => pending().await,
    }
}

/// The writes of a character, each started only when the one before it is finished.
struct Saves {
    store: Store,
    /// Each with the place of the action that it comes from, if it was one.
    waiting: VecDeque<(Character, Option<OwnedSemaphorePermit>)>,
    /// Never `None` while something is waiting.
    running: Option<JoinHandle<Result<Character, SaveError>>>,
}

impl Saves {
    fn new(store: Store) -> Self {
        Self {
            store,
            waiting: VecDeque::new(),
            running: None,
        }
    }

    fn push(&mut self, character: Character, place: Option<OwnedSemaphorePermit>) {
        self.waiting.push_back((character, place));
        if self.running.is_none() {
            self.start_next();
        }
    }

    fn start_next(&mut self) {
        self.running = self.waiting.pop_front().map(|(character, place)| {
            let store = self.store.clone();
            spawn_blocking(move || {
                let _until_written = place;
                store.save(&character).map(|()| character)
            })
        });
    }

    fn is_empty(&self) -> bool {
        self.running.is_none()
    }

    /// The outcome of the next write; waits forever while there is none. Dropping the future
    /// halfway loses nothing.
    async fn next(&mut self) -> Result<Character, SaveError> {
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
mod tests {
    use std::convert::Infallible;

    use futures_util::{sink, stream};
    use protocol::ContentParts;
    use sim::defs::EnemyDefId;
    use sim::inventory::InvAction;
    use tempfile::{TempDir, tempdir};
    use tokio::sync::mpsc::unbounded_channel;
    use tokio::time::sleep;

    use super::*;
    use crate::PONG_LIMIT;

    const PING_EVERY: Duration = Duration::from_secs(5);
    const MBIT: u32 = 1_000_000 / 8;

    fn visit() -> (TempDir, Visit) {
        let data = tempdir().unwrap();
        let content = LiveContent::load("../data".as_ref()).unwrap();
        let store = Store::open(data.path()).unwrap();
        let (shared, _threads) = Shared::new(0, store, content).unwrap();
        (data, Shared::visit(Arc::new(shared)))
    }

    fn hello() -> Result<Message, Infallible> {
        let hello = ClientMsg::Hello {
            version: PROTOCOL_VERSION,
            profile: "owner".to_owned(),
        };
        Ok(Message::Binary(encode(&hello).into()))
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_that_answers_no_pings_is_dropped() {
        let (_data, visit) = visit();
        let start = Instant::now();
        let incoming = stream::iter([hello()]).chain(stream::pending());
        run(incoming, sink::drain(), visit).await;
        assert_eq!(start.elapsed().as_secs(), PONG_LIMIT.as_secs());
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_that_answers_pings_may_stay() {
        let (_data, visit) = visit();
        let start = Instant::now();
        let pongs = stream::iter(0..12).then(|_| async {
            sleep(PING_EVERY).await;
            Ok(Message::Pong(Bytes::new()))
        });
        let incoming = stream::iter([hello()])
            .chain(Box::pin(pongs))
            .chain(stream::pending());
        run(incoming, sink::drain(), visit).await;
        let expected = 12 * PING_EVERY + PONG_LIMIT;
        assert_eq!(start.elapsed().as_secs(), expected.as_secs());
    }

    /// A link on which `rate` bytes a second arrive at the other end. Like the system, it takes a
    /// little more than `http::SEND_BUFFER` ahead of them.
    fn link(
        rate: u32,
    ) -> (
        impl Sink<Message> + Unpin + Send,
        UnboundedReceiver<Message>,
    ) {
        const AHEAD: u32 = 147_000;
        let (sender, mut on_the_way) = unbounded_channel();
        let near_end = sink::unfold(Instant::now(), move |free_at: Instant, message| {
            let size = match &message {
                Message::Binary(bytes) => bytes.len() as u32,
                _ => 0,
            };
            let takes = Duration::from_secs(1) * (size + 10) / rate;
            let free_at = free_at.max(Instant::now()) + takes;
            let _ = sender.send((free_at, message));
            async move {
                sleep_until(free_at - Duration::from_secs(1) * AHEAD / rate).await;
                Ok::<_, Infallible>(free_at)
            }
        });
        let (sender, far_end) = unbounded_channel();
        tokio::spawn(async move {
            while let Some((at, message)) = on_the_way.recv().await {
                sleep_until(at).await;
                let _ = sender.send(message);
            }
        });
        (Box::pin(near_end), far_end)
    }

    /// Everything that is in `message`, with content in one piece once its last part is there.
    fn heard(message: &Message, parts: &mut ContentParts) -> Option<ServerMsg> {
        let Message::Binary(bytes) = message else {
            return None;
        };
        match decode(bytes).unwrap() {
            ServerMsg::Part(part) => parts.add(part).unwrap().map(ServerMsg::Content),
            message => Some(message),
        }
    }

    /// With the real content and the real patience of the server.
    #[tokio::test(start_paused = true)]
    async fn a_client_with_a_slow_link_gets_the_content() {
        for rate in [MBIT, MBIT / 5] {
            let (_data, visit) = visit();
            let (near_end, mut far_end) = link(rate);
            let (sender, answers) = unbounded_channel();
            sender.send(hello()).unwrap();
            let incoming = stream::unfold(answers, async |mut answers| {
                Some((answers.recv().await?, answers))
            });
            let client = tokio::spawn(async move {
                let ask = || Message::Binary(encode(&ClientMsg::Ping(1)).into());
                let (start, mut parts) = (Instant::now(), ContentParts::default());
                let (mut asked, mut latest) = (start, Duration::ZERO);
                sender.send(Ok(ask())).ok()?;
                while let Some(message) = far_end.recv().await {
                    if let Message::Ping(_) = message {
                        sender.send(Ok(Message::Pong(Bytes::new()))).ok()?;
                    }
                    match heard(&message, &mut parts) {
                        Some(ServerMsg::Content(_)) => return Some((start.elapsed(), latest)),
                        Some(ServerMsg::Pong(_)) => {
                            latest = latest.max(asked.elapsed());
                            asked = Instant::now();
                            sender.send(Ok(ask())).ok()?;
                        }
                        _ => {}
                    }
                }
                None
            });
            run(Box::pin(incoming.fuse()), near_end, visit).await;
            let done = client.await.unwrap();
            let (took, latest) = done.expect("the server has hung up");
            println!("{rate} bytes/s: the content took {took:.1?}, an answer up to {latest:.1?}");
            assert!(took > 2 * PONG_LIMIT, "{took:?} is no slow link");
        }
    }

    /// Regression guard: new content held up the snapshots until so many were waiting that the player
    /// was let go.
    #[tokio::test(start_paused = true)]
    async fn new_content_holds_up_nothing() {
        const FRAME: Duration = Duration::from_millis(33);
        const FRAMES: u32 = 1800;
        /// Half of the first content is through by then.
        const NEWER_AT: u32 = 500;
        let content = LiveContent::load("../data".as_ref()).unwrap();
        let mut newer = LiveContent::load("../data".as_ref()).unwrap();
        newer.version = 1;
        let (out, parcels) = Outgoing::new();
        let (near_end, mut far_end) = link(MBIT);
        tokio::spawn(write(near_end, parcels, PING_EVERY));

        let start = Instant::now();
        out.send_content(&content);
        let overflow = out.overflow.clone();
        // One message in every frame stands for the snapshots.
        tokio::spawn(async move {
            for frame in 0..FRAMES {
                sleep_until(start + FRAME * frame).await;
                if frame == NEWER_AT {
                    out.send_content(&newer);
                }
                out.send(&ServerMsg::Pong(frame));
            }
        });
        let (mut parts, mut begun, mut whole) = (ContentParts::default(), Vec::new(), 0);
        let (mut frame, mut latest) = (0, Duration::ZERO);
        while let Some(message) = far_end.recv().await {
            if let Message::Binary(bytes) = &message
                && let Ok(ServerMsg::Part(part)) = decode(bytes)
                && part.start == 0
            {
                begun.push(frame);
            }
            match heard(&message, &mut parts) {
                Some(ServerMsg::Content(_)) => whole += 1,
                Some(ServerMsg::Pong(heard)) => {
                    assert_eq!(heard, frame);
                    latest = latest.max(start.elapsed() - FRAME * frame);
                    frame += 1;
                }
                _ => {}
            }
        }
        assert_eq!(frame, FRAMES);
        assert!(latest < Duration::from_secs(2), "{latest:?}");
        // What was left of the first content did not go out, and what followed the second one did not
        // overtake its beginning.
        assert_eq!((begun, whole), (vec![0, NEWER_AT], 1));
        let too_many = timeout(Duration::ZERO, overflow.notified()).await;
        assert!(too_many.is_err(), "the queue was full");
    }

    #[tokio::test]
    async fn a_save_starts_when_the_one_before_it_is_finished() {
        let (_data, visit) = visit();
        let store = &visit.server.store;
        let profile = store.profile("owner").unwrap();
        let rules = visit.server.content.borrow().rules.clone();
        let (class, def) = rules.classes.first_key_value().unwrap();
        let mut character = newcomer(class.clone(), def);
        character.id = store.create(profile, &character).unwrap();

        let mut saves = Saves::new(store.clone());
        for heals in [5, 4, 3] {
            character.heals = heals;
            saves.push(character.clone(), None);
        }
        for (heals, waiting) in [(5, 2), (4, 1), (3, 0)] {
            assert_eq!((saves.is_empty(), saves.waiting.len()), (false, waiting));
            assert_eq!(saves.next().await.unwrap().heals, heals);
        }
        assert!(saves.is_empty());
        assert_eq!(store.load(profile, character.id).unwrap(), Some(character));
    }

    #[tokio::test]
    async fn nothing_is_written_after_a_failed_save() {
        let (_data, visit) = visit();
        let rules = visit.server.content.borrow().rules.clone();
        let (class, def) = rules.classes.first_key_value().unwrap();
        // Not in the database.
        let character = newcomer(class.clone(), def);
        let mut saves = Saves::new(visit.server.store.clone());
        saves.push(character.clone(), None);
        saves.push(character, None);
        assert!(matches!(saves.next().await, Err(SaveError::Missing)));
        assert!(saves.is_empty() && saves.waiting.is_empty());
    }

    /// Which of the messages say that the player is too fast.
    fn times_told(messages: &mut mpsc::Receiver<Parcel>) -> usize {
        let messages = std::iter::from_fn(|| messages.try_recv().ok());
        let too_fast = ServerMsg::Notice(Notice::TooFast);
        messages
            .filter(|parcel| {
                matches!(parcel, Parcel::Message(m) if decode(m).as_ref() == Ok(&too_fast))
            })
            .count()
    }

    #[tokio::test(start_paused = true)]
    async fn actions_that_are_too_fast_or_have_no_place_do_nothing() {
        let (_data, visit) = visit();
        let server = &*visit.server;
        let profile = server.store.profile("owner").unwrap();
        let (out, mut messages) = Outgoing::new();
        let mut session = Session::new(server, out);
        session.profile = Some(profile);
        let rules = server.content.borrow().rules.clone();
        let class = rules.classes.keys().next().unwrap();
        session.create(profile, class.clone()).await.unwrap();
        let id = server.store.list(profile).unwrap()[0].id;
        session.start(profile, id).await.unwrap();
        let action = ClientMsg::Inv {
            you: session.stay.as_ref().unwrap().id,
            action: InvAction::Discard(0),
        };

        // The disk is far behind.
        let places = session.actions.clone();
        let places = places.try_acquire_many_owned(ACTION_LIMIT as u32);
        for _ in 0..1000 {
            session.obey(action.clone()).await.unwrap();
        }
        assert_eq!(times_told(&mut messages), 1);
        sleep(TOLD_EVERY).await;
        session.obey(action.clone()).await.unwrap();
        assert_eq!(times_told(&mut messages), 1);
        drop(places);

        // What was refused did not count, so all of the reserve is there.
        sleep(TOLD_EVERY).await;
        for _ in 0..ACTION_RESERVE {
            session.obey(action.clone()).await.unwrap();
        }
        assert_eq!(times_told(&mut messages), 0);
        // The world has refused all of them, and there are places again.
        while session.actions.available_permits() < ACTION_LIMIT {
            std::thread::yield_now();
        }
        session.obey(action).await.unwrap();
        assert_eq!(times_told(&mut messages), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn nobody_who_clicks_is_too_fast() {
        let mut pace = Pace::new();
        let mut granted = |tries: u32| (0..tries).filter(|_| pace.allows_one()).count();
        assert_eq!(granted(100), 32);
        // From there on, ten a second.
        for _ in 0..50 {
            sleep(Duration::from_millis(100)).await;
            assert_eq!(granted(5), 1);
        }
        // Long rests do not add up.
        sleep(Duration::from_secs(3600)).await;
        assert_eq!(granted(100), 32);
    }

    /// Regression guard: a player whose killer was not in the content any more was shown its id.
    #[tokio::test]
    async fn the_report_of_a_death_does_not_depend_on_newer_content() {
        let (_data, visit) = visit();
        let server = &*visit.server;
        let profile = server.store.profile("owner").unwrap();
        let rules = server.content.borrow().rules.clone();
        let (class, def) = rules.classes.first_key_value().unwrap();
        let mut character = newcomer(class.clone(), def);
        character.id = server.store.create(profile, &character).unwrap();
        let mut newer = LiveContent::load("../data".as_ref()).unwrap();
        Arc::make_mut(&mut newer.rules).enemies.clear();
        server.content.send_replace(Arc::new(newer));

        let (out, mut messages) = Outgoing::new();
        let mut session = Session::new(server, out);
        session.profile = Some(profile);
        let death = Death {
            id: EntityId(1),
            character,
            killer: EnemyDefId("windup_mouse".to_owned()),
            rounds: 0,
        };
        let killer = "Заводная мышь".to_owned();
        let died = WorldEvent::Died { death, killer };
        session.react(Some(died)).await.unwrap();
        let Ok(Parcel::Message(first)) = messages.try_recv() else {
            panic!("there is no message");
        };
        let Ok(ServerMsg::Died(report)) = decode(&first) else {
            panic!("the first message must be the report");
        };
        assert_eq!(report.killer, "Заводная мышь");
    }
}
