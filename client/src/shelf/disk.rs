//! The shelf of the app and the bot: a folder with one file for every pack.

use std::collections::VecDeque;
use std::fs::{self, DirEntry};
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::process;

use directories::ProjectDirs;
use protocol::{MAX_CONTENT, PackHash};
use tokio_tungstenite::tungstenite::http::Uri;

use super::Shelf;

/// What the name of a file ends with until all of it is there.
const UNFINISHED: &str = ".new";

/// It reads and writes at once: for a pack of 2 MB, that takes about a millisecond. Nothing waits until
/// the bytes are on the disk itself. If the power fails before that, the pack is downloaded again.
pub struct DiskShelf {
    dir: PathBuf,
    /// How many bytes all packs together may have.
    limit: u64,
    /// The questions that `poll` has still to answer.
    looks: VecDeque<PackHash>,
    /// Whether the log already has that something is wrong.
    has_failed: bool,
}

impl DiskShelf {
    /// `dir` is the folder of one server. It is made when the first pack is put.
    pub fn new(dir: PathBuf) -> Self {
        Self::with_limit(dir, MAX_CONTENT as u64)
    }

    fn with_limit(dir: PathBuf, limit: u64) -> Self {
        Self {
            dir,
            limit,
            looks: VecDeque::new(),
            has_failed: false,
        }
    }

    /// The one in the player's folder for caches. `None` if there is no such folder, or `url` is none.
    pub fn of_server(url: &str) -> Option<Self> {
        let url: Uri = url.parse().ok()?;
        let (host, port) = (url.host()?, url.port_u16().unwrap_or(80));
        let dirs = ProjectDirs::from("", "", "forgotten-toys")?;
        let packs = dirs.cache_dir().join("packs");
        Some(Self::new(packs.join(format!("{host}_{port}"))))
    }

    fn file(&self, hash: PackHash) -> PathBuf {
        self.dir.join(hash.to_string())
    }

    fn read(&self, hash: PackHash) -> io::Result<Option<Vec<u8>>> {
        let file = self.file(hash);
        let bytes = match fs::metadata(&file) {
            Ok(about) => about.len(),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if bytes > self.limit {
            return Err(ErrorKind::FileTooLarge.into());
        }
        fs::read(file).map(Some)
    }

    fn write(&self, hash: PackHash, packed: &[u8]) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        self.make_room(hash, packed.len() as u64)?;
        // Another game may be writing the same pack.
        let unfinished = format!("{hash}.{}{UNFINISHED}", process::id());
        let unfinished = self.dir.join(unfinished);
        let written = fs::write(&unfinished, packed);
        let done = written.and_then(|()| fs::rename(&unfinished, self.file(hash)));
        if done.is_err() {
            // On a full disk, what is there of it takes up room. If this fails too, `keep` removes it.
            let _ = fs::remove_file(unfinished);
        }
        done
    }

    /// Removes the oldest packs until one of so many bytes fits in.
    fn make_room(&self, hash: PackHash, bytes: u64) -> io::Result<()> {
        let mut others = Vec::new();
        for entry in self.entries()? {
            // The new file takes the place of the old one.
            if entry.file_name() != *hash.to_string() {
                let about = entry.metadata()?;
                others.push((about.modified()?, about.len(), entry.path()));
            }
        }
        others.sort();
        let mut total = bytes + others.iter().map(|(_, bytes, _)| bytes).sum::<u64>();
        for (_, bytes, file) in others {
            if total <= self.limit {
                break;
            }
            fs::remove_file(file)?;
            total -= bytes;
        }
        Ok(())
    }

