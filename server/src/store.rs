//! The only code that touches the disk for game state. A character is one row, so every change to
//! it is one write, and a row with `died_at` set is never written to again except to read it.

use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, anyhow, bail};
use protocol::MAX_CHARACTERS;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use sim::character::{Character, CharacterId, CharacterSummary, Item};
use sim::defs::EnemyDefId;
use time::OffsetDateTime;

pub type ProfileId = i64;

const DATABASE_FILE: &str = "forgotten-toys.sqlite";
const BACKUP_DIR: &str = "backups";
const BACKUP_PREFIX: &str = "forgotten-toys-";
const BACKUP_SUFFIX: &str = ".sqlite";
const BACKUP_TEMP_FILE: &str = "forgotten-toys.sqlite.tmp";
const BACKUPS_KEPT: usize = 7;
const SCHEMA_VERSION: i64 = 1;
const SCHEMA: &str = "
    CREATE TABLE profiles (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE
    );
    CREATE TABLE characters (
        id INTEGER PRIMARY KEY,
        profile_id INTEGER NOT NULL REFERENCES profiles (id),
        state TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        died_at INTEGER,
        death TEXT
    );
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeathRecord {
    pub id: CharacterId,
    pub killer: EnemyDefId,
    pub rounds: u32,
    pub level: u8,
    pub gear: [Option<Item>; 4],
    pub at: SystemTime,
}

#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error("the character is dead")]
    Dead,
    #[error("there is no such character")]
    Missing,
    #[error("storage failed")]
    Storage(#[from] anyhow::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum CreateError {
    #[error("a profile holds at most {MAX_CHARACTERS} living characters")]
    Limit,
    #[error("storage failed")]
    Storage(#[from] anyhow::Error),
}

type Job = Box<dyn FnOnce(&mut Connection) + Send>;

/// A handle to the one thread that owns the database and runs commands in the order they come.
/// Every call blocks until its command is done, so call it from async code via `spawn_blocking`.
#[derive(Clone)]
pub struct Store {
    worker: Arc<Worker>,
    dir: Arc<Path>,
}

struct Worker {
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

/// Dropping the last handle returns only after the database is closed.
impl Drop for Worker {
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!("the storage thread panicked");
        }
    }
}

impl Store {
    pub fn open(dir: &Path) -> anyhow::Result<Store> {
        let lock = lock(dir)?;
        let mut db = open_database(dir)?;
        let (jobs, queue) = mpsc::channel::<Job>();
        let thread = thread::Builder::new()
            .name("store".to_owned())
            .spawn(move || {
                for job in queue {
                    job(&mut db);
                }
                drop(db);
                // Only now may another server have the folder.
                drop(lock);
            })
            .context("cannot start the storage thread")?;
        Ok(Store {
            worker: Arc::new(Worker {
                jobs: Some(jobs),
                thread: Some(thread),
            }),
            dir: dir.into(),
        })
    }

    /// The profile with this name, created on first use.
    pub fn profile(&self, name: &str) -> anyhow::Result<ProfileId> {
        let name = name.to_owned();
        self.run(move |db| {
            db.execute(
                "INSERT INTO profiles (name) VALUES (?1) ON CONFLICT (name) DO NOTHING",
                [&name],
            )?;
            Ok(
                db.query_row("SELECT id FROM profiles WHERE name = ?1", [&name], |row| {
                    row.get(0)
                })?,
            )
        })?
    }

    /// The living characters of the profile. An unreadable one is left out and logged.
    pub fn list(&self, p: ProfileId) -> anyhow::Result<Vec<CharacterSummary>> {
        self.run(move |db| {
            let mut query = db.prepare(
                "SELECT id, state FROM characters
                 WHERE profile_id = ?1 AND died_at IS NULL ORDER BY id",
            )?;
            let mut rows = query.query([p])?;
            let mut summaries = Vec::new();
            while let Some(row) = rows.next()? {
                match read_character(row.get(0)?, row) {
                    Ok(c) => summaries.push(c.into()),
                    Err(error) => tracing::warn!("{error:#}"),
                }
            }
            Ok(summaries)
        })?
    }

    /// Stores a new character under a new id, which is returned; `c.id` is ignored.
    pub fn create(&self, p: ProfileId, c: &Character) -> Result<CharacterId, CreateError> {
        let state = encode(c)?;
        self.run(move |db| insert(db, p, &state))?
    }

