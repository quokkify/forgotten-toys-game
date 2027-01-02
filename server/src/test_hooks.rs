//! What tests may change about the game. A server that people play on is built without any of it.

use std::fs;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, ensure};
use protocol::{ClientMsg, Held, PackInfo, PackKind, PackPart, PackParts};
use sim::defs::Bundle;
use sim::world::WorldKind;

use crate::{PONG_LIMIT, ServerConfig};

/// The content that the game comes with.
pub const SHIPPED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../data");
/// The same with a balance that only tests have: that of the game may change at any time.
pub const FIXED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../content/tests/data");

#[derive(Debug, Clone)]
pub struct TestHooks {
    /// The profiles whose characters nothing hurts.
    pub invulnerable: Vec<String>,
    /// For the health of all enemies. Each of them keeps at least one point.
    pub hp_mul: f32,
    /// For the time before a round and for the one after it, in which the loot lies there.
    pub pause_mul: f32,
    /// How long a client may leave the pings unanswered.
    pub pong_limit: Duration,
}

impl Default for TestHooks {
    /// The game as it is.
    fn default() -> Self {
        Self {
            invulnerable: Vec::new(),
            hp_mul: 1.0,
            pause_mul: 1.0,
            pong_limit: PONG_LIMIT,
        }
    }
}

impl TestHooks {
    /// The clients are told the same, so nobody is surprised.
    pub(crate) fn change(&self, mut bundle: Bundle) -> Bundle {
        for enemy in bundle.content.enemies.values_mut() {
            enemy.hp = ((enemy.hp as f32 * self.hp_mul).round() as u32).max(1);
        }
        let arena = &mut bundle.content.rules.arena;
        arena.countdown *= self.pause_mul;
        arena.loot_pause *= self.pause_mul;
        bundle
    }
}

impl ServerConfig {
    /// On any port that is free, and otherwise the way it is for players.
    pub fn for_test(data_dir: &Path, content_dir: &Path) -> Self {
        Self {
            bind: ([127, 0, 0, 1], 0).into(),
            data_dir: data_dir.to_owned(),
            content_dir: content_dir.to_owned(),
            web_dir: None,
            exit_when_idle: None,
            dev: false,
            bench: false,
            test: TestHooks::default(),
        }
    }
}

/// The content on its way to a client that a test plays. Like the game, it wants one pack after
/// another, and confirms each. Those that it needs to be shown its characters come first.
#[derive(Default)]
pub struct Download {
    held: Option<Held>,
    parts: PackParts,
}

impl Download {
    /// Returns what the client has to send when it is told of `list`.
    pub fn begin(&mut self, list: Vec<PackInfo>) -> Option<ClientMsg> {
        let held = Held::new(list).expect("the list is sound");
        want_next(self.held.insert(held))
    }

    /// Returns what the client has to send, and with the last part of the last pack the list and what
    /// its packs make up.
    pub fn add(&mut self, part: PackPart) -> (Vec<ClientMsg>, Option<(Vec<PackInfo>, Bundle)>) {
        let Some((hash, packed)) = self.parts.add(part).expect("the part fits") else {
            return (Vec::new(), None);
        };
        let held = self.held.as_mut().expect("the list comes first");
        held.add(&packed).expect("the pack is sound");
        let have = ClientMsg::Have(hash);
        match want_next(held) {
            Some(want) => (vec![have, want], None),
            None => {
                let bundle = held.bundle().expect("every pack is there");
                (vec![have], Some((held.list().to_vec(), bundle)))
            }
        }
    }
}

/// `None` if every pack is there.
fn want_next(held: &Held) -> Option<ClientMsg> {
    let is_for_later =
        |kind: &PackKind| matches!(kind, PackKind::Map(map) if map != WorldKind::Town.map());
    let missing = held.list().iter().filter(|info| !held.has(&info.kind));
    // The list has the numbers first.
    let next = missing.min_by_key(|info| is_for_later(&info.kind))?;
    Some(ClientMsg::Want(next.hash))
}

/// Puts a copy of `content` into `dir` and replaces some texts: each edit is a file, what it says and
/// what it is to say.
pub fn copy_content(content: &str, dir: &Path, edits: &[(&str, &str, &str)]) -> anyhow::Result<()> {
    copy(Path::new(content), dir)?;
    for (file, from, to) in edits {
        edit_content(dir, file, from, to)?;
    }
    Ok(())
}

fn copy(from: &Path, to: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Replaces the first `from` in `file`, which has to be there.
pub fn edit_content(dir: &Path, file: &str, from: &str, to: &str) -> anyhow::Result<()> {
    let path = dir.join(file);
    let text = fs::read_to_string(&path).with_context(|| format!("cannot read {file}"))?;
    ensure!(text.contains(from), "{file} has no {from:?}");
    Ok(fs::write(path, text.replacen(from, to, 1))?)
}

/// Removes the detailed pictures, which take long to pack and to send, except for those of `kept`.
/// The small ones take their place.
pub fn drop_pictures(dir: &Path, kept: &[&str]) -> anyhow::Result<()> {
    for entry in fs::read_dir(dir.join("sprites"))? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.contains('@') && !kept.contains(&&*name) {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}
