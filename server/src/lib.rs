//! The game server: three worlds, the connections of the players and their characters on disk.

mod bench;
mod http;
mod outgoing;
mod session;
pub mod store;
#[cfg(feature = "test-hooks")]
mod test_hooks;
mod world_thread;

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use anyhow::{Context, anyhow};
use axum::body::Bytes;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use protocol::{PackInfo, PackKind, PackPart, ServerMsg, cut, encode};
use sim::EntityId;
#[cfg(feature = "test-hooks")]
use sim::bullets::Emission;
use sim::character::CharacterId;
#[cfg(feature = "test-hooks")]
use sim::defs::EnemyDefId;
use sim::defs::{Bundle, Content};
use sim::map::Map;
use sim::world::WorldKind;
use tokio::net::TcpListener;
use tokio::sync::{Notify, watch};
use tokio::task::spawn_blocking;
use tokio::time::{sleep, timeout};

use crate::bench::Bench;
use crate::session::Holder;
use crate::store::Store;
#[cfg(feature = "test-hooks")]
pub use crate::test_hooks::{
    Download, FIXED, SHIPPED, TestHooks, copy_content, drop_pictures, edit_content,
};
use crate::world_thread::{Command, WorldHandle};

const BACKUP_CHECK_EVERY: Duration = Duration::from_secs(3600);
/// Editors write a file in several steps; a reload waits until they are done.
const CONTENT_SETTLES: Duration = Duration::from_millis(100);
/// How long a client may leave the pings unanswered.
const PONG_LIMIT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub bind: SocketAddr,
    pub data_dir: PathBuf,
    pub content_dir: PathBuf,
    /// The browser version of the game.
    pub web_dir: Option<PathBuf>,
    /// Stops the server once nobody has been connected for this long.
    pub exit_when_idle: Option<Duration>,
    /// Applies changes in `content_dir` without a restart. Built for it, the server also obeys the
    /// developer panel.
    pub dev: bool,
    /// Puts the scene for measurements into the arena and takes the report of one.
    pub bench: bool,
    #[cfg(feature = "test-hooks")]
    pub test: TestHooks,
}

impl ServerConfig {
    fn load_content(&self) -> anyhow::Result<LiveContent> {
        let bundle = read_bundle(&self.content_dir)?;
        #[cfg(feature = "test-hooks")]
        let bundle = self.test.change(bundle);
        let bundle = match self.bench {
            true => bench::scene(bundle)?,
            false => bundle,
        };
        LiveContent::new(bundle)
    }
}

