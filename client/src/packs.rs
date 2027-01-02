//! What a client has of the content, and what it has to get next: from its shelf if it can, or else from
//! the server. Nothing is sent or stored here, only written down for those who do.

use std::collections::{BTreeMap, BTreeSet};
use std::mem;

use protocol::{
    ClientMsg, DecodeError, Held, PackError, PackHash, PackInfo, PackKind, PackPart, PackParts,
    PartError,
};
use sim::defs::Bundle;
use sim::world::WorldKind;

const TOWN: &str = WorldKind::Town.map();

/// What a client wants done on its shelf, where packs stay between connections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShelfAsk {
    /// `Client::on_shelf` takes the answer.
    Look(PackHash),
    Put(PackHash, Vec<u8>),
    /// Forget everything else of this server.
    Keep(Vec<PackHash>),
}

/// How far a pack of the list is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The shelf has still to say whether it has the pack.
    Sought,
    Missing,
    /// The server has been asked for it.
    Wanted,
    /// The server has still to be told.
    Here,
    Confirmed,
}

/// Where the character is. That decides which map is needed first.
#[derive(Debug, Default)]
pub(crate) enum Place {
    /// In no world, and on the way to none.
    #[default]
    Nowhere,
    /// In the world of this map.
    In(String),
    /// The server lets it into the world of this map as soon as the client has confirmed the map.
    Before(String),
}

impl Place {
    /// The pack with the lowest number comes first. `None` if it has to wait until the character is
    /// elsewhere: in a fight, its parts would hold up the snapshots.
    fn turn(&self, kind: &PackKind) -> Option<u8> {
        let map = match kind {
            PackKind::Numbers => return Some(0),
            PackKind::Common => return Some(1),
            PackKind::Map(map) => map,
        };
        match self {
            Self::In(here) | Self::Before(here) if here == map => Some(2),
            _ if map == TOWN => Some(3),
            Self::Nowhere => Some(4),
            Self::In(here) if here == TOWN => Some(4),
            Self::In(_) | Self::Before(_) => None,
        }
    }
}

#[derive(Default)]
pub(crate) struct Packs {
    /// What is there of the last list. It outlives the connection, so that only what has changed is
    /// needed from the next one.
    held: Option<Held>,
    /// Of every pack on the list. Empty until the connection has brought one.
    steps: BTreeMap<PackHash, Step>,
    place: Place,
    /// Of the packs that are not whole yet. One that is urgent may come between the parts of another.
    parts: BTreeMap<PackHash, PackParts>,
    /// The packs of this list and the last one that this connection has asked for. One of the last list
    /// may come after this one.
    asked: BTreeSet<PackHash>,
    /// How many packs this connection has asked for.
    wanted: u32,
    /// Whether `held` has more than the last `news`.
    has_news: bool,
    /// What the next frame has to send.
    pub messages: Vec<ClientMsg>,
    pub shelf_asks: Vec<ShelfAsk>,
}

impl Packs {
    /// Only whole packs outlive the connection.
    pub fn on_end(&mut self) {
        *self = Self {
            held: self.held.take(),
            has_news: self.has_news,
            shelf_asks: mem::take(&mut self.shelf_asks),
            ..Self::default()
        };
    }

    pub fn on_list(&mut self, list: Vec<PackInfo>) -> Result<(), PackError> {
        let held = match self.held.take() {
            Some(held) => held.renew(list)?,
            None => Held::new(list)?,
        };
        // Not sent yet, so it is about an older list.
        self.messages.clear();
        // The same, except for what has come from the server already.
        self.shelf_asks
            .retain(|ask| matches!(ask, ShelfAsk::Put(..)));
        // The server sends nothing more of that one. A pack that this one names too comes again from its
        // beginning.
        self.parts.clear();
        // Content may be edited for hours, and every time all packs that were asked for may be new.
        let last = mem::take(&mut self.steps);
        let is_listed = |hash| held.list().iter().any(|info| info.hash == hash);
        self.asked
            .retain(|hash| last.contains_key(hash) || is_listed(*hash));
        let hashes = held.list().iter().map(|info| info.hash);
        self.shelf_asks.push(ShelfAsk::Keep(hashes.collect()));
        for PackInfo { kind, hash, .. } in held.list() {
            let step = match held.has(kind) {
                true => Step::Here,
                false => {
                    self.shelf_asks.push(ShelfAsk::Look(*hash));
                    Step::Sought
                }
            };
            self.steps.insert(*hash, step);
        }
        self.held = Some(held);
        self.go_on();
        Ok(())
    }

    /// The shelf has `packed` for this hash, or nothing.
    pub fn on_shelf(&mut self, hash: PackHash, packed: Option<Vec<u8>>) {
        // Meanwhile, there may be another list, or the server has brought the pack.
        if self.steps.get(&hash) != Some(&Step::Sought) {
            return;
        }
        let is_here = packed.is_some_and(|packed| self.take_from_shelf(hash, &packed));
        let step = if is_here { Step::Here } else { Step::Missing };
        self.advance(hash, step);
        self.go_on();
    }