    /// `None` for a character that is dead, unknown or belongs to another profile.
    pub fn load(&self, p: ProfileId, id: CharacterId) -> anyhow::Result<Option<Character>> {
        self.run(move |db| {
            db.query_row(
                "SELECT id, state FROM characters
                 WHERE id = ?1 AND profile_id = ?2 AND died_at IS NULL",
                [id, p],
                |row| Ok(read_character(id, row)),
            )
            .optional()?
            .transpose()
        })?
    }

    pub fn save(&self, c: &Character) -> Result<(), SaveError> {
        let id = c.id;
        let state = encode(c)?;
        self.run(move |db| {
            let changed = db
                .execute(
                    "UPDATE characters SET state = ?1 WHERE id = ?2 AND died_at IS NULL",
                    params![state, id],
                )
                .context("cannot save the character")?;
            require_living(db, id, changed)
        })?
    }

    /// Returns once the death is on disk; from then on the character is gone for good.
    pub fn bury(&self, d: &DeathRecord) -> Result<(), SaveError> {
        let id = d.id;
        let died_at = unix_seconds(d.at)?;
        let death = serde_json::json!({
            "killer": d.killer,
            "rounds": d.rounds,
            "level": d.level,
            "gear": d.gear,
        })
        .to_string();
        self.run(move |db| {
            let changed = db
                .execute(
                    "UPDATE characters SET died_at = ?1, death = ?2
                     WHERE id = ?3 AND died_at IS NULL",
                    params![died_at, death, id],
                )
                .context("cannot bury the character")?;
            require_living(db, id, changed)
        })?
    }

    /// Copies the database unless the UTC day of `now` already has a copy, then removes all but
    /// the newest copies. Returns whether a copy was made.
    pub fn backup_if_due(&self, now: SystemTime) -> anyhow::Result<bool> {
        let backups = self.dir.join(BACKUP_DIR);
        self.run(move |db| backup(db, &backups, now))?
    }

    fn run<T: Send + 'static>(
        &self,
        command: impl FnOnce(&mut Connection) -> T + Send + 'static,
    ) -> anyhow::Result<T> {
        let (reply, result) = mpsc::sync_channel(1);
        let job: Job = Box::new(move |db| {
            // The caller is blocked on `result`, so it is there to receive.
            let _ = reply.send(command(db));
        });
        let stopped = || anyhow!("the storage thread has stopped");
        let jobs = self.worker.jobs.as_ref().ok_or_else(stopped)?;
        jobs.send(job).map_err(|_| stopped())?;
        result.recv().map_err(|_| stopped())
    }
}

/// Keeps other servers out of the folder for as long as the result lives. The system lets go of it
/// even if the server is killed. The message is for the player: `./play` shows it.
fn lock(dir: &Path) -> anyhow::Result<File> {
    fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let folder = File::open(dir).with_context(|| format!("cannot open {}", dir.display()))?;
    match folder.try_lock() {
        Ok(()) => Ok(folder),
        Err(TryLockError::WouldBlock) => bail!(
            "С сохранениями в папке {} уже работает другой сервер. Остановите его или возьмите \
             другую папку.",
            dir.display()
        ),
        Err(TryLockError::Error(error)) => {
            Err(error).with_context(|| format!("cannot lock {}", dir.display()))
        }
    }
}

fn open_database(dir: &Path) -> anyhow::Result<Connection> {
    let path = dir.join(DATABASE_FILE);
    let mut db =
        Connection::open(&path).with_context(|| format!("cannot open {}", path.display()))?;

    // Before anything that writes: a database from a newer version must stay as it is.
    let version = known_version(&db).with_context(|| format!("cannot use {}", path.display()))?;

    let mode: String = db.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        bail!("{} cannot use WAL, got {mode}", path.display());
    }
    db.pragma_update(None, "synchronous", "FULL")?;
    // On macOS a plain fsync leaves the data in the drive's cache, where a power cut can reach it.
    db.pragma_update(None, "fullfsync", true)?;
    db.pragma_update(None, "checkpoint_fullfsync", true)?;

    if version < SCHEMA_VERSION {
        migrate(&mut db)?;
    }
    Ok(db)
}

fn known_version(db: &Connection) -> anyhow::Result<i64> {
    let version = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version > SCHEMA_VERSION {
        bail!(
            "schema version {version} is newer than the {SCHEMA_VERSION} this build knows; \
             update the game"
        );
    }
    Ok(version)
}