fn read_bundle(dir: &Path) -> anyhow::Result<Bundle> {
    content::load(dir).map_err(|errors| {
        let lines = errors.iter().map(|e| match e.field.as_str() {
            "" => format!("\n  {}: {}", e.file, e.reason),
            field => format!("\n  {}: {field}: {}", e.file, e.reason),
        });
        let lines = String::from_iter(lines);
        anyhow!("invalid content in {}:{lines}", dir.display())
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopReason {
    Requested,
    Idle,
    SaveFailed(String),
    Crashed(String),
}

impl StopReason {
    fn is_failure(&self) -> bool {
        matches!(self, Self::SaveFailed(_) | Self::Crashed(_))
    }
}

/// Stops when it is dropped, but only `shutdown` waits for the characters to be saved.
pub struct RunningServer {
    pub addr: SocketAddr,
    stop: Stop,
    /// Set at the very end, when everything is saved and closed.
    stopped: watch::Receiver<Option<StopReason>>,
    #[cfg(feature = "test-hooks")]
    worlds: [WorldHandle; 3],
}

impl RunningServer {
    pub async fn shutdown(mut self) -> StopReason {
        self.stop.request(StopReason::Requested);
        self.wait().await
    }

    /// Returns when the server has stopped by itself.
    pub async fn wait(&mut self) -> StopReason {
        match self.stopped.wait_for(Option::is_some).await.as_deref() {
            Ok(Some(reason)) => reason.clone(),
            _ => StopReason::Crashed("the server task is gone".to_owned()),
        }
    }

    #[cfg(feature = "test-hooks")]
    pub fn inject(&self, world: WorldKind, emission: Emission, by: EnemyDefId) {
        self.worlds[world as usize].send(Command::Inject(emission, by));
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.stop.request(StopReason::Requested);
    }
}

/// The order to stop, which everything that runs is waiting for.
#[derive(Clone)]
struct Stop(watch::Sender<Option<StopReason>>);

impl Stop {
    fn new() -> Self {
        Self(watch::Sender::new(None))
    }

    /// The first reason counts, except that a failure is never covered by an orderly one.
    fn request(&self, reason: StopReason) {
        self.0.send_if_modified(|current| {
            let news = current
                .as_ref()
                .is_none_or(|current| reason.is_failure() && !current.is_failure());
            if news {
                if reason.is_failure() {
                    tracing::error!(?reason, "stopping");
                } else {
                    tracing::info!(?reason, "stopping");
                }
                *current = Some(reason);
            }
            news
        });
    }

    async fn requested(&self) {
        // The sender is alive: it is `self`.
        let _ = self.0.subscribe().wait_for(Option::is_some).await;
    }

    fn reason(&self) -> Option<StopReason> {
        self.0.borrow().clone()
    }
}

/// Content in the forms the server needs it in.
struct LiveContent {
    /// Goes up with every reload.
    version: u32,
    rules: Arc<Content>,
    town: Arc<Map>,
    arena: Arc<Map>,
    attic: Arc<Map>,
    /// The `ServerMsg::Packs` that tells of `packs`, encoded.
    list: Bytes,
    /// Each with its `ServerMsg::Part`s, encoded once: a copy shares their bytes.
    packs: Vec<(PackInfo, Vec<Bytes>)>,
}

impl LiveContent {
    #[cfg(test)]
    fn load(dir: &Path) -> anyhow::Result<Self> {
        Self::new(read_bundle(dir)?)
    }

    fn new(bundle: Bundle) -> anyhow::Result<Self> {
        let map = |kind: WorldKind| {
            let name = kind.map();
            let map = bundle.maps.get(name).cloned();
            map.map(Arc::new)
                .with_context(|| format!("there is no map {name}"))
        };
        let (town, arena) = (map(WorldKind::Town)?, map(WorldKind::Arena)?);
        let attic = map(WorldKind::Attic)?;
        let packs = cut(&bundle).context("no client takes the content")?;
        let list = packs.iter().map(|pack| pack.info.clone()).collect();
        let packs = packs.into_iter().map(|pack| {
            let parts = PackPart::split(&pack).into_iter();
            let parts = parts.map(|part| encode(&ServerMsg::Part(part)).into());
            (pack.info, parts.collect())
        });
        Ok(Self {
            version: 0,
            rules: Arc::new(bundle.content),
            town,
            arena,
            attic,
            list: encode(&ServerMsg::Packs(list)).into(),
            packs: packs.collect(),
        })
    }

    fn pack(&self, kind: &PackKind) -> Option<&PackInfo> {
        let mut packs = self.packs.iter().map(|(info, _)| info);
        packs.find(|info| info.kind == *kind)
    }

    fn map(&self, kind: WorldKind) -> &Arc<Map> {
        match kind {
            WorldKind::Town => &self.town,
            WorldKind::Arena => &self.arena,
            WorldKind::Attic => &self.attic,
        }
    }
}

/// What all connections have in common.
struct Shared {
    port: u16,
    store: Store,
    content: watch::Sender<Arc<LiveContent>>,
    /// By `WorldKind`.
    worlds: [WorldHandle; 3],
    /// The characters that belong to a living connection.
    taken: Mutex<HashMap<CharacterId, Arc<Holder>>>,
    /// Tells everyone who waits when one of them is free again.
    freed: Notify,
    last_entity: AtomicU32,
    connections: watch::Sender<usize>,
    stop: Stop,
    /// `None` without `--bench`.
    bench: Option<Bench>,
    /// Whether it obeys the developer panel.
    #[cfg(feature = "dev")]
    dev: bool,
    #[cfg(feature = "test-hooks")]
    test: TestHooks,
}

impl Shared {
    /// Also starts the worlds.
    fn new(port: u16, store: Store, content: LiveContent) -> anyhow::Result<(Self, Threads)> {
        let stop = Stop::new();
        let content = Arc::new(content);
        let spawn = |kind| {
            world_thread::spawn(kind, &content, stop.clone()).context("cannot start a world")
        };
        let (town, town_thread) = spawn(WorldKind::Town)?;
        let (arena, arena_thread) = spawn(WorldKind::Arena)?;
        let (attic, attic_thread) = spawn(WorldKind::Attic)?;
        let shared = Self {
            port,
            store,
            content: watch::Sender::new(content),
            worlds: [town, arena, attic],
            taken: Mutex::default(),
            freed: Notify::new(),
            last_entity: AtomicU32::new(0),
            connections: watch::Sender::new(0),
            stop,
            bench: None,
            #[cfg(feature = "dev")]
            dev: false,
            #[cfg(feature = "test-hooks")]
            test: TestHooks::default(),
        };
        Ok((shared, [town_thread, arena_thread, attic_thread]))
    }

    fn world(&self, kind: WorldKind) -> &WorldHandle {
        let [town, arena, attic] = &self.worlds;
        match kind {
            WorldKind::Town => town,
            WorldKind::Arena => arena,
            WorldKind::Attic => attic,
        }
    }

    /// Pings go out often enough for a few of them to be lost in this time.
    fn pong_limit(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        return self.test.pong_limit;
        #[cfg(not(feature = "test-hooks"))]
        PONG_LIMIT
    }

    fn new_entity(&self) -> EntityId {
        EntityId(self.last_entity.fetch_add(1, Ordering::Relaxed) + 1)
    }

    /// The one who has it if the character belongs to another connection.
    fn claim(&self, character: CharacterId, holder: Holder) -> Result<Claim<'_>, Arc<Holder>> {
        match self.taken().entry(character) {
            Entry::Occupied(taken) => Err(taken.get().clone()),
            Entry::Vacant(free) => Ok(Claim {
                server: self,
                character,
                holder: free.insert(Arc::new(holder)).clone(),
            }),
        }
    }

    fn taken(&self) -> MutexGuard<'_, HashMap<CharacterId, Arc<Holder>>> {
        self.taken.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn visit(server: Arc<Self>) -> Visit {
        let count = server.connections.clone();
        count.send_modify(|count| *count += 1);
        Visit {
            server,
            _counted: Counted(count),
        }
    }
}

type Threads = [JoinHandle<()>; 3];

/// Keeps a character for one connection.
struct Claim<'a> {
    server: &'a Shared,
    character: CharacterId,
    holder: Arc<Holder>,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.server.taken().remove(&self.character);
        self.server.freed.notify_waiters();
    }
}