    fn take_from_shelf(&mut self, hash: PackHash, packed: &[u8]) -> bool {
        // `Held` would take any pack of the list.
        if PackHash::of(packed) != hash {
            log::warn!("the pack {hash} is damaged on the shelf");
            return false;
        }
        let Some(held) = &mut self.held else {
            return false;
        };
        // The server will send the same, and then the player learns of it.
        let added = held.add(packed);
        if let Err(error) = &added {
            log::warn!("the pack {hash} of the shelf is of no use: {error}");
        }
        added.is_ok()
    }

    pub fn on_part(&mut self, part: PackPart) -> Result<(), DecodeError> {
        let hash = part.pack;
        if !self.asked.contains(&hash) {
            return Err(PartError::OtherPack.into());
        }
        let Some(held) = &mut self.held else {
            return Ok(());
        };
        let info = held.list().iter().find(|info| info.hash == hash);
        // One of an older list is of no use any more, and one that is there is not needed again.
        let Some(info) = info.filter(|info| !held.has(&info.kind)) else {
            return Ok(());
        };
        let (total, listed) = (part.total, info.bytes);
        if total != listed {
            return Err(PartError::NotAsListed { total, listed }.into());
        }
        let Some((hash, packed)) = self.parts.entry(hash).or_default().add(part)? else {
            return Ok(());
        };
        held.add(&packed)?;
        self.shelf_asks.push(ShelfAsk::Put(hash, packed));
        self.advance(hash, Step::Here);
        self.go_on();
        Ok(())
    }

    fn advance(&mut self, hash: PackHash, step: Step) {
        self.steps.insert(hash, step);
        if step == Step::Here {
            self.parts.remove(&hash);
            self.has_news = true;
        }
    }

    pub fn go_to(&mut self, place: Place) {
        self.place = place;
        self.go_on();
    }

    /// The server waits until this map is confirmed, perhaps for the second time.
    pub fn await_map(&mut self, map: String) {
        self.place = Place::Before(map.clone());
        match self.awaited() {
            Some(hash) => {
                if let Some(step @ Step::Confirmed) = self.steps.get_mut(&hash) {
                    *step = Step::Here;
                }
            }
            // The player sees only that it does not go on.
            None => log::warn!("the server waits for {map:?}, but that map is not on its list"),
        }
        self.go_on();
    }

    fn awaited(&self) -> Option<PackHash> {
        let Place::Before(map) = &self.place else {
            return None;
        };
        let kind = PackKind::Map(map.clone());
        let mut list = self.held.as_ref()?.list().iter();
        Some(list.find(|info| info.kind == kind)?.hash)
    }

    /// How much of the awaited map is there. `None` if none is awaited.
    pub fn percent(&self) -> Option<u8> {
        let hash = self.awaited()?;
        if let Some(Step::Here | Step::Confirmed) = self.steps.get(&hash) {
            return Some(100);
        }
        let progress = self.parts.get(&hash).and_then(PackParts::progress);
        Some(progress.map_or(0, |(known, total)| (known * 100 / total) as u8))
    }

    /// Of packs, not of questions.
    pub fn wanted(&self) -> u32 {
        self.wanted
    }

    /// Whether nothing is missing that the character needs where it is or in the town, to which it may
    /// have to go at any time.
    pub fn is_up_to_date(&self) -> bool {
        self.is_ready() && self.has_map(TOWN)
    }

    /// The content with everything that is there, if anything is new since the last time. What is there
    /// of it does not count before the character can go on with it where it is.
    pub fn news(&mut self) -> Option<Bundle> {
        if !self.has_news || !self.is_ready() {
            return None;
        }
        self.has_news = false;
        self.held.as_ref()?.bundle()
    }

    fn is_ready(&self) -> bool {
        let has = |kind| self.held.as_ref().is_some_and(|held| held.has(kind));
        let map = match &self.place {
            Place::In(map) | Place::Before(map) => map,
            Place::Nowhere => TOWN,
        };
        // What is known from the last connection may be out of date.
        let is_listed = !self.steps.is_empty();
        is_listed && has(&PackKind::Numbers) && has(&PackKind::Common) && self.has_map(map)
    }

    fn has_map(&self, map: &str) -> bool {
        let kind = PackKind::Map(map.to_owned());
        self.held.as_ref().is_some_and(|held| held.has(&kind))
    }