fn migrate(db: &mut Connection) -> anyhow::Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Another process may have migrated it while this one was waiting for the lock.
    if known_version(&tx)? < SCHEMA_VERSION {
        tx.execute_batch(SCHEMA)?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    }
    tx.commit()?;
    Ok(())
}

fn insert(db: &mut Connection, p: ProfileId, state: &str) -> Result<CharacterId, CreateError> {
    let created_at = unix_seconds(SystemTime::now())?;
    let failed = "cannot create the character";
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .context(failed)?;
    let living: u32 = tx
        .query_row(
            "SELECT count(*) FROM characters WHERE profile_id = ?1 AND died_at IS NULL",
            [p],
            |row| row.get(0),
        )
        .context(failed)?;
    if living >= MAX_CHARACTERS {
        return Err(CreateError::Limit);
    }
    tx.execute(
        "INSERT INTO characters (profile_id, state, created_at) VALUES (?1, ?2, ?3)",
        params![p, state, created_at],
    )
    .context(failed)?;
    let id = tx.last_insert_rowid();
    tx.commit().context(failed)?;
    Ok(id)
}

/// Tells why an update of a living character changed nothing.
fn require_living(db: &Connection, id: CharacterId, changed: usize) -> Result<(), SaveError> {
    if changed > 0 {
        return Ok(());
    }
    let buried: Option<bool> = db
        .query_row(
            "SELECT died_at IS NOT NULL FROM characters WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()
        .context("cannot look up the character")?;
    Err(match buried {
        Some(true) => SaveError::Dead,
        _ => SaveError::Missing,
    })
}

fn encode(c: &Character) -> anyhow::Result<String> {
    serde_json::to_string(c).context("cannot encode the character")
}

/// Reads a row of `id, state`. The id of the row wins over the one inside the state.
fn read_character(id: CharacterId, row: &Row) -> anyhow::Result<Character> {
    let read = || -> anyhow::Result<Character> {
        let state: String = row.get(1)?;
        Ok(serde_json::from_str(&state)?)
    };
    let character = read().with_context(|| format!("character {id} is unreadable"))?;
    Ok(Character { id, ..character })
}

fn unix_seconds(at: SystemTime) -> anyhow::Result<i64> {
    let since = at
        .duration_since(UNIX_EPOCH)
        .context("the clock is set before 1970")?;
    i64::try_from(since.as_secs()).context("the time is out of range")
}

fn backup(db: &Connection, backups: &Path, now: SystemTime) -> anyhow::Result<bool> {
    let day = OffsetDateTime::from(now).date();
    let target = backups.join(format!("{BACKUP_PREFIX}{day}{BACKUP_SUFFIX}"));
    if target.exists() {
        return Ok(false);
    }
    fs::create_dir_all(backups).with_context(|| format!("cannot create {}", backups.display()))?;

    // Written aside and renamed, so that a kill never leaves half a copy under a real name.
    let temp = backups.join(BACKUP_TEMP_FILE);
    if temp.exists() {
        fs::remove_file(&temp).with_context(|| format!("cannot remove {}", temp.display()))?;
    }
    let temp_name = temp
        .to_str()
        .with_context(|| format!("{} is not valid UTF-8", temp.display()))?;
    db.execute("VACUUM INTO ?1", [temp_name])
        .with_context(|| format!("cannot copy the database to {temp_name}"))?;
    File::open(&temp)
        .and_then(|file| file.sync_all())
        .and_then(|()| fs::rename(&temp, &target))
        .with_context(|| format!("cannot finish {}", target.display()))?;

    prune(backups, &target).with_context(|| format!("cannot prune {}", backups.display()))?;
    Ok(true)
}

/// Leaves `BACKUPS_KEPT` copies: `newest` and the latest of the others. Those may be dated after it
/// if the clock was ever wrong.
fn prune(backups: &Path, newest: &Path) -> anyhow::Result<()> {
    let mut copies: Vec<PathBuf> = Vec::new();
    for entry in fs::read_dir(backups)? {
        let entry = entry?;
        if entry.file_name().to_str().is_some_and(is_backup_name) && entry.file_type()?.is_file() {
            copies.push(entry.path());
        }
    }
    copies.retain(|copy| copy != newest);
    // The date in the name sorts them by age.
    copies.sort();
    let excess = (copies.len() + 1).saturating_sub(BACKUPS_KEPT);
    for old in &copies[..excess] {
        fs::remove_file(old)?;
    }
    Ok(())
}

fn is_backup_name(name: &str) -> bool {
    name.strip_prefix(BACKUP_PREFIX)
        .and_then(|rest| rest.strip_suffix(BACKUP_SUFFIX))
        .is_some_and(|day| {
            day.len() == 10
                && day.bytes().enumerate().all(|(i, byte)| match i {
                    4 | 7 => byte == b'-',
                    _ => byte.is_ascii_digit(),
                })
        })
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::time::{Duration, UNIX_EPOCH};

    use rusqlite::Connection;
    use sim::character::{Character, Item};
    use sim::defs::{ClassId, EnemyDefId, ItemDefId, Stats};
    use tempfile::{TempDir, tempdir};

    use super::*;

    fn item(uid: u64, def: &str) -> Option<Item> {
        Some(Item {
            uid,
            def: ItemDefId(def.to_owned()),
        })
    }

    fn character() -> Character {
        let mut bag: [Option<Item>; 8] = Default::default();
        bag[0] = item(3, "atk_potion");
        bag[7] = item(u64::MAX, "skates");
        Character {
            id: 0,
            class: ClassId("soldier".to_owned()),
            base: Stats {
                hp: 120,
                mp: 100,
                atk: 12,
                def: 3,
                spd: 14,
                dex: 16,
                vit: 18,
                wis: 11,
            },
            gear: [item(1, "rifle"), None, item(2, "vest"), None],
            bag,
            heals: 4,
            rounds_cleared: 7,
            level: 7,
            xp: 180,
        }
    }

    fn open() -> (TempDir, Store, ProfileId) {
        let dir = tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let profile = store.profile("owner").unwrap();
        (dir, store, profile)
    }

    fn death(id: CharacterId) -> DeathRecord {
        DeathRecord {
            id,
            killer: EnemyDefId("clockwork_mouse".to_owned()),
            rounds: 2,
            level: 7,
            gear: [item(1, "rifle"), None, None, None],
            at: UNIX_EPOCH + Duration::from_secs(1_700_000_000),
        }
    }

    fn raw(dir: &TempDir) -> Connection {
        Connection::open(dir.path().join("forgotten-toys.sqlite")).unwrap()
    }

    fn ids(store: &Store, profile: ProfileId) -> Vec<CharacterId> {
        let list = store.list(profile).unwrap();
        list.into_iter().map(|summary| summary.id).collect()
    }

    #[test]
    fn round_trip_keeps_everything() {
        let (_dir, store, profile) = open();
        let mut saved = Character {
            id: 999,
            ..character()
        };

        let id = store.create(profile, &saved).unwrap();
        saved.id = id;
        assert_ne!(id, 999);
        assert_eq!(store.load(profile, id).unwrap(), Some(saved.clone()));

        saved.base.atk += 1;
        saved.gear[1] = saved.bag[0].take();
        saved.heals = 0;
        store.save(&saved).unwrap();
        assert_eq!(store.load(profile, id).unwrap(), Some(saved.clone()));
        assert_eq!(
            store.list(profile).unwrap(),
            [CharacterSummary {
                id,
                class: saved.class,
                base: saved.base,
                gear: saved.gear,
                rounds_cleared: 7,
                level: 7,
            }]
        );
    }

    #[test]
    fn data_survives_a_reopen() {
        let (dir, store, profile) = open();
        let id = store.create(profile, &character()).unwrap();
        let dead = store.create(profile, &character()).unwrap();
        store.bury(&death(dead)).unwrap();
        drop(store.clone());
        drop(store);

        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.profile("owner").unwrap(), profile);
        assert_eq!(
            store.load(profile, id).unwrap(),
            Some(Character { id, ..character() })
        );
        assert_eq!(ids(&store, profile), [id]);
    }

    #[test]
    fn a_character_saved_before_levels_is_a_newcomer() {
        let (dir, store, profile) = open();
        let mut state = serde_json::to_value(character()).unwrap();
        let fields = state.as_object_mut().unwrap();
        assert!(fields.remove("level").is_some() && fields.remove("xp").is_some());
        let db = raw(&dir);
        db.execute(
            "INSERT INTO characters (profile_id, state, created_at) VALUES (?1, ?2, 0)",
            params![profile, state.to_string()],
        )
        .unwrap();

        let id = db.last_insert_rowid();
        let loaded = store.load(profile, id).unwrap().unwrap();
        assert_eq!((loaded.level, loaded.xp), (1, 0));
    }

    #[test]
    fn open_creates_missing_directories() {
        let dir = tempdir().unwrap();
        let nested = dir.path().join("a").join("b");
        Store::open(&nested).unwrap();
        assert!(nested.join("forgotten-toys.sqlite").is_file());
    }

    #[test]
    fn a_folder_in_use_is_left_alone() {
        let dir = tempdir().unwrap();
        let other = File::open(dir.path()).unwrap();
        other.try_lock().unwrap();
        let error = Store::open(dir.path()).err().expect("the folder is in use");
        let folder = dir.path().to_str().unwrap();
        assert!(error.to_string().contains(folder), "{error:#}");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);

        drop(other);
        Store::open(dir.path()).unwrap();
    }

    #[test]
    fn fifth_living_character_is_refused() {
        let (_dir, store, profile) = open();
        let living: Vec<CharacterId> = (0..MAX_CHARACTERS)
            .map(|_| store.create(profile, &character()).unwrap())
            .collect();
        assert_eq!(living.len(), 4);
        assert!(matches!(
            store.create(profile, &character()),
            Err(CreateError::Limit)
        ));

        let other = store.profile("guest").unwrap();
        store.create(other, &character()).unwrap();

        store.bury(&death(living[0])).unwrap();
        store.create(profile, &character()).unwrap();
        assert!(matches!(
            store.create(profile, &character()),
            Err(CreateError::Limit)
        ));
    }

    #[test]
    fn dead_character_cannot_be_saved_or_loaded() {
        let (_dir, store, profile) = open();
        let id = store.create(profile, &character()).unwrap();
        store.bury(&death(id)).unwrap();

        let stale = Character { id, ..character() };
        assert!(matches!(store.save(&stale), Err(SaveError::Dead)));
        assert_eq!(store.load(profile, id).unwrap(), None);
        assert_eq!(ids(&store, profile), [] as [CharacterId; 0]);
    }

    #[test]
    fn second_burial_is_refused_and_keeps_the_first() {
        let (dir, store, profile) = open();
        let id = store.create(profile, &character()).unwrap();
        store.bury(&death(id)).unwrap();

        let again = DeathRecord {
            rounds: 9,
            at: UNIX_EPOCH + Duration::from_secs(1_800_000_000),
            ..death(id)
        };
        assert!(matches!(store.bury(&again), Err(SaveError::Dead)));

        let (died_at, record): (i64, String) = raw(&dir)
            .query_row(
                "SELECT died_at, death FROM characters WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(died_at, 1_700_000_000);
        let record: serde_json::Value = serde_json::from_str(&record).unwrap();
        assert_eq!(
            record,
            serde_json::json!({
                "killer": "clockwork_mouse",
                "rounds": 2,
                "level": 7,
                "gear": [{ "uid": 1, "def": "rifle" }, null, null, null],
            })
        );
    }

    #[test]
    fn unknown_character_is_missing() {
        let (_dir, store, profile) = open();
        let nobody = Character {
            id: 42,
            ..character()
        };
        assert!(matches!(store.save(&nobody), Err(SaveError::Missing)));
        assert!(matches!(store.bury(&death(42)), Err(SaveError::Missing)));
        assert_eq!(store.load(profile, 42).unwrap(), None);
    }

    #[test]
    fn foreign_profile_cannot_load() {
        let (_dir, store, profile) = open();
        let id = store.create(profile, &character()).unwrap();
        let other = store.profile("guest").unwrap();
        assert_ne!(other, profile);
        assert_eq!(store.load(other, id).unwrap(), None);
        assert_eq!(ids(&store, other), [] as [CharacterId; 0]);
    }

    #[test]
    fn corrupt_row_is_skipped_by_list_and_named_by_load() {
        let (dir, store, profile) = open();
        let broken = store.create(profile, &character()).unwrap();
        let blob = store.create(profile, &character()).unwrap();
        let sound = store.create(profile, &character()).unwrap();
        let db = raw(&dir);
        db.execute(
            "UPDATE characters SET state = '{oops' WHERE id = ?1",
            [broken],
        )
        .unwrap();
        db.execute("UPDATE characters SET state = x'00' WHERE id = ?1", [blob])
            .unwrap();

        assert_eq!(ids(&store, profile), [sound]);
        for id in [broken, blob] {
            let error = store.load(profile, id).unwrap_err().to_string();
            assert!(error.contains(&format!("character {id}")), "{error}");
        }
        let kept: String = db
            .query_row(
                "SELECT state FROM characters WHERE id = ?1",
                [broken],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(kept, "{oops");
    }

    #[test]
    fn newer_database_is_refused_and_left_alone() {
        let (dir, store, _) = open();
        drop(store);
        raw(&dir).pragma_update(None, "user_version", 2).unwrap();

        let error = Store::open(dir.path()).err().unwrap();
        assert!(format!("{error:#}").contains("newer"), "{error:#}");
        let version: i64 = raw(&dir)
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 2);
    }

    #[test]
    fn keeps_seven_daily_backups() {
        let (dir, store, profile) = open();
        let backups = dir.path().join("backups");
        fs::create_dir(&backups).unwrap();
        let foreign = [
            "forgotten-toys-2000-01-01.sqlite.bak",
            "forgotten-toys-old.sqlite",
            "notes.txt",
        ];
        for name in foreign {
            fs::write(backups.join(name), "mine").unwrap();
        }
        // Left by a server killed halfway through a backup.
        fs::write(backups.join("forgotten-toys.sqlite.tmp"), "half").unwrap();

        // 2027-01-01 00:00:00 UTC.
        let first = UNIX_EPOCH + Duration::from_secs(1_798_761_600);
        let mut newest = 0;
        for day in 0..9 {
            newest = store.create(profile, &character()).unwrap();
            let now = first + Duration::from_secs(day * 86_400);
            assert!(store.backup_if_due(now).unwrap());
            assert!(
                !store
                    .backup_if_due(now + Duration::from_secs(86_399))
                    .unwrap()
            );
            store.bury(&death(newest)).unwrap();
        }

        let mut names: Vec<String> = fs::read_dir(&backups)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        let mut expected: Vec<String> = (3..=9)
            .map(|day| format!("forgotten-toys-2027-01-0{day}.sqlite"))
            .chain(foreign.map(str::to_owned))
            .collect();
        expected.sort();
        assert_eq!(names, expected);

        let restored = tempdir().unwrap();
        fs::copy(
            backups.join("forgotten-toys-2027-01-09.sqlite"),
            restored.path().join("forgotten-toys.sqlite"),
        )
        .unwrap();
        let copy = Store::open(restored.path()).unwrap();
        assert_eq!(
            copy.load(profile, newest).unwrap(),
            Some(Character {
                id: newest,
                ..character()
            })
        );
    }

    #[test]
    fn a_new_backup_survives_copies_dated_in_the_future() {
        let (dir, store, _) = open();
        let backups = dir.path().join("backups");
        fs::create_dir(&backups).unwrap();
        for day in 1..=7 {
            fs::write(
                backups.join(format!("forgotten-toys-2099-01-0{day}.sqlite")),
                "",
            )
            .unwrap();
        }

        // 2027-01-01 00:00:00 UTC.
        let now = UNIX_EPOCH + Duration::from_secs(1_798_761_600);
        assert!(store.backup_if_due(now).unwrap());
        assert!(backups.join("forgotten-toys-2027-01-01.sqlite").is_file());
        assert_eq!(fs::read_dir(&backups).unwrap().count(), BACKUPS_KEPT);
    }

    #[test]
    fn migrating_a_database_that_is_already_up_to_date_changes_nothing() {
        let (dir, store, profile) = open();
        let id = store.create(profile, &character()).unwrap();
        // Another process that saw the old version while the first one was migrating.
        migrate(&mut raw(&dir)).unwrap();
        assert_eq!(ids(&store, profile), [id]);
    }

    #[test]
    fn writes_are_set_up_to_survive_a_power_cut() {
        let dir = tempdir().unwrap();
        let db = open_database(dir.path()).unwrap();
        let number = |name| -> i64 { db.pragma_query_value(None, name, |row| row.get(0)).unwrap() };
        let mode: String = db
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        // 2 is FULL.
        assert_eq!(number("synchronous"), 2);
        assert_eq!(number("fullfsync"), 1);
        assert_eq!(number("checkpoint_fullfsync"), 1);
    }

    #[test]
    fn storage_errors_tell_their_cause_once() {
        for error in [
            anyhow::Error::from(SaveError::Storage(anyhow!("disk full"))),
            anyhow::Error::from(CreateError::Storage(anyhow!("disk full"))),
        ] {
            assert_eq!(format!("{error:#}"), "storage failed: disk full");
        }
    }
}