/// A connection. The order of the fields matters: once nobody is counted, nobody uses the server.
struct Visit {
    server: Arc<Shared>,
    _counted: Counted,
}

struct Counted(watch::Sender<usize>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count -= 1);
    }
}

pub async fn start(cfg: ServerConfig) -> anyhow::Result<RunningServer> {
    // Before anything else: a second server must not touch the data of the first.
    let listener =
        http::listen(cfg.bind).with_context(|| format!("cannot listen on {}", cfg.bind))?;
    let addr = listener.local_addr()?;
    let changes = match cfg.dev {
        true => Some(watch_content(&cfg.content_dir)?),
        false => None,
    };
    let (cfg, shared, threads) = spawn_blocking(move || {
        let content = cfg.load_content()?;
        let store = Store::open(&cfg.data_dir)?;
        let (mut shared, threads) = Shared::new(addr.port(), store, content)?;
        if cfg.bench {
            shared.world(WorldKind::Arena).send(Command::Measure);
            shared.bench = Some(Bench::new(&cfg.data_dir));
        }
        #[cfg(feature = "dev")]
        {
            shared.dev = cfg.dev;
        }
        #[cfg(feature = "test-hooks")]
        let shared = Shared {
            test: cfg.test.clone(),
            ..shared
        };
        anyhow::Ok((cfg, shared, threads))
    })
    .await??;

    let (finished, stopped) = watch::channel(None);
    let server = RunningServer {
        addr,
        stop: shared.stop.clone(),
        stopped,
        #[cfg(feature = "test-hooks")]
        worlds: shared.worlds.clone(),
    };
    tokio::spawn(async move {
        finished.send_replace(run(cfg, listener, shared, threads, changes).await);
    });
    tracing::info!(%addr, "listening");
    Ok(server)
}

