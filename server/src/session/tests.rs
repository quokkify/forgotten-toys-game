use std::collections::BTreeMap;
use std::convert::Infallible;

use axum::body::Bytes;
use futures_util::{sink, stream};
use protocol::{PackHash, PackInfo, PackKind, PackPart, PackParts, encode};
use sim::character::CharacterSummary;
use sim::defs::{Bundle, EnemyDefId};
use sim::inventory::InvAction;
use sim::loot::BagId;
use sim::map::{Map, Portal};
use tempfile::{TempDir, tempdir};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use super::*;
use crate::outgoing::Parcel;
use crate::world_thread::{Queued, WorldHandle};
use crate::{Download, FIXED, LiveContent, PONG_LIMIT, read_bundle};

const PING_EVERY: Duration = Duration::from_secs(5);
/// For a thread of its own, which the paused clock of a test does not hurry.
const PATIENCE: Duration = Duration::from_secs(60);
const MBIT: u32 = 1_000_000 / 8;

fn visit() -> (TempDir, Visit) {
    visit_of(LiveContent::load(FIXED.as_ref()).unwrap())
}

fn visit_of(content: LiveContent) -> (TempDir, Visit) {
    let data = tempdir().unwrap();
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

/// Everything that is in `message`. The list of the packs comes once the last of them is there, and
/// until then `ask` is told to ask for them.
fn heard(
    message: &Message,
    download: &mut Download,
    mut ask: impl FnMut(ClientMsg),
) -> Option<ServerMsg> {
    let Message::Binary(bytes) = message else {
        return None;
    };
    match decode(bytes).unwrap() {
        ServerMsg::Packs(list) => {
            download.begin(list).into_iter().for_each(&mut ask);
            None
        }
        ServerMsg::Part(part) => {
            let (messages, whole) = download.add(part);
            messages.into_iter().for_each(ask);
            whole.map(|(list, _)| ServerMsg::Packs(list))
        }
        message => Some(message),
    }
}

/// With the real content and the real patience of the server.
#[tokio::test(start_paused = true)]
async fn a_client_with_a_slow_link_gets_the_content() {
    for rate in [MBIT / 2, MBIT / 5] {
        let (_data, visit) = visit();
        let (near_end, mut far_end) = link(rate);
        let (sender, answers) = unbounded_channel();
        sender.send(hello()).unwrap();
        let incoming = stream::unfold(answers, async |mut answers| {
            Some((answers.recv().await?, answers))
        });
        let client = tokio::spawn(async move {
            let say = |message| {
                let message = Message::Binary(encode(&message).into());
                // Nobody listens once the server has hung up, and then nothing more comes either.
                let _ = sender.send(Ok(message));
            };
            let (start, mut download) = (Instant::now(), Download::default());
            let (mut asked, mut latest) = (start, Duration::ZERO);
            say(ClientMsg::Ping(1));
            while let Some(message) = far_end.recv().await {
                if let Message::Ping(_) = message {
                    sender.send(Ok(Message::Pong(Bytes::new()))).ok()?;
                }
                match heard(&message, &mut download, say) {
                    Some(ServerMsg::Packs(_)) => return Some((start.elapsed(), latest)),
                    Some(ServerMsg::Pong(_)) => {
                        latest = latest.max(asked.elapsed());
                        asked = Instant::now();
                        say(ClientMsg::Ping(1));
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
    let content = Arc::new(LiveContent::load(FIXED.as_ref()).unwrap());
    let newer = other_numbers();
    let (out, parcels) = Outgoing::new();
    let (near_end, mut far_end) = link(MBIT);
    tokio::spawn(write(near_end, parcels, PING_EVERY));

    let start = Instant::now();
    // As if the client wanted all of it at once: then the most of it waits.
    let bring = |out: &Outgoing, content: &Arc<LiveContent>| {
        out.send_content(content);
        for (info, _) in &content.packs {
            assert!(out.bring(info.hash));
        }
    };
    bring(&out, &content);
    let overflow = out.overflow.clone();
    // One message in every frame stands for the snapshots.
    tokio::spawn(async move {
        for frame in 0..FRAMES {
            sleep_until(start + FRAME * frame).await;
            if frame == NEWER_AT {
                bring(&out, &newer);
            }
            out.send(&ServerMsg::Pong(frame));
        }
    });
    let (mut download, mut begun, mut whole) = (Download::default(), Vec::new(), 0);
    let (mut frame, mut latest) = (0, Duration::ZERO);
    while let Some(message) = far_end.recv().await {
        if let Message::Binary(bytes) = &message
            && let Ok(ServerMsg::Packs(_)) = decode(bytes)
        {
            begun.push(frame);
        }
        match heard(&message, &mut download, drop) {
            Some(ServerMsg::Packs(_)) => whole += 1,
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
    // What was left of the first content did not go out, and what followed the second list did not
    // overtake it.
    assert_eq!((begun, whole), (vec![0, NEWER_AT], 1));
    let too_many = timeout(Duration::ZERO, overflow.notified()).await;
    assert!(too_many.is_err(), "the queue was full");
}

/// A client of `visit` with a link of this `rate`: what it says, and what comes to it.
fn client_of(visit: Visit, rate: u32) -> (UnboundedSender<ClientMsg>, UnboundedReceiver<Message>) {
    let (sender, said) = unbounded_channel();
    let incoming = stream::unfold(said, async |mut said: UnboundedReceiver<ClientMsg>| {
        let message = Message::Binary(encode(&said.recv().await?).into());
        Some((Ok::<_, Infallible>(message), said))
    });
    let (near_end, far_end) = link(rate);
    tokio::spawn(run(Box::pin(incoming.fuse()), near_end, visit));
    (sender, far_end)
}

/// A client that has introduced itself and knows which packs there are. What it says of them is up to
/// the test.
struct Guest {
    _data: TempDir,
    server: Arc<Shared>,
    voice: UnboundedSender<ClientMsg>,
    far_end: UnboundedReceiver<Message>,
    /// The last that it was sent.
    list: Vec<PackInfo>,
}

impl Guest {
    async fn new() -> Self {
        Self::with_link(u32::MAX).await
    }

    async fn with_link(rate: u32) -> Self {
        Self::of(visit(), rate).await
    }

    async fn of((data, mut visit): (TempDir, Visit), rate: u32) -> Self {
        // It leaves the pings unanswered.
        let server = Arc::get_mut(&mut visit.server).unwrap();
        server.test.pong_limit = 2 * PATIENCE;
        let server = visit.server.clone();
        let (voice, far_end) = client_of(visit, rate);
        let mut guest = Self {
            _data: data,
            server,
            voice,
            far_end,
            list: Vec::new(),
        };
        guest.introduce().await;
        guest
    }

    async fn introduce(&mut self) {
        self.say(ClientMsg::Hello {
            version: PROTOCOL_VERSION,
            profile: "owner".to_owned(),
        });
        self.hear_list().await;
    }

    /// In town with its only character, at the door to `world`. It has confirmed the first packs and
    /// no others.
    async fn at_the_door(world: WorldKind) -> Self {
        let mut guest = Self::of(visit_at_the_door(world), u32::MAX).await;
        first_packs().iter().for_each(|kind| guest.has(kind));
        let id = guest.creates().await;
        guest.say(ClientMsg::Play { id });
        assert_eq!(guest.entered().await, WorldKind::Town);
        guest
    }

    /// Makes its first character.
    async fn creates(&mut self) -> CharacterId {
        assert_eq!(self.hear_characters().await, []);
        let class = ClassId("soldier".to_owned());
        self.say(ClientMsg::Create { class });
        self.hear_characters().await[0].id
    }

    /// The link is lost, and the player comes again once the server has noticed that.
    async fn comes_again(&mut self) {
        let visit = Shared::visit(self.server.clone());
        let (voice, far_end) = client_of(visit, u32::MAX);
        self.voice = voice;
        let mut lost = std::mem::replace(&mut self.far_end, far_end);
        let over = async { while lost.recv().await.is_some() {} };
        let over = timeout(PATIENCE, over).await;
        over.expect("the lost connection goes on");
        self.introduce().await;
    }

    fn say(&self, message: ClientMsg) {
        self.voice.send(message).unwrap();
    }

    /// `None` once the connection is over.
    async fn next(&mut self) -> Option<ServerMsg> {
        loop {
            let message = timeout(PATIENCE, self.far_end.recv()).await;
            match message.expect("the server says nothing")? {
                Message::Binary(bytes) => return Some(decode(&bytes).unwrap()),
                Message::Ping(_) => {}
                other => panic!("{other:?}"),
            }
        }
    }

    /// The next message that is not from the world around its character, nor about a save.
    async fn news(&mut self) -> Option<ServerMsg> {
        loop {
            match self.next().await {
                Some(ServerMsg::Snapshot(_) | ServerMsg::Loot(_) | ServerMsg::Character(_)) => {}
                news => return news,
            }
        }
    }

    /// The next news must be a world.
    async fn entered(&mut self) -> WorldKind {
        match self.news().await {
            Some(ServerMsg::Enter { world, .. }) => world,
            other => panic!("{other:?} instead of a world"),
        }
    }

    /// The next news must be that the server waits for the map of `world`.
    async fn hear_awaited(&mut self, world: WorldKind) {
        let map = world.map().to_owned();
        assert_eq!(self.news().await, Some(ServerMsg::Awaited { map }));
    }

    /// The next news must be a list of packs.
    async fn hear_list(&mut self) {
        match self.news().await {
            Some(ServerMsg::Packs(list)) => self.list = list,
            other => panic!("{other:?} instead of the list"),
        }
    }

    /// The next message must be the characters.
    async fn hear_characters(&mut self) -> Vec<CharacterSummary> {
        match self.next().await {
            Some(ServerMsg::Welcome { characters }) => characters,
            other => panic!("{other:?} instead of the characters"),
        }
    }

    /// The server has read everything, and has nothing to say to it.
    async fn hear_nothing(&mut self) {
        // Messages overtake packs, so only the second answer shows that there is none on its way.
        for number in [1, 2] {
            self.say(ClientMsg::Ping(number));
            assert_eq!(self.next().await, Some(ServerMsg::Pong(number)));
        }
    }

    async fn hear_refusal_and_end(mut self) {
        let malformed = ServerMsg::Refused(Refusal::Malformed);
        assert_eq!(self.next().await, Some(malformed));
        drop(self.voice);
        let after = timeout(PATIENCE, self.far_end.recv()).await;
        let after = after.expect("the connection goes on");
        assert!(after.is_none(), "{after:?}");
    }

    fn hash(&self, kind: &PackKind) -> PackHash {
        let info = self.list.iter().find(|info| info.kind == *kind);
        info.unwrap().hash
    }

    fn has(&self, kind: &PackKind) {
        self.say(ClientMsg::Have(self.hash(kind)));
    }

    /// The content is edited. Returns the packs that are not what they were.
    async fn gets(&mut self, content: Arc<LiveContent>) -> Vec<PackKind> {
        let old = self.list.clone();
        self.server.content.send_replace(content);
        self.hear_list().await;
        let changed = self.list.iter().filter(|info| !old.contains(info));
        changed.map(|info| info.kind.clone()).collect()
    }

    /// Other numbers, and the same pictures and maps.
    async fn gets_new_numbers(&mut self) {
        assert_eq!(self.gets(other_numbers()).await, [PackKind::Numbers]);
    }
}

fn map_of(world: &str) -> PackKind {
    PackKind::Map(world.to_owned())
}

/// What nobody can do without.
fn first_packs() -> [PackKind; 3] {
    [PackKind::Numbers, PackKind::Common, map_of("town")]
}

fn other_numbers() -> Arc<LiveContent> {
    edited(|bundle| bundle.content.rules.arena.countdown *= 2.0)
}

/// Newer than the content that a test begins with.
fn edited(edit: impl FnOnce(&mut Bundle)) -> Arc<LiveContent> {
    let mut bundle = read_bundle(FIXED.as_ref()).unwrap();
    edit(&mut bundle);
    let mut content = LiveContent::new(bundle).unwrap();
    content.version = 1;
    Arc::new(content)
}

#[tokio::test]
async fn the_list_comes_first_and_no_characters() {
    // It has heard the list already, or there would be no guest.
    let mut guest = Guest::new().await;
    let more = timeout(Duration::from_millis(200), guest.next()).await;
    assert!(more.is_err(), "{more:?}");
}

#[tokio::test]
async fn the_characters_come_after_the_first_packs() {
    for last in first_packs() {
        let mut guest = Guest::new().await;
        for info in guest.list.iter().filter(|info| info.kind != last) {
            guest.say(ClientMsg::Have(info.hash));
        }
        guest.hear_nothing().await;
        guest.has(&last);
        assert_eq!(guest.hear_characters().await, [], "{last:?}");
        // Once is enough.
        guest.has(&last);
        guest.hear_nothing().await;
    }
}

/// It can take minutes to get the packs, and the characters may be played on another connection
/// meanwhile.
#[tokio::test]
async fn the_characters_are_those_of_the_moment_they_are_shown() {
    let mut guest = Guest::new().await;
    let store = &guest.server.store;
    let rules = guest.server.content.borrow().rules.clone();
    let (class, def) = rules.classes.first_key_value().unwrap();
    let profile = store.profile("owner").unwrap();
    let id = store.create(profile, &newcomer(class.clone(), def));
    first_packs().iter().for_each(|kind| guest.has(kind));
    let characters = guest.hear_characters().await;
    assert_eq!(characters.len(), 1);
    assert_eq!(characters[0].id, id.unwrap());
}

#[tokio::test]
async fn a_pack_comes_in_parts_when_it_is_wanted() {
    let mut guest = Guest::new().await;
    // Nothing of them comes before that.
    guest.hear_nothing().await;

    // Any of them in any order, one after another.
    let wanted: Vec<_> = guest.list.iter().rev().cloned().collect();
    let mut parts = PackParts::default();
    for info in wanted {
        guest.say(ClientMsg::Want(info.hash));
        let (hash, packed) = loop {
            let Some(ServerMsg::Part(part)) = guest.next().await else {
                panic!("{:?} is not whole", info.kind);
            };
            if let Some(pack) = parts.add(part).unwrap() {
                break pack;
            }
        };
        assert_eq!((hash, packed.len()), (info.hash, info.bytes as usize));
    }
    guest.hear_nothing().await;
}

#[tokio::test]
async fn an_unknown_pack_is_refused() {
    let guest = Guest::new().await;
    guest.say(ClientMsg::Want(PackHash([7; 32])));
    guest.hear_refusal_and_end().await;
}

#[tokio::test]
async fn nobody_plays_before_the_first_packs() {
    let class = ClassId("soldier".to_owned());
    for message in [ClientMsg::Play { id: 1 }, ClientMsg::Create { class }] {
        let guest = Guest::new().await;
        guest.say(message);
        guest.hear_refusal_and_end().await;
    }
}

/// The client asks for one pack after another, but what it cannot do without does not wait for the
/// rest.
#[tokio::test(start_paused = true)]
async fn an_urgent_pack_goes_before_one_of_the_background() {
    let mut guest = Guest::with_link(8 * MBIT).await;
    let [attic, town] = ["attic", "town"].map(|map| guest.hash(&map_of(map)));
    guest.say(ClientMsg::Want(attic));
    let Some(ServerMsg::Part(first)) = guest.next().await else {
        panic!("the pack does not come");
    };
    guest.say(ClientMsg::Want(town));
    let mut arrived = Arrived::default();
    arrived.add(first);
    while ![attic, town].iter().all(|pack| arrived.is_whole(*pack)) {
        let Some(ServerMsg::Part(part)) = guest.next().await else {
            panic!("not both of them are whole");
        };
        arrived.add(part);
    }
    assert_eq!(arrived.order, [attic, town, attic]);
}

#[tokio::test]
async fn new_content_asks_for_the_packs_again() {
    let mut guest = Guest::new().await;
    let [numbers, common, town] = first_packs();
    let old = guest.hash(&numbers);
    for kind in [&numbers, &common] {
        guest.has(kind);
    }
    // What the server reads only after the new list would count for that one.
    guest.hear_nothing().await;
    guest.gets_new_numbers().await;
    guest.has(&town);
    guest.say(ClientMsg::Have(old));
    guest.hear_nothing().await;
    guest.has(&numbers);
    // This pack is the same as before, but the client has not said so since.
    guest.hear_nothing().await;
    guest.has(&common);
    assert_eq!(guest.hear_characters().await, []);
}

/// New content can cross with the question for a pack, and then it is nobody's fault.
#[tokio::test]
async fn a_want_for_a_pack_of_an_older_list_is_ignored() {
    let mut guest = Guest::new().await;
    let old = guest.hash(&PackKind::Numbers);
    guest.gets_new_numbers().await;
    guest.say(ClientMsg::Want(old));
    guest.hear_nothing().await;
    guest.say(ClientMsg::Want(PackHash([7; 32])));
    guest.hear_refusal_and_end().await;
}

/// Every list of characters, not only the first.
#[tokio::test]
async fn whoever_goes_back_to_the_list_waits_for_new_content_too() {
    let mut guest = Guest::new().await;
    first_packs().iter().for_each(|kind| guest.has(kind));
    assert_eq!(guest.hear_characters().await, []);
    guest.gets_new_numbers().await;
    guest.say(ClientMsg::ToMenu);
    guest.hear_nothing().await;
    first_packs().iter().for_each(|kind| guest.has(kind));
    assert_eq!(guest.hear_characters().await, []);
}

/// They would take the player out of the world.
#[tokio::test]
async fn whoever_plays_is_shown_no_characters_that_have_waited() {
    let mut guest = Guest::new().await;
    first_packs().iter().for_each(|kind| guest.has(kind));
    let id = guest.creates().await;
    guest.gets_new_numbers().await;
    guest.say(ClientMsg::ToMenu);
    guest.hear_nothing().await;

    // The way to town begins at the list, and has to wait for its map like every other.
    guest.say(ClientMsg::Play { id });
    guest.hear_awaited(WorldKind::Town).await;
    guest.hear_nothing().await;
    first_packs().iter().for_each(|kind| guest.has(kind));
    assert_eq!(guest.entered().await, WorldKind::Town);
    guest.say(ClientMsg::Ping(3));
    assert_eq!(guest.news().await, Some(ServerMsg::Pong(3)));
}

/// What a client knows nothing of must not hurt its player.
#[tokio::test]
async fn a_character_waits_between_worlds_for_the_map() {
    let mut guest = Guest::at_the_door(WorldKind::Arena).await;
    guest.say(ClientMsg::EnterPortal);
    guest.hear_awaited(WorldKind::Arena).await;
    // It is told once, whatever else it has, and no world has anything to tell.
    guest.has(&map_of("attic"));
    guest.hear_nothing().await;
    guest.has(&map_of("arena"));
    assert_eq!(guest.entered().await, WorldKind::Arena);
}

#[tokio::test]
async fn whoever_has_the_map_does_not_wait() {
    let mut guest = Guest::at_the_door(WorldKind::Arena).await;
    guest.has(&map_of("arena"));
    guest.say(ClientMsg::EnterPortal);
    assert_eq!(guest.entered().await, WorldKind::Arena);
}

#[tokio::test]
async fn the_wait_ends_in_town_when_the_link_is_lost() {
    let mut guest = Guest::at_the_door(WorldKind::Arena).await;
    let server = guest.server.clone();
    let profile = server.store.profile("owner").unwrap();
    let id = server.store.list(profile).unwrap()[0].id;
    let saved = || server.store.load(profile, id).unwrap().unwrap();
    let character = saved();
    // A save will undo this.
    let heals = character.heals + 50;
    let spoilt = Character {
        heals,
        ..character.clone()
    };
    server.store.save(&spoilt).unwrap();
    guest.say(ClientMsg::EnterPortal);
    guest.hear_awaited(WorldKind::Arena).await;
    guest.comes_again().await;
    assert_eq!(saved(), character);

    first_packs().iter().for_each(|kind| guest.has(kind));
    assert_eq!(guest.hear_characters().await.len(), 1);
    guest.say(ClientMsg::Play { id });
    assert_eq!(guest.entered().await, WorldKind::Town);
}

#[tokio::test]
async fn whoever_turns_back_from_an_awaited_map_is_not_lost() {
    for message in [ClientMsg::Escape, ClientMsg::Hidden, ClientMsg::ToMenu] {
        let mut guest = Guest::at_the_door(WorldKind::Arena).await;
        guest.say(ClientMsg::EnterPortal);
        guest.hear_awaited(WorldKind::Arena).await;
        let goes_home = message != ClientMsg::ToMenu;
        guest.say(message);
        if !goes_home {
            let characters = guest.hear_characters().await;
            assert_eq!(characters.len(), 1);
            let id = characters[0].id;
            guest.say(ClientMsg::Play { id });
        }
        assert_eq!(guest.entered().await, WorldKind::Town);
        // That was the end of the wait, so another one is told of again.
        guest.say(ClientMsg::EnterPortal);
        guest.hear_awaited(WorldKind::Arena).await;
    }
}

#[tokio::test]
async fn the_wait_goes_on_for_the_map_of_new_content() {
    let mut guest = Guest::at_the_door(WorldKind::Arena).await;
    let arena = map_of("arena");
    let old = guest.hash(&arena);
    guest.say(ClientMsg::EnterPortal);
    guest.hear_awaited(WorldKind::Arena).await;
    let newer = edited(|bundle| bundle.maps.get_mut("arena").unwrap().spawn.x += 1.0);
    let changed = guest.gets(newer).await;
    assert_eq!(changed, std::slice::from_ref(&arena));
    guest.hear_awaited(WorldKind::Arena).await;
    first_packs().iter().for_each(|kind| guest.has(kind));
    guest.say(ClientMsg::Have(old));
    guest.hear_nothing().await;
    guest.has(&arena);
    assert_eq!(guest.entered().await, WorldKind::Arena);
}

/// The way home is no exception: the town may be another one by now.
#[tokio::test]
async fn whoever_flees_waits_for_the_map_too() {
    // Made before all else: whoever stands still in the arena for some seconds is sent home.
    let newer = other_numbers();
    let mut guest = Guest::at_the_door(WorldKind::Arena).await;
    guest.has(&map_of("arena"));
    guest.say(ClientMsg::EnterPortal);
    assert_eq!(guest.entered().await, WorldKind::Arena);
    assert_eq!(guest.gets(newer).await, [PackKind::Numbers]);
    guest.say(ClientMsg::Escape);
    guest.hear_awaited(WorldKind::Town).await;
    guest.hear_nothing().await;
    first_packs().iter().for_each(|kind| guest.has(kind));
    assert_eq!(guest.entered().await, WorldKind::Town);
}

/// Or a client could make what waits for it as long as it likes.
#[tokio::test(start_paused = true)]
async fn a_pack_that_is_on_its_way_already_does_not_come_twice() {
    let content = Arc::new(LiveContent::load(FIXED.as_ref()).unwrap());
    let (out, parcels) = Outgoing::new();
    let (near_end, mut far_end) = link(MBIT);
    out.send_content(&content);
    let send = |(info, _): &(PackInfo, Vec<Bytes>)| assert!(out.bring(info.hash));
    let mut begun = async || {
        let mut begun = Vec::new();
        let hears = async {
            while let Some(message) = far_end.recv().await {
                if let Message::Binary(bytes) = message
                    && let Ok(ServerMsg::Part(part)) = decode(&bytes)
                    && part.start == 0
                {
                    begun.push(part.pack);
                }
            }
        };
        let over = timeout(2 * PATIENCE, hears).await;
        assert!(over.is_err(), "the connection is over");
        begun
    };
    for _ in 0..3 {
        content.packs[..2].iter().for_each(send);
    }
    tokio::spawn(write(near_end, parcels, PING_EVERY));
    let first = content.packs[..2].iter().map(|(info, _)| info.hash);
    assert_eq!(begun().await, Vec::from_iter(first));
    // It is there by now, and may be wanted again.
    send(&content.packs[0]);
    assert_eq!(begun().await, [content.packs[0].0.hash]);
}

/// What has come of some packs, whatever came between their parts.
#[derive(Default)]
struct Arrived {
    /// A pack is in here once for every time that it has begun or gone on.
    order: Vec<PackHash>,
    packs: BTreeMap<PackHash, Vec<u8>>,
}

impl Arrived {
    fn add(&mut self, part: PackPart) {
        if self.order.last() != Some(&part.pack) {
            self.order.push(part.pack);
        }
        let bytes = self.packs.entry(part.pack).or_default();
        assert_eq!(bytes.len(), part.start as usize, "a part is missing");
        bytes.extend(part.bytes);
    }

    /// Until nothing more comes. The clock has to be one that stands while there is anything to do.
    /// Returns the packs that have come.
    async fn hear(&mut self, far_end: &mut UnboundedReceiver<Message>) -> Vec<PackHash> {
        self.order.clear();
        while let Ok(message) = timeout(PING_EVERY / 2, far_end.recv()).await {
            if let Message::Binary(bytes) = message.expect("the connection is over")
                && let Ok(ServerMsg::Part(part)) = decode(&bytes)
            {
                self.add(part);
            }
        }
        self.order.clone()
    }

    fn is_whole(&self, pack: PackHash) -> bool {
        let bytes = self.packs.get(&pack);
        bytes.is_some_and(|bytes| PackHash::of(bytes) == pack)
    }
}

#[tokio::test(start_paused = true)]
async fn what_waits_in_the_background_goes_on_from_where_it_has_stopped() {
    let content = Arc::new(LiveContent::load(FIXED.as_ref()).unwrap());
    let (out, parcels) = Outgoing::new();
    let (near_end, mut far_end) = link(MBIT);
    tokio::spawn(write(near_end, parcels, PING_EVERY));
    out.send_content(&content);
    let send = |map: &str| {
        let hash = content.pack(&map_of(map)).unwrap().hash;
        assert!(out.bring(hash));
        hash
    };
    let attic = send("attic");
    sleep(Duration::from_secs(1)).await;
    out.allow_background(false);
    let mut arrived = Arrived::default();
    assert_eq!(arrived.hear(&mut far_end).await, [attic]);
    assert!(!arrived.is_whole(attic));

    // What is urgent comes all the same, and a pack that waits already may become so.
    let arena = send("arena");
    assert_eq!(arrived.hear(&mut far_end).await, []);
    let town = send("town");
    assert_eq!(arrived.hear(&mut far_end).await, [town]);
    out.head_for(Some(WorldKind::Arena));
    assert_eq!(arrived.hear(&mut far_end).await, [arena]);

    out.allow_background(true);
    assert_eq!(arrived.hear(&mut far_end).await, [attic]);
    for pack in [town, arena, attic] {
        assert!(arrived.is_whole(pack));
    }
}

/// A player in the arena, with the worlds of `visit_still_worlds` and a link of its own.
struct Fighter<'a> {
    session: Session<'a>,
    character: Character,
    /// From the arena.
    events: UnboundedSender<WorldEvent>,
    far_end: UnboundedReceiver<Message>,
}

impl<'a> Fighter<'a> {
    /// Has wanted the pack `wanted` in town, and has gone to the arena a second later.
    async fn new(
        server: &'a Shared,
        [town, arena, _attic]: &mut [UnboundedReceiver<Queued>; 3],
        wanted: PackHash,
    ) -> Self {
        let (out, parcels) = Outgoing::new();
        let (near_end, far_end) = link(MBIT);
        tokio::spawn(write(near_end, parcels, PING_EVERY));
        let (mut session, character, events) = in_town_with(server, out, town).await;
        session.obey(ClientMsg::Want(wanted)).await.unwrap();
        sleep(Duration::from_secs(1)).await;
        session.stay.as_mut().unwrap().wants_portal = true;
        let _ = events.send(WorldEvent::Left {
            character: character.clone(),
            to: WorldKind::Arena,
        });
        let mut incoming = stream::pending::<Result<Message, Infallible>>();
        let joined = tokio::select! {
            end = session.play(&mut incoming) => panic!("the connection is over: {end:?}"),
            joined = arena.recv() => joined,
        };
        let Some((Command::Join { link, .. }, _)) = joined else {
            panic!("nobody has come to the arena");
        };
        Self {
            session,
            character,
            events: link.events,
            far_end,
        }
    }

    /// Leaves the arena, and the connection goes on for a moment.
    async fn leaves(&mut self, message: ClientMsg) {
        let character = self.character.clone();
        let to = WorldKind::Town;
        let _ = self.events.send(WorldEvent::Left { character, to });
        self.session.obey(message).await.unwrap();
    }
}

/// Its parts would hold up the snapshots of a fight. At the list of characters there is none.
#[tokio::test(start_paused = true)]
async fn outside_the_town_the_background_stands_still() {
    for way in [ClientMsg::Escape, ClientMsg::ToMenu] {
        let (_data, visit, mut worlds) = visit_still_worlds();
        let attic = visit
            .server
            .content
            .borrow()
            .pack(&map_of("attic"))
            .cloned();
        let attic = attic.unwrap().hash;
        let mut player = Fighter::new(&visit.server, &mut worlds, attic).await;
        let mut arrived = Arrived::default();
        // What was on its way already.
        assert_eq!(arrived.hear(&mut player.far_end).await, [attic]);
        assert!(!arrived.is_whole(attic));
        assert_eq!(arrived.hear(&mut player.far_end).await, []);

        player.leaves(way).await;
        assert_eq!(arrived.hear(&mut player.far_end).await, [attic]);
        assert!(arrived.is_whole(attic));
    }
}

/// Nor is there one between two worlds. A client that asks for one pack after another may come to the
/// awaited one only after others.
#[tokio::test(start_paused = true)]
async fn the_background_goes_on_while_a_map_is_awaited() {
    let (_data, visit, mut worlds) = visit_still_worlds();
    let newer = other_numbers();
    let [attic, arena] = ["attic", "arena"].map(|map| newer.pack(&map_of(map)).unwrap().hash);
    let mut player = Fighter::new(&visit.server, &mut worlds, arena).await;
    player.session.out.send_content(&newer);
    player.session.obey(ClientMsg::Want(attic)).await.unwrap();
    let mut arrived = Arrived::default();
    assert!(!arrived.hear(&mut player.far_end).await.contains(&attic));
    // The town is not confirmed since the new list.
    player.leaves(ClientMsg::Escape).await;
    assert!(player.session.stay.as_ref().unwrap().leaving.is_some());
    assert_eq!(arrived.hear(&mut player.far_end).await, [attic]);
    assert!(arrived.is_whole(attic));
}

/// New content has to reach whoever fights too, as far as the fight needs it.
#[tokio::test(start_paused = true)]
async fn what_a_player_cannot_go_on_without_is_urgent() {
    let (_data, visit, mut worlds) = visit_still_worlds();
    let newer = other_numbers();
    let hash = |kind: &PackKind| newer.pack(kind).unwrap().hash;
    let attic = hash(&map_of("attic"));
    let mut player = Fighter::new(&visit.server, &mut worlds, attic).await;
    player.session.out.send_content(&newer);
    for (info, _) in &newer.packs {
        let want = ClientMsg::Want(info.hash);
        player.session.obey(want).await.unwrap();
    }
    let [numbers, common, town] = first_packs();
    let urgent = [numbers, common, map_of("arena"), town].map(|kind| hash(&kind));
    let mut arrived = Arrived::default();
    let order = arrived.hear(&mut player.far_end).await;
    // Behind what was on its way already.
    assert_eq!(order.split_first(), Some((&attic, &urgent[..])));
    assert!(urgent.iter().all(|pack| arrived.is_whole(*pack)));
}

/// Regression guard: whether a pack was urgent was decided once, when the client asked for it.
#[tokio::test(start_paused = true)]
async fn the_map_is_not_urgent_any_more_once_the_player_has_turned_back() {
    for has_arena in [false, true] {
        let (_data, visit, [mut town, mut in_arena, _in_attic]) = visit_still_worlds();
        let (out, parcels) = Outgoing::new();
        let (near_end, mut far_end) = link(MBIT);
        tokio::spawn(write(near_end, parcels, PING_EVERY));
        let (mut session, character, _events) = in_town_with(&visit.server, out, &mut town).await;
        let newer = other_numbers();
        visit.server.content.send_replace(newer.clone());
        session.out.send_content(&newer);
        let hash = |kind: &PackKind| newer.pack(kind).unwrap().hash;
        let [arena, attic] = ["arena", "attic"].map(|map| hash(&map_of(map)));
        for kind in first_packs() {
            session.obey(ClientMsg::Have(hash(&kind))).await.unwrap();
        }
        if has_arena {
            session.obey(ClientMsg::Have(arena)).await.unwrap();
        }
        let goes_to = async |session: &mut Session, to| {
            session.stay.as_mut().unwrap().wants_portal = true;
            let character = character.clone();
            let left = WorldEvent::Left { character, to };
            session.react(Some(left)).await.unwrap();
            session.finish_saves().await.unwrap();
            session.move_on();
        };

        goes_to(&mut session, WorldKind::Attic).await;
        session.obey(ClientMsg::Want(attic)).await.unwrap();
        sleep(Duration::from_secs(1)).await;
        session.obey(ClientMsg::Escape).await.unwrap();
        session.move_on();
        let back = town.try_recv();
        assert!(matches!(back, Ok((Command::Join { .. }, _))));

        goes_to(&mut session, WorldKind::Arena).await;
        let fights = matches!(in_arena.try_recv(), Ok((Command::Join { .. }, _)));
        assert_eq!(fights, has_arena);
        let mut arrived = Arrived::default();
        if has_arena {
            // Only what was on its way already.
            assert_eq!(arrived.hear(&mut far_end).await, [attic]);
            assert!(!arrived.is_whole(attic));
        } else {
            session.obey(ClientMsg::Want(arena)).await.unwrap();
            assert_eq!(arrived.hear(&mut far_end).await, [attic, arena, attic]);
            assert!(arrived.is_whole(arena) && arrived.is_whole(attic));
        }
    }
}

/// A client may ask again while the last part is on its way, and then a second copy begins.
#[tokio::test(start_paused = true)]
async fn what_the_client_has_does_not_come_any_further() {
    let (_data, visit, [mut town, ..]) = visit_still_worlds();
    let (out, parcels) = Outgoing::new();
    let (near_end, mut far_end) = link(MBIT);
    tokio::spawn(write(near_end, parcels, PING_EVERY));
    let (mut session, ..) = in_town_with(&visit.server, out, &mut town).await;
    let content = visit.server.content.borrow().clone();
    let hash = |map| content.pack(&map_of(map)).unwrap().hash;
    let [attic, arena] = ["attic", "arena"].map(hash);
    session.obey(ClientMsg::Want(attic)).await.unwrap();
    let mut first = Arrived::default();
    assert_eq!(first.hear(&mut far_end).await, [attic]);
    assert!(first.is_whole(attic));

    for pack in [attic, arena] {
        session.obey(ClientMsg::Want(pack)).await.unwrap();
    }
    sleep(Duration::from_secs(1)).await;
    session.obey(ClientMsg::Have(attic)).await.unwrap();
    let mut second = Arrived::default();
    assert_eq!(second.hear(&mut far_end).await, [attic, arena]);
    assert!(!second.is_whole(attic) && second.is_whole(arena));
}

/// The client has the map of the content before that one.
#[tokio::test]
async fn nobody_goes_by_a_list_that_is_out_of_date() {
    let (_data, visit, [mut town, mut arena, _attic]) = visit_still_worlds();
    let (out, mut parcels) = Outgoing::new();
    let (mut session, character, _events) = in_town_with(&visit.server, out, &mut town).await;
    session.stay.as_mut().unwrap().wants_portal = true;
    let to = WorldKind::Arena;
    let left = WorldEvent::Left { character, to };
    session.react(Some(left)).await.unwrap();
    session.finish_saves().await.unwrap();
    while parcels.try_recv().is_ok() {}
    // The session has yet to hear of it.
    visit.server.content.send_replace(other_numbers());
    session.move_on();
    assert!(arena.try_recv().is_err(), "the map is an old one");
    let told: Vec<_> = std::iter::from_fn(|| parcels.try_recv().ok()).collect();
    let map = to.map().to_owned();
    let awaited = encode(&ServerMsg::Awaited { map });
    assert!(
        matches!(&told[..], [.., Parcel::List(_), Parcel::Message(last)] if *last == awaited),
        "{told:?}"
    );
}

/// Regression guard: after new content, the map alone let the character in, and the client showed a
/// world without its numbers or its pictures.
#[tokio::test]
async fn a_world_needs_more_than_its_map() {
    let newer = other_numbers();
    let needed = [PackKind::Numbers, PackKind::Common, map_of("arena")];
    for last in &needed {
        let (_data, visit, [mut town, mut arena, _attic]) = visit_still_worlds();
        let (mut session, character, _events) = in_town(&visit.server, &mut town).await;
        visit.server.content.send_replace(newer.clone());
        session.stay.as_mut().unwrap().wants_portal = true;
        let to = WorldKind::Arena;
        let left = WorldEvent::Left { character, to };
        session.react(Some(left)).await.unwrap();
        session.finish_saves().await.unwrap();
        session.move_on();
        let others = needed.iter().filter(|kind| *kind != last);
        for kind in others.chain([last]) {
            assert!(arena.try_recv().is_err(), "{last:?} is not there");
            let hash = newer.pack(kind).unwrap().hash;
            session.obey(ClientMsg::Have(hash)).await.unwrap();
            session.move_on();
        }
        assert!(matches!(arena.try_recv(), Ok((Command::Join { .. }, _))));
    }
}

/// A world tells its guests of new content before the sessions know of it, and the client answers at
/// once.
#[tokio::test]
async fn a_list_that_a_world_has_told_of_counts_at_once() {
    let (_data, visit) = visit();
    let server = &*visit.server;
    let (out, mut parcels) = Outgoing::new();
    let mut session = Session::new(server, out);
    let hello = ClientMsg::Hello {
        version: PROTOCOL_VERSION,
        profile: "owner".to_owned(),
    };
    session.obey(hello).await.unwrap();
    let newer = other_numbers();
    session.out.send_content(&newer);
    for _ in 0..2 {
        let list = parcels.try_recv();
        assert!(matches!(list, Ok(Parcel::List(_))), "{list:?}");
    }

    let first = first_packs().map(|kind| newer.pack(&kind).unwrap().hash);
    session.obey(ClientMsg::Want(first[0])).await.unwrap();
    let pack = parcels.try_recv();
    assert!(
        matches!(pack, Ok(Parcel::Pack { hash, .. }) if hash == first[0]),
        "{pack:?}"
    );
    for hash in first {
        assert!(parcels.try_recv().is_err());
        session.obey(ClientMsg::Have(hash)).await.unwrap();
        let confirmed = parcels.try_recv();
        assert!(
            matches!(confirmed, Ok(Parcel::Confirmed(pack)) if pack == hash),
            "{confirmed:?}"
        );
    }
    assert!(matches!(parcels.try_recv(), Ok(Parcel::Message(_))));

    // When the session hears of it too, the client does not have to say all of that again.
    server.content.send_replace(newer.clone());
    session.out.send_content(&newer);
    session.obey(ClientMsg::ToMenu).await.unwrap();
    assert!(matches!(parcels.try_recv(), Ok(Parcel::Message(_))));
    assert!(parcels.try_recv().is_err());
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
        saves.push(character.clone(), None, None);
    }
    for (heals, waiting) in [(5, 2), (4, 1), (3, 0)] {
        assert_eq!((saves.is_empty(), saves.waiting.len()), (false, waiting));
        let (saved, _) = saves.next().await.unwrap();
        assert_eq!(saved.heals, heals);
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
    saves.push(character.clone(), None, None);
    saves.push(character, None, None);
    assert!(matches!(saves.next().await, Err(SaveError::Missing)));
    assert!(saves.is_empty() && saves.waiting.is_empty());
}

/// The town, the arena and the attic do nothing here: what they are told can be read.
fn visit_still_worlds() -> (TempDir, Visit, [UnboundedReceiver<Queued>; 3]) {
    let (data, mut visit) = visit();
    let (town, in_town) = WorldHandle::still();
    let (arena, in_arena) = WorldHandle::still();
    let (attic, in_attic) = WorldHandle::still();
    Arc::get_mut(&mut visit.server).unwrap().worlds = [town, arena, attic];
    (data, visit, [in_town, in_arena, in_attic])
}

/// As if the client had confirmed every pack of the content.
fn confirm_everything(server: &Shared, out: &Outgoing) {
    let content = server.content.borrow();
    out.send_content(&content);
    content
        .packs
        .iter()
        .for_each(|(info, _)| out.confirm(info.hash));
}

/// A session whose player has just come to town, and how the town tells it of the character.
async fn in_town<'a>(
    server: &'a Shared,
    town: &mut UnboundedReceiver<Queued>,
) -> (Session<'a>, Character, UnboundedSender<WorldEvent>) {
    in_town_with(server, Outgoing::new().0, town).await
}

async fn in_town_with<'a>(
    server: &'a Shared,
    out: Outgoing,
    town: &mut UnboundedReceiver<Queued>,
) -> (Session<'a>, Character, UnboundedSender<WorldEvent>) {
    let profile = server.store.profile("owner").unwrap();
    confirm_everything(server, &out);
    let mut session = Session::new(server, out);
    session.profile = Some(profile);
    let rules = server.content.borrow().rules.clone();
    let class = rules.classes.keys().next().unwrap();
    session.create(profile, class.clone()).await.unwrap();
    let id = server.store.list(profile).unwrap()[0].id;
    session.start(profile, id).await.unwrap();
    let Ok((
        Command::Join {
            character, link, ..
        },
        _,
    )) = town.try_recv()
    else {
        panic!("nobody has come to town");
    };
    (session, *character, link.events)
}

fn dropped(character: &Character, bag: u32, uid: u64) -> WorldEvent {
    WorldEvent::Changed {
        character: character.clone(),
        place: None,
        dropped: Some((BagId(bag), uid)),
    }
}

/// What the world was told to settle since the last time.
fn settled(world: &mut UnboundedReceiver<Queued>) -> Vec<(u32, u64)> {
    let commands = std::iter::from_fn(|| world.try_recv().ok());
    let settled = commands.filter_map(|(command, _)| match command {
        Command::Settled(bag, uid) => Some((bag.0, uid)),
        _ => None,
    });
    settled.collect()
}

#[tokio::test]
async fn each_write_settles_what_was_dropped_with_it() {
    let (_data, visit, [mut town, _arena, _attic]) = visit_still_worlds();
    let (mut session, character, _events) = in_town(&visit.server, &mut town).await;
    let taken_back = WorldEvent::Changed {
        character: character.clone(),
        place: None,
        dropped: None,
    };
    for event in [
        dropped(&character, 0, 110),
        dropped(&character, 0, 111),
        taken_back,
        dropped(&character, 1, 110),
    ] {
        session.react(Some(event)).await.unwrap();
    }
    for expected in [vec![(0, 110)], vec![(0, 111)], vec![], vec![(1, 110)]] {
        assert_eq!(settled(&mut town), [], "the disk is not that far");
        let saved = session.saves.next().await;
        session.confirm(saved).unwrap();
        assert_eq!(settled(&mut town), expected);
    }
    assert!(session.saves.is_empty());
}

/// Bags are counted in each world, so the same number means another bag elsewhere.
#[tokio::test]
async fn a_drop_is_settled_in_its_own_world() {
    let (_data, visit, [mut town, mut arena, _attic]) = visit_still_worlds();
    let (mut session, character, _events) = in_town(&visit.server, &mut town).await;
    let event = dropped(&character, 0, 110);
    session.react(Some(event)).await.unwrap();
    // As if the next world did not wait for the disk.
    let stay = session.stay.take().unwrap();
    session.enter(WorldKind::Arena, character.clone(), stay.claim);
    let event = dropped(&character, 0, 111);
    session.react(Some(event)).await.unwrap();
    session.finish_saves().await.unwrap();
    assert_eq!(settled(&mut town), [(0, 110)]);
    assert_eq!(settled(&mut arena), [(0, 111)]);
}

#[tokio::test]
async fn a_drop_right_before_the_portal_is_settled() {
    let (_data, visit, [mut town, mut arena, _attic]) = visit_still_worlds();
    let (mut session, character, events) = in_town(&visit.server, &mut town).await;
    session.stay.as_mut().unwrap().wants_portal = true;
    let _ = events.send(dropped(&character, 0, 110));
    let to = WorldKind::Arena;
    let _ = events.send(WorldEvent::Left { character, to });
    let mut incoming = stream::pending::<Result<Message, Infallible>>();
    let first = tokio::select! {
        end = session.play(&mut incoming) => panic!("the connection is over: {end:?}"),
        first = arena.recv() => first,
    };
    assert!(matches!(first, Some((Command::Join { .. }, _))));
    assert_eq!(settled(&mut town), [(0, 110)]);
    assert_eq!(settled(&mut arena), []);
}

/// Which door it is, only the town knows. What is behind them, only the worlds there.
#[tokio::test]
async fn the_town_is_told_which_doors_are_closed() {
    for closed in [(true, false), (false, true), (false, false)] {
        let (_data, visit, [mut town, mut arena, mut attic]) = visit_still_worlds();
        let (mut session, _character, _events) = in_town(&visit.server, &mut town).await;
        let worlds = async {
            let Some((Command::Refuses(_, answer), _)) = arena.recv().await else {
                panic!("the arena has to be asked");
            };
            answer.send(closed.0).unwrap();
            let Some((Command::IsFull(answer), _)) = attic.recv().await else {
                panic!("the attic has to be asked");
            };
            answer.send(closed.1).unwrap();
        };
        let asked = async { tokio::join!(session.obey(ClientMsg::EnterPortal), worlds) };
        let (obeyed, ()) = timeout(PATIENCE, asked).await.expect("nobody is asked");
        obeyed.unwrap();
        let Ok((Command::EnterPortal(_, told), _)) = town.try_recv() else {
            panic!("the town has to be asked too");
        };
        assert_eq!((told.rug, told.attic), closed);
    }
}

fn door(map: &Map, to: WorldKind) -> &Portal {
    let mut doors = map.portals.iter();
    doors.find(|door| door.to == to).unwrap()
}

/// Whoever comes to town stands at the door to `world`.
fn content_at_the_door(world: WorldKind) -> LiveContent {
    let mut content = LiveContent::load(FIXED.as_ref()).unwrap();
    let town = Arc::make_mut(&mut content.town);
    town.spawn = door(town, world).centre;
    content
}

/// Real worlds.
fn visit_at_the_door(world: WorldKind) -> (TempDir, Visit) {
    visit_of(content_at_the_door(world))
}

/// The same for the attic, where whoever comes stands at a door home. There is room for so many
/// `players`.
fn visit_at_the_attic(players: u16) -> (TempDir, Visit) {
    let mut content = content_at_the_door(WorldKind::Attic);
    let attic = Arc::make_mut(&mut content.attic);
    attic.entrances = vec![door(attic, WorldKind::Town).centre];
    let rules = Arc::make_mut(&mut content.rules);
    rules.rules.attic.players = players;
    visit_of(content)
}

/// A player with a single character, and what the client is told.
struct Player<'a> {
    session: Session<'a>,
    told: mpsc::Receiver<Parcel>,
}

impl<'a> Player<'a> {
    /// Has just come to town.
    async fn new(server: &'a Shared, name: &str) -> Self {
        let profile = server.store.profile(name).unwrap();
        let (out, told) = Outgoing::new();
        confirm_everything(server, &out);
        let mut session = Session::new(server, out);
        session.profile = Some(profile);
        let rules = server.content.borrow().rules.clone();
        let class = rules.classes.keys().next().unwrap();
        session.create(profile, class.clone()).await.unwrap();
        let id = server.store.list(profile).unwrap()[0].id;
        session.start(profile, id).await.unwrap();
        let mut player = Self { session, told };
        assert_eq!(player.entered().await, WorldKind::Town);
        player
    }

    async fn ask(&mut self, message: ClientMsg) {
        let obeyed = timeout(PATIENCE, self.session.obey(message)).await;
        obeyed.expect("waits forever").unwrap();
    }

    /// The connection goes on until the client is told something that `pick` takes.
    async fn hear<T>(&mut self, pick: impl Fn(ServerMsg) -> Option<T>) -> T {
        let mut incoming = stream::pending::<Result<Message, Infallible>>();
        let found = async {
            loop {
                let parcel = self.told.recv().await.expect("the session is there");
                if let Parcel::Message(message) = parcel
                    && let Some(found) = pick(decode(&message).unwrap())
                {
                    return found;
                }
            }
        };
        tokio::select! {
            end = self.session.play(&mut incoming) => panic!("the connection is over: {end:?}"),
            found = found => found,
        }
    }

    /// The next world.
    async fn entered(&mut self) -> WorldKind {
        self.hear(|message| match message {
            ServerMsg::Enter { world, .. } => Some(world),
            _ => None,
        })
        .await
    }

    /// What it reads, unless a world comes first.
    async fn notice(&mut self) -> Result<Notice, WorldKind> {
        self.hear(|message| match message {
            ServerMsg::Notice(notice) => Some(Ok(notice)),
            ServerMsg::Enter { world, .. } => Some(Err(world)),
            _ => None,
        })
        .await
    }

    /// The characters of the player on disk.
    fn saved(&self) -> Vec<Character> {
        let store = &self.session.server.store;
        let profile = self.session.profile.unwrap();
        let ids = store.list(profile).unwrap().into_iter().map(|c| c.id);
        ids.map(|id| store.load(profile, id).unwrap().unwrap())
            .collect()
    }

    fn stay(&self) -> (WorldKind, EntityId) {
        let stay = self.session.stay.as_ref().expect("is in no world");
        assert!(stay.leaving.is_none(), "is between two worlds");
        (stay.world, stay.id)
    }
}

#[tokio::test]
async fn the_door_to_a_full_attic_keeps_the_player_in_town() {
    let (_data, visit) = visit_at_the_attic(1);
    let mut first = Player::new(&visit.server, "first").await;
    first.ask(ClientMsg::EnterPortal).await;
    assert_eq!(first.entered().await, WorldKind::Attic);

    let mut second = Player::new(&visit.server, "second").await;
    let (before, character) = (second.stay(), second.saved());
    assert_eq!(character.len(), 1);
    for _ in 0..2 {
        second.ask(ClientMsg::EnterPortal).await;
        assert_eq!(second.notice().await, Ok(Notice::AtticFull));
        // It has never left.
        assert_eq!(second.stay(), before);
        assert_eq!(second.saved(), character);
    }

    first.ask(ClientMsg::Escape).await;
    second.ask(ClientMsg::EnterPortal).await;
    assert_eq!(second.entered().await, WorldKind::Attic);
    assert_eq!(second.saved(), character);
}

/// Both are told that there is room, and both have left the town when the first of them comes in.
#[tokio::test]
async fn of_two_at_once_one_gets_the_last_place_in_the_attic() {
    let (_data, visit) = visit_at_the_attic(1);
    let mut first = Player::new(&visit.server, "first").await;
    let mut second = Player::new(&visit.server, "second").await;
    let character = second.saved();
    first.ask(ClientMsg::EnterPortal).await;
    second.ask(ClientMsg::EnterPortal).await;
    assert_eq!(first.entered().await, WorldKind::Attic);

    // The news comes after the world, for which the client forgets what it has read before.
    assert_eq!(second.notice().await, Err(WorldKind::Town));
    assert_eq!(second.notice().await, Ok(Notice::AtticFull));
    assert_eq!(
        (first.stay().0, second.stay().0),
        (WorldKind::Attic, WorldKind::Town)
    );
    assert_eq!((second.saved(), character.len()), (character, 1));
    assert_eq!(visit.server.taken().len(), 2);

    // It plays on like everyone in town.
    first.ask(ClientMsg::Escape).await;
    second.ask(ClientMsg::EnterPortal).await;
    assert_eq!(second.entered().await, WorldKind::Attic);
}

/// The player may want something else before the attic has answered.
#[tokio::test]
async fn whoever_turns_back_from_a_full_attic_is_not_lost() {
    for message in [ClientMsg::Escape, ClientMsg::Hidden, ClientMsg::ToMenu] {
        let (_data, visit, [mut town, _arena, mut attic]) = visit_still_worlds();
        let (mut session, character, events) = in_town(&visit.server, &mut town).await;
        session.stay.as_mut().unwrap().wants_portal = true;
        let _ = events.send(WorldEvent::Left {
            character: character.clone(),
            to: WorldKind::Attic,
        });
        let mut incoming = stream::pending::<Result<Message, Infallible>>();
        let joined = tokio::select! {
            end = session.play(&mut incoming) => panic!("the connection is over: {end:?}"),
            joined = timeout(PATIENCE, attic.recv()) => joined.expect("nobody comes to the attic"),
        };
        let Some((
            Command::Join {
                character, link, ..
            },
            _,
        )) = joined
        else {
            panic!("it has to come in first");
        };
        let sent = (*character).clone();
        let _ = link.events.send(WorldEvent::Full {
            character: *character,
        });

        let goes_home = message != ClientMsg::ToMenu;
        let obeyed = timeout(PATIENCE, session.obey(message)).await;
        obeyed.expect("waits forever").unwrap();
        let back = town.try_recv().ok().map(|(command, _)| match command {
            Command::Join { character, .. } => *character,
            _ => panic!("it has to come back"),
        });
        assert_eq!(back, goes_home.then_some(sent));
        // Nobody holds a character at the list.
        assert_eq!(visit.server.taken().len(), usize::from(goes_home));
    }
}

/// Whoever calls a boss from town has to have the map of the arena like everyone else, and finds the
/// boss there. Whoever turns back does not want it any more.
#[tokio::test]
async fn a_boss_that_is_called_waits_for_the_map() {
    for turns_back in [false, true] {
        let (_data, mut visit, [mut town, mut arena, _attic]) = visit_still_worlds();
        Arc::get_mut(&mut visit.server).unwrap().dev = true;
        let (mut session, character, events) = in_town(&visit.server, &mut town).await;
        let newer = other_numbers();
        session.out.send_content(&newer);
        let to = WorldKind::Town;
        let _ = events.send(WorldEvent::Left { character, to });
        let fight = DevCommand::Fight {
            boss: EnemyDefId("windup_mouse".to_owned()),
            phase: 0,
        };
        let call = ClientMsg::Dev {
            you: session.stay.as_ref().unwrap().id,
            command: fight.clone(),
        };
        session.obey(call).await.unwrap();
        assert!(matches!(arena.try_recv(), Ok((Command::Unlock, _))));
        assert!(arena.try_recv().is_err(), "the map is not there");

        assert!(matches!(town.try_recv(), Ok((Command::Leave(_), _))));
        let (map, world) = match turns_back {
            true => ("town", &mut town),
            false => ("arena", &mut arena),
        };
        if turns_back {
            session.obey(ClientMsg::Escape).await.unwrap();
        }
        for kind in [PackKind::Numbers, PackKind::Common, map_of(map)] {
            let pack = newer.pack(&kind).unwrap().hash;
            session.obey(ClientMsg::Have(pack)).await.unwrap();
        }
        session.move_on();
        let Ok((Command::Join { id, .. }, _)) = world.try_recv() else {
            panic!("nobody has come");
        };
        let called = world.try_recv().ok().map(|(command, _)| match command {
            Command::Dev(by, command, Some(_)) => (by, command),
            _ => panic!("something else than the boss"),
        });
        assert_eq!(called, (!turns_back).then_some((id, fight)));
    }
}

#[tokio::test]
async fn home_from_the_attic() {
    let (_data, visit) = visit_at_the_attic(1);
    let home = visit.server.content.borrow().town.spawn;
    let mut player = Player::new(&visit.server, "owner").await;
    let character = player.saved();
    // The last one is the door there.
    for way in [ClientMsg::Escape, ClientMsg::Hidden, ClientMsg::EnterPortal] {
        player.ask(ClientMsg::EnterPortal).await;
        assert_eq!(player.entered().await, WorldKind::Attic);
        player.ask(way).await;
        let arrives = player.hear(|message| match message {
            ServerMsg::Enter { world, state, .. } => Some((world, state.pos == home)),
            _ => None,
        });
        assert_eq!(arrives.await, (WorldKind::Town, true));
        assert_eq!(player.saved(), character);
    }
}

#[tokio::test]
async fn whoever_goes_leaves_nothing_unsettled() {
    for end in [End::Closed, End::ServerStops] {
        let (_data, visit, [mut town, _arena, _attic]) = visit_still_worlds();
        let (session, character, events) = in_town(&visit.server, &mut town).await;
        let _ = events.send(dropped(&character, 0, 110));
        let _ = events.send(dropped(&character, 0, 111));
        let to = WorldKind::Town;
        let _ = events.send(WorldEvent::Left { character, to });
        session.finish(end).await;
        assert_eq!(settled(&mut town), [(0, 110), (0, 111)], "{end:?}");
    }

    // The dead are in no world any more when their last writes are done.
    let (_data, visit, [mut town, _arena, _attic]) = visit_still_worlds();
    let (mut session, character, _events) = in_town(&visit.server, &mut town).await;
    let event = dropped(&character, 0, 110);
    session.react(Some(event)).await.unwrap();
    session.react(Some(death_of(character))).await.unwrap();
    assert_eq!(settled(&mut town), [(0, 110)]);
}

fn death_of(character: Character) -> WorldEvent {
    let death = Death {
        id: EntityId(1),
        level: character.level,
        character,
        killer: EnemyDefId("windup_mouse".to_owned()),
        rounds: 0,
    };
    let killer = "Заводная мышь".to_owned();
    WorldEvent::Died { death, killer }
}

#[tokio::test]
async fn nothing_is_settled_when_a_write_fails() {
    let (data, visit, [mut town, _arena, _attic]) = visit_still_worlds();
    let (mut session, character, _events) = in_town(&visit.server, &mut town).await;
    let disk = rusqlite::Connection::open(data.path().join("forgotten-toys.sqlite")).unwrap();
    let read_only = "CREATE TRIGGER read_only BEFORE UPDATE ON characters
        BEGIN SELECT RAISE(ABORT, 'the disk is read-only'); END;";
    disk.execute_batch(read_only).unwrap();
    for uid in [110, 111] {
        let event = dropped(&character, 0, uid);
        session.react(Some(event)).await.unwrap();
    }
    assert_eq!(session.finish_saves().await, Err(End::SaveFailed));
    // The disk would take the second one now.
    disk.execute_batch("DROP TRIGGER read_only").unwrap();
    session.finish(End::SaveFailed).await;
    assert_eq!(settled(&mut town), []);
    let reason = visit.server.stop.reason();
    assert!(
        matches!(reason, Some(StopReason::SaveFailed(_))),
        "{reason:?}"
    );
}

/// These errors end only the connection, so the worlds go on and would do what they are told.
#[tokio::test]
async fn nothing_is_settled_for_a_character_that_is_gone() {
    for is_dead in [true, false] {
        let (data, visit, [mut town, _arena, _attic]) = visit_still_worlds();
        let (mut session, character, _events) = in_town(&visit.server, &mut town).await;
        if is_dead {
            let record = DeathRecord {
                id: character.id,
                killer: EnemyDefId("windup_mouse".to_owned()),
                rounds: 0,
                level: character.level,
                gear: character.gear.clone(),
                at: SystemTime::now(),
            };
            visit.server.store.bury(&record).unwrap();
        } else {
            let path = data.path().join("forgotten-toys.sqlite");
            let disk = rusqlite::Connection::open(path).unwrap();
            disk.execute("DELETE FROM characters", []).unwrap();
        }
        for uid in [110, 111] {
            let event = dropped(&character, 0, uid);
            session.react(Some(event)).await.unwrap();
        }
        let saved = session.saves.next().await;
        let as_expected = match &saved {
            Err(SaveError::Dead) => is_dead,
            Err(SaveError::Missing) => !is_dead,
            _ => false,
        };
        assert!(as_expected, "{saved:?}");
        assert_eq!(session.confirm(saved), Err(End::SaveFailed));
        session.finish(End::SaveFailed).await;
        assert_eq!(settled(&mut town), []);
        let reason = visit.server.stop.reason();
        assert!(reason.is_none(), "{reason:?}");
    }
}

/// Which of the messages say that the player is too fast.
fn times_told(messages: &mut mpsc::Receiver<Parcel>) -> usize {
    let messages = std::iter::from_fn(|| messages.try_recv().ok());
    let too_fast = ServerMsg::Notice(Notice::TooFast);
    messages
        .filter(
            |parcel| matches!(parcel, Parcel::Message(m) if decode(m).as_ref() == Ok(&too_fast)),
        )
        .count()
}

#[tokio::test(start_paused = true)]
async fn actions_that_are_too_fast_or_have_no_place_do_nothing() {
    let (_data, visit) = visit();
    let server = &*visit.server;
    let profile = server.store.profile("owner").unwrap();
    let (out, mut messages) = Outgoing::new();
    confirm_everything(server, &out);
    let mut session = Session::new(server, out);
    session.profile = Some(profile);
    let rules = server.content.borrow().rules.clone();
    let class = rules.classes.keys().next().unwrap();
    session.create(profile, class.clone()).await.unwrap();
    let id = server.store.list(profile).unwrap()[0].id;
    session.start(profile, id).await.unwrap();
    let action = ClientMsg::Inv {
        you: session.stay.as_ref().unwrap().id,
        action: InvAction::Drop(0),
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
    let start = std::time::Instant::now();
    while session.actions.available_permits() < ACTION_LIMIT {
        let free = session.actions.available_permits();
        assert!(
            start.elapsed() < PATIENCE,
            "only {free} of {ACTION_LIMIT} actions have been refused by the world"
        );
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
    character.level = 7;
    let mut newer = LiveContent::load(FIXED.as_ref()).unwrap();
    Arc::make_mut(&mut newer.rules).enemies.clear();
    server.content.send_replace(Arc::new(newer));

    let (out, mut messages) = Outgoing::new();
    let mut session = Session::new(server, out);
    session.profile = Some(profile);
    session.react(Some(death_of(character))).await.unwrap();
    let Ok(Parcel::Message(first)) = messages.try_recv() else {
        panic!("there is no message");
    };
    let Ok(ServerMsg::Died(report)) = decode(&first) else {
        panic!("the first message must be the report");
    };
    assert_eq!((&*report.killer, report.level), ("Заводная мышь", 7));
}

/// The player reads the report at once, and goes on when the client has what there is now.
#[tokio::test]
async fn after_a_death_the_characters_wait_for_new_content() {
    let (_data, visit, [mut town, _arena, _attic]) = visit_still_worlds();
    let (out, mut parcels) = Outgoing::new();
    let (mut session, character, _events) = in_town_with(&visit.server, out, &mut town).await;
    let newer = other_numbers();
    session.out.send_content(&newer);
    session.react(Some(death_of(character))).await.unwrap();
    let mut told = || {
        let parcels = std::iter::from_fn(|| parcels.try_recv().ok());
        let messages = parcels.filter_map(|parcel| match parcel {
            Parcel::Message(message) => Some(decode(&message).unwrap()),
            _ => None,
        });
        Vec::from_iter(messages)
    };
    let last = told().pop();
    assert!(matches!(last, Some(ServerMsg::Died(_))), "{last:?}");
    for kind in first_packs() {
        assert_eq!(told(), []);
        let hash = newer.pack(&kind).unwrap().hash;
        session.obey(ClientMsg::Have(hash)).await.unwrap();
    }
    let characters = Vec::new();
    assert_eq!(told(), [ServerMsg::Welcome { characters }]);
}

/// Takes the character for a connection of player 1 that is silent from now on.
fn owner(server: &Shared, character: CharacterId) -> Claim<'_> {
    let holder = Holder {
        profile: 1,
        heard: Heard::now(),
        replaced: Notify::new(),
    };
    server.claim(character, holder).ok().unwrap()
}

/// Whoever has stood still finds everyone silent, although they have spoken: it has yet to read it.
#[tokio::test(start_paused = true)]
async fn whoever_is_heard_at_the_last_moment_keeps_the_character() {
    let (_data, visit) = visit();
    let server = &*visit.server;
    let old = owner(server, 1);
    sleep(SILENCE).await;
    let newcomer = Session::new(server, Outgoing::new().0);
    let (claim, ()) = tokio::join!(newcomer.claim(1, 1), async {
        // By now, the newcomer has found it silent.
        sleep(Duration::from_millis(1)).await;
        old.holder.heard.set(Some(Instant::now()));
    });
    assert!(claim.is_none());
    let told = timeout(Duration::ZERO, old.holder.replaced.notified()).await;
    assert!(told.is_err(), "the old one has to end");
}

#[tokio::test(start_paused = true)]
async fn whoever_has_to_end_is_waited_for() {
    let (_data, visit) = visit();
    let server = &*visit.server;
    let (old, another) = (owner(server, 1), owner(server, 2));
    sleep(SILENCE).await;
    let newcomer = Session::new(server, Outgoing::new().0);
    let (claim, ()) = tokio::join!(newcomer.claim(1, 1), async {
        old.holder.replaced.notified().await;
        // It had just said something, and ends all the same. Meanwhile, another character is free.
        old.holder.heard.set(Some(Instant::now()));
        drop(another);
        sleep(Duration::from_secs(1)).await;
        drop(old);
    });
    assert!(claim.is_some(), "refused, although the old one has ended");
}