    fn forget_others(&self, hashes: &[PackHash]) -> io::Result<()> {
        let kept = Vec::from_iter(hashes.iter().map(PackHash::to_string));
        for entry in self.entries()? {
            if !kept.iter().any(|name| entry.file_name() == **name) {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }

    /// The files of packs, whole or not. Nothing else in the folder is touched.
    fn entries(&self) -> io::Result<Vec<DirEntry>> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            // Nothing has been put yet.
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut ours = Vec::new();
        for entry in entries {
            let entry = entry?;
            if entry.file_name().to_str().is_some_and(is_ours) && entry.file_type()?.is_file() {
                ours.push(entry);
            }
        }
        Ok(ours)
    }

    /// Only the first failure gets a line in the log. Each of them costs no more than a download, and a
    /// folder that is of no use would fail with every pack.
    fn note<T>(&mut self, done: io::Result<T>) -> Option<T> {
        match done {
            Ok(done) => return Some(done),
            Err(error) if !self.has_failed => {
                self.has_failed = true;
                log::warn!("cannot keep packs in {}: {error}", self.dir.display());
            }
            Err(_) => {}
        }
        None
    }
}

/// Whether a file of this name is a pack, or what is there of one.
fn is_ours(name: &str) -> bool {
    let unfinished = name.strip_suffix(UNFINISHED);
    let hash = match unfinished.and_then(|name| name.split_once('.')) {
        Some((hash, _)) => hash,
        None => name,
    };
    hash.len() == 64 && hash.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

impl Shelf for DiskShelf {
    fn look(&mut self, hash: PackHash) {
        self.looks.push_back(hash);
    }

    fn put(&mut self, hash: PackHash, packed: Vec<u8>) {
        let done = self.write(hash, &packed);
        self.note(done);
    }

    fn keep(&mut self, hashes: &[PackHash]) {
        let done = self.forget_others(hashes);
        self.note(done);
    }

    fn poll(&mut self) -> Option<(PackHash, Option<Vec<u8>>)> {
        let hash = self.looks.pop_front()?;
        let packed = self.read(hash);
        Some((hash, self.note(packed).flatten()))
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::path::Path;
    use std::sync::Mutex;
    use std::time::{Duration, SystemTime};

    use log::{LevelFilter, Log, Metadata, Record};
    use tempfile::tempdir;

    use super::*;

    const BYTES: usize = 100;

    fn pack(byte: u8) -> (PackHash, Vec<u8>) {
        let packed = vec![byte; BYTES];
        (PackHash::of(&packed), packed)
    }

    fn found(shelf: &mut DiskShelf, hash: PackHash) -> Option<Vec<u8>> {
        shelf.look(hash);
        let (answered, packed) = shelf.poll().expect("no answer");
        assert_eq!(answered, hash);
        assert!(shelf.poll().is_none(), "two answers");
        packed
    }

    fn names(dir: &Path) -> Vec<String> {
        let entries = fs::read_dir(dir).unwrap();
        let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        let mut names = Vec::from_iter(names);
        names.sort();
        names
    }

    #[test]
    fn a_pack_comes_back_as_it_was_put() {
        let temp = tempdir().unwrap();
        // Nobody has made the folder yet.
        let dir = temp.path().join("packs").join("server");
        let ((a, packed), (b, other)) = (pack(1), pack(2));
        let mut shelf = DiskShelf::new(dir.clone());
        shelf.keep(&[a, b]);
        assert_eq!(found(&mut shelf, a), None);
        assert!(!dir.exists());
        assert!(!shelf.has_failed, "nothing is wrong with a first start");

        shelf.put(a, packed.clone());
        shelf.put(b, other.clone());
        for shelf in [&mut shelf, &mut DiskShelf::new(dir.clone())] {
            assert_eq!(found(shelf, a), Some(packed.clone()));
            assert_eq!(found(shelf, b), Some(other.clone()));
        }
        let mut expected = [a.to_string(), b.to_string()];
        expected.sort();
        assert_eq!(names(&dir), expected, "something else is left");

        // The client has found that one is damaged, and the server has sent it again.
        fs::write(dir.join(a.to_string()), "half").unwrap();
        assert_eq!(found(&mut shelf, a), Some(b"half".to_vec()));
        shelf.put(a, packed.clone());
        assert_eq!(found(&mut shelf, a), Some(packed));
    }

    #[test]
    fn what_is_not_kept_is_forgotten() {
        let temp = tempdir().unwrap();
        let dir = temp.path().join("server");
        let ((a, packed), (b, other)) = (pack(1), pack(2));
        let mut shelf = DiskShelf::new(dir.clone());
        shelf.put(a, packed.clone());
        shelf.put(b, other);
        // The game has ended while it was writing.
        fs::write(dir.join(format!("{b}.17.new")), "half").unwrap();
        // These are not from a shelf.
        let foreign = [
            "notes".to_owned(),
            "settings.ron.new".to_owned(),
            format!("{b}.txt"),
            format!("{b}0"),
            b.to_string().replace(|c: char| c.is_ascii_digit(), "x"),
        ];
        for name in &foreign {
            fs::write(dir.join(name), "mine").unwrap();
        }
        let (folder, outside) = (pack(3).0.to_string(), temp.path().join(b.to_string()));
        fs::create_dir(dir.join(&folder)).unwrap();
        fs::write(&outside, "mine").unwrap();

        shelf.keep(&[a]);
        assert_eq!(found(&mut shelf, a), Some(packed));
        assert_eq!(found(&mut shelf, b), None);
        let mut expected = Vec::from(foreign);
        expected.extend([a.to_string(), folder]);
        expected.sort();
        assert_eq!(names(&dir), expected);
        assert!(outside.exists());
        assert!(!shelf.has_failed, "it has tried to remove the folder");
    }

    #[test]
    fn the_shelf_of_a_server_never_holds_more_than_allowed() {
        let temp = tempdir().unwrap();
        let mut shelf = DiskShelf::with_limit(temp.path().to_owned(), 3 * BYTES as u64);
        let packs = [pack(1), pack(2), pack(3), pack(4)];
        // The second is the oldest.
        for ((hash, packed), age) in packs.iter().zip([20, 30, 10]) {
            shelf.put(*hash, packed.clone());
            let file = temp.path().join(hash.to_string());
            let file = File::options().write(true).open(file).unwrap();
            let put_at = SystemTime::now() - Duration::from_secs(age);
            file.set_modified(put_at).unwrap();
        }
        let has = |shelf: &mut DiskShelf| {
            packs
                .each_ref()
                .map(|(hash, _)| found(shelf, *hash).is_some())
        };
        assert_eq!(has(&mut shelf), [true, true, true, false]);
        // One that is there already takes no more room.
        shelf.put(packs[0].0, packs[0].1.clone());
        assert_eq!(has(&mut shelf), [true, true, true, false]);
        shelf.put(packs[3].0, packs[3].1.clone());
        assert_eq!(has(&mut shelf), [true, false, true, true]);
    }

    /// Of all tests that run at the same time.
    static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    struct Logger;

    impl Log for Logger {
        fn enabled(&self, _: &Metadata) -> bool {
            true
        }

        fn log(&self, record: &Record) {
            LOGGED.lock().unwrap().push(record.args().to_string());
        }

        fn flush(&self) {}
    }

    #[test]
    fn a_folder_that_cannot_be_written_is_no_shelf() {
        log::set_logger(&Logger).unwrap();
        log::set_max_level(LevelFilter::Warn);
        let temp = tempdir().unwrap();
        let dir = temp.path().join("server");
        fs::write(&dir, "a file").unwrap();
        let mut shelf = DiskShelf::new(dir.clone());
        let (hash, packed) = pack(1);
        for _ in 0..2 {
            shelf.keep(&[hash]);
            shelf.put(hash, packed.clone());
            assert_eq!(found(&mut shelf, hash), None);
        }
        assert_eq!(fs::read(&dir).unwrap(), b"a file");
        let logged = LOGGED.lock().unwrap().clone();
        let about_it = |line: &&String| line.contains(&*dir.to_string_lossy());
        assert_eq!(logged.iter().filter(about_it).count(), 1, "{logged:?}");
    }

    /// The client waits for every answer before it asks the server.
    #[cfg(unix)]
    #[test]
    fn what_cannot_be_read_is_not_there() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempdir().unwrap();
        let mut shelf = DiskShelf::new(temp.path().to_owned());
        let packs = [pack(1), pack(2)];
        for (hash, packed) in &packs {
            shelf.put(*hash, packed.clone());
        }
        let allow = |mode| {
            let mode = fs::Permissions::from_mode(mode);
            fs::set_permissions(temp.path(), mode).unwrap();
        };
        let mut answers = || {
            for (hash, _) in &packs {
                shelf.look(*hash);
            }
            let answers = packs.each_ref().map(|_| shelf.poll().expect("no answer"));
            assert!(shelf.poll().is_none(), "too many answers");
            answers
        };
        // That does not stop the administrator of the system, so this is no test for them.
        allow(0);
        let unread = answers();
        allow(0o700);
        assert_eq!(unread, packs.each_ref().map(|(hash, _)| (*hash, None)));
        let there = packs
            .each_ref()
            .map(|(hash, packed)| (*hash, Some(packed.clone())));
        assert_eq!(answers(), there);
        // A folder is no file either, whoever reads it.
        let file = temp.path().join(packs[0].0.to_string());
        fs::remove_file(&file).unwrap();
        fs::create_dir(file).unwrap();
        assert_eq!(answers()[0], (packs[0].0, None));
        // Nor can a file take its place. Nothing else is left of the attempt.
        shelf.put(packs[0].0, packs[0].1.clone());
        assert_eq!(names(temp.path()).len(), packs.len());
    }

    #[test]
    fn a_file_that_is_too_long_is_not_read() {
        let temp = tempdir().unwrap();
        let (hash, packed) = pack(1);
        let mut shelf = DiskShelf::with_limit(temp.path().to_owned(), BYTES as u64);
        shelf.put(hash, packed.clone());
        assert_eq!(found(&mut shelf, hash), Some(packed.clone()));
        let file = temp.path().join(hash.to_string());
        fs::write(file, [1; BYTES + 1]).unwrap();
        assert_eq!(found(&mut shelf, hash), None);
        // It does not stay that way.
        shelf.put(hash, packed.clone());
        assert_eq!(found(&mut shelf, hash), Some(packed));
    }

    #[test]
    fn every_server_has_a_folder_of_its_own() {
        let dir = |url| DiskShelf::of_server(url).map(|shelf| shelf.dir);
        let here = dir("ws://127.0.0.1:7777/ws").unwrap();
        assert!(here.ends_with("packs/127.0.0.1_7777"), "{here:?}");
        let named = dir("ws://toys.example/ws").unwrap();
        assert!(named.ends_with("packs/toys.example_80"), "{named:?}");
        assert_eq!(here.parent(), named.parent());
        assert_eq!(dir("not a url"), None);
    }
}