/// Runs until the order to stop, and then stops everything in the order it depends on.
async fn run(
    cfg: ServerConfig,
    listener: TcpListener,
    shared: Shared,
    threads: Threads,
    changes: Option<ContentWatch>,
) -> Option<StopReason> {
    let shared = Arc::new(shared);
    tokio::join!(
        http::serve(listener, shared.clone(), cfg.web_dir.clone()),
        stop_when_idle(&shared, cfg.exit_when_idle),
        keep_backups(&shared),
        follow_content(&shared, &cfg, changes),
    );
    // Nobody can come any more. The connections save their characters, for which they need the
    // worlds, and close.
    let _ = shared.connections.subscribe().wait_for(|n| *n == 0).await;
    for world in &shared.worlds {
        world.send(Command::Stop);
    }
    let stop = shared.stop.clone();
    let closed = spawn_blocking(move || {
        for thread in threads {
            // A panic has been reported by the thread itself.
            let _ = thread.join();
        }
        // The last one to use the store, so this closes the database.
        drop(shared);
    });
    if let Err(error) = closed.await {
        tracing::error!(%error, "cannot close the database");
    }
    stop.reason()
}

async fn stop_when_idle(server: &Shared, limit: Option<Duration>) {
    let Some(limit) = limit else {
        return;
    };
    let mut connections = server.connections.subscribe();
    let idle = async {
        loop {
            let _ = connections.wait_for(|n| *n == 0).await;
            if timeout(limit, connections.wait_for(|n| *n > 0))
                .await
                .is_err()
            {
                return;
            }
        }
    };
    tokio::select! {
        () = idle => server.stop.request(StopReason::Idle),
        () = server.stop.requested() => {}
    }
}

async fn keep_backups(server: &Shared) {
    loop {
        let store = server.store.clone();
        let backup = spawn_blocking(move || store.backup_if_due(SystemTime::now()));
        match backup.await.map_err(anyhow::Error::from).flatten() {
            Ok(true) => tracing::info!("backup made"),
            Ok(false) => {}
            Err(error) => tracing::error!("cannot make a backup: {error:#}"),
        }
        tokio::select! {
            () = sleep(BACKUP_CHECK_EVERY) => {}
            () = server.stop.requested() => return,
        }
    }
}

struct ContentWatch {
    changed: Arc<Notify>,
    /// Watches for as long as it lives.
    _watcher: RecommendedWatcher,
}

fn watch_content(dir: &Path) -> anyhow::Result<ContentWatch> {
    let changed = Arc::new(Notify::new());
    let notify = changed.clone();
    let mut watcher =
        notify::recommended_watcher(move |event: notify::Result<notify::Event>| match event {
            // On some systems reading a file is an event too, and a reload reads all of them.
            Ok(event) if event.kind.is_access() => {}
            Ok(_) => notify.notify_one(),
            Err(error) => tracing::warn!(%error, "cannot follow the content"),
        })?;
    watcher
        .watch(dir, RecursiveMode::Recursive)
        .with_context(|| format!("cannot follow {}", dir.display()))?;
    Ok(ContentWatch {
        changed,
        _watcher: watcher,
    })
}