    /// Confirms what is there, and asks for what is needed next.
    fn go_on(&mut self) {
        let Some(held) = &self.held else {
            return;
        };
        // Before that, nobody knows whether anything is wrong with the others.
        if held.has(&PackKind::Numbers) {
            for PackInfo { hash, .. } in held.list() {
                if let Some(step @ Step::Here) = self.steps.get_mut(hash) {
                    *step = Step::Confirmed;
                    self.messages.push(ClientMsg::Have(*hash));
                }
            }
        }
        let missing = held.list().iter().filter(|info| !held.has(&info.kind));
        let turns = missing.filter_map(|info| Some((self.place.turn(&info.kind)?, info.hash)));
        let next = turns.min_by_key(|(turn, _)| *turn);
        if let Some((_, hash)) = next
            && let Some(step @ Step::Missing) = self.steps.get_mut(&hash)
        {
            *step = Step::Wanted;
            self.wanted += u32::from(self.asked.insert(hash));
            self.messages.push(ClientMsg::Want(hash));
        }
    }
}

#[cfg(test)]
mod tests {
    use protocol::{Pack, cut};

    use super::*;
    use crate::logged;

    fn list(packs: &[Pack]) -> Vec<PackInfo> {
        packs.iter().map(|pack| pack.info.clone()).collect()
    }

    fn half_of(pack: &Pack) -> PackPart {
        PackPart {
            pack: pack.info.hash,
            total: pack.info.bytes,
            start: 0,
            bytes: pack.packed[..pack.packed.len() / 2].to_vec(),
        }
    }

    /// Whoever edits the content for a whole evening brings a new list with every change.
    #[test]
    fn what_was_asked_for_is_forgotten_with_the_list_after_the_next() {
        let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../content/tests/data");
        let mut bundle = content::load(data.as_ref()).unwrap();
        let mut packs = Packs::default();
        let mut numbers: Vec<Pack> = Vec::new();
        for edit in 1..=5 {
            bundle.content.rules.player.speed_base = edit as f32;
            let new = cut(&bundle).unwrap();
            packs.on_list(list(&new)).unwrap();
            packs.on_shelf(new[0].info.hash, None);
            // The value does not go down with what is forgotten.
            assert_eq!(packs.wanted(), edit);
            numbers.push(new[0].clone());
            let [older @ .., last, _] = &numbers[..] else {
                continue;
            };
            // The server may have sent it before the new list.
            packs.on_part(half_of(last)).unwrap();
            for pack in older {
                let error = Err(PartError::OtherPack.into());
                assert_eq!(packs.on_part(half_of(pack)), error);
            }
            assert_eq!(packs.asked.len(), 2);
        }
        // The last edit is undone. That pack is wanted again, but it is not another one.
        let undone = &numbers[3];
        bundle.content.rules.player.speed_base = 4.0;
        packs.on_list(list(&cut(&bundle).unwrap())).unwrap();
        packs.on_shelf(undone.info.hash, None);
        packs.on_part(half_of(undone)).unwrap();
        assert_eq!(packs.wanted(), 5);
    }

    /// Nothing else says why the loading screen stays at 0 %.
    #[test]
    fn a_map_that_is_awaited_but_not_listed_is_logged_once() {
        logged::listen();
        let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../content/tests/data");
        let bundle = content::load(data.as_ref()).unwrap();
        let mut packs = Packs::default();
        packs.on_list(list(&cut(&bundle).unwrap())).unwrap();
        packs.await_map("attic".to_owned());
        assert_eq!(packs.percent(), Some(0));
        packs.await_map("cellar".to_owned());
        for _ in 0..3 {
            assert_eq!(packs.percent(), None);
            assert!(packs.news().is_none());
        }
        let logged = logged::lines_with("the server waits for");
        assert_eq!(logged.len(), 1, "{logged:?}");
        assert!(logged[0].contains("cellar"), "{logged:?}");
    }

    /// Nobody else can see it, but a pack may have megabytes.
    #[test]
    fn nothing_is_kept_of_a_pack_that_is_there_or_not_listed() {
        let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../content/tests/data");
        let mut bundle = content::load(data.as_ref()).unwrap();
        let old = cut(&bundle).unwrap();
        bundle.content.rules.player.speed_base = 2.0;
        let new = cut(&bundle).unwrap();
        let (numbers, packed) = (old[0].info.hash, &old[0].packed);
        let half = || half_of(&old[0]);

        let mut packs = Packs::default();
        packs.on_list(list(&old)).unwrap();
        packs.on_shelf(numbers, None);
        packs.on_part(half()).unwrap();
        assert_eq!(packs.parts.len(), 1);
        // With the same list once more, the shelf is asked again, and now it has the pack.
        packs.on_list(list(&old)).unwrap();
        packs.on_part(half()).unwrap();
        packs.on_shelf(numbers, Some(packed.clone()));
        assert!(packs.parts.is_empty());
        packs.on_part(half()).unwrap();
        assert!(packs.parts.is_empty());
        packs.on_list(list(&new)).unwrap();
        packs.on_part(half()).unwrap();
        assert!(packs.parts.is_empty());
    }
}