async fn follow_content(server: &Shared, cfg: &ServerConfig, changes: Option<ContentWatch>) {
    let Some(changes) = changes else {
        return;
    };
    loop {
        tokio::select! {
            () = changes.changed.notified() => {}
            () = server.stop.requested() => return,
        }
        while timeout(CONTENT_SETTLES, changes.changed.notified())
            .await
            .is_ok()
        {}
        let cfg = cfg.clone();
        let loaded = spawn_blocking(move || cfg.load_content()).await;
        match loaded.map_err(anyhow::Error::from).flatten() {
            // Not every event means a different text.
            Ok(content) if content.list == server.content.borrow().list => {}
            Ok(mut content) => {
                content.version = server.content.borrow().version + 1;
                let content = Arc::new(content);
                // The worlds first: a client must not play by rules that its world does not know. A
                // session that has not heard of it yet still answers for the packs of a list that a
                // world has sent: those are in `Outgoing`.
                for world in &server.worlds {
                    world.send(Command::SetContent(content.clone()));
                }
                server.content.send_replace(content);
                tracing::info!("content reloaded");
            }
            Err(error) => tracing::error!("content not reloaded: {error:#}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use protocol::{MAX_CONTENT, PackHash, PackParts, decode};

    use super::*;

    fn shipped() -> Bundle {
        let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../data");
        content::load(data.as_ref()).unwrap()
    }

    #[test]
    fn content_that_no_client_would_take_is_refused() {
        let mut bundle = shipped();
        // What comes after the end of a WebP file does not make it another picture.
        bundle.pages[0].strips[0].resize(MAX_CONTENT, 0);
        let refused = LiveContent::new(bundle).err();
        let refused = format!("{:#}", refused.expect("the content is accepted"));
        assert!(refused.contains(&MAX_CONTENT.to_string()), "{refused}");
    }

    #[test]
    fn the_content_is_kept_as_packs() {
        let content = LiveContent::new(shipped()).unwrap();
        let Ok(ServerMsg::Packs(list)) = decode(&content.list) else {
            panic!("there is no list");
        };
        let maps = ["arena", "attic", "town"].map(|map| PackKind::Map(map.to_owned()));
        let kinds: Vec<_> = list.iter().map(|info| info.kind.clone()).collect();
        assert_eq!(kinds[..2], [PackKind::Numbers, PackKind::Common]);
        assert_eq!(kinds[2..], maps);

        let kept: Vec<_> = content.packs.iter().map(|(info, _)| info).collect();
        assert_eq!(kept, Vec::from_iter(&list));
        for (info, parts) in &content.packs {
            assert_eq!(content.pack(&info.kind), Some(info));
            let mut together = PackParts::default();
            let mut whole = parts.iter().filter_map(|part| {
                let Ok(ServerMsg::Part(part)) = decode(part) else {
                    panic!("something else than a part");
                };
                together.add(part).unwrap()
            });
            let (hash, packed) = whole.next().expect("the pack is not whole");
            assert!(whole.next().is_none(), "there is more than the pack");
            assert_eq!((hash, PackHash::of(&packed)), (info.hash, info.hash));
            assert_eq!(packed.len(), info.bytes as usize);
            assert!(packed.len() <= MAX_CONTENT);
        }
        assert_eq!(content.pack(&PackKind::Map("cellar".to_owned())), None);
    }

    #[test]
    fn the_content_goes_out_packed() {
        let bundle = shipped();
        let size = encode(&bundle).len();
        let content = LiveContent::new(bundle).unwrap();
        // The map of the attic alone is a tenth of all that is sent otherwise.
        let parts = content.packs.iter().flat_map(|(_, parts)| parts);
        let sent: usize = parts.map(Bytes::len).sum();
        assert!((1..size * 9 / 10).contains(&sent), "{sent} of {size}");
    }
}
