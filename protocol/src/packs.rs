//! The content cut into packs: one of the numbers, one of the pages that every place needs, and one
//! for every map. A pack is known by the hash of its bytes, so a client that holds it already does
//! not download it again.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sim::defs::{Bundle, Content, Ground, MAX_GROUNDS, MAX_PAGES, Page, Sprite, at_most};
use sim::map::Map;

use crate::parts::{MAX_CONTENT, PartError, pack, unpack};
use crate::{decode, encode, has_its_pages, page_size, sound_map, sound_pages};

/// The most packs of one list: one for every map, and two more.
pub const MAX_PACKS: usize = MAX_GROUNDS + 2;

/// The SHA-256 of a packed pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PackHash(pub [u8; 32]);

impl PackHash {
    pub fn of(packed: &[u8]) -> Self {
        Self(Sha256::digest(packed).into())
    }
}

impl fmt::Display for PackHash {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PackKind {
    Numbers,
    Common,
    Map(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackInfo {
    pub kind: PackKind,
    pub hash: PackHash,
    /// Packed.
    pub bytes: u32,
}

/// A pack as it goes over the wire and lies on a shelf: its postcard bytes, packed.
#[derive(Debug, Clone)]
pub struct Pack {
    pub info: PackInfo,
    pub packed: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
struct Numbers {
    content: Content,
    sprites: BTreeMap<String, Sprite>,
    /// In the order of `Bundle::pages`.
    #[serde(deserialize_with = "at_most::<MAX_PAGES, _, _>")]
    pages: Vec<Slot>,
}

/// Where a page of the bundle is.
#[derive(Serialize, Deserialize)]
struct Slot {
    size: [u32; 2],
    /// `Common` or `Map`.
    kind: PackKind,
    /// The position in that pack.
    at: u8,
}

#[derive(Serialize, Deserialize)]
struct Common {
    #[serde(deserialize_with = "at_most::<MAX_PAGES, _, _>")]
    pages: Vec<Page>,
}

#[derive(Serialize, Deserialize)]
struct MapPack {
    /// Without it, two maps that look alike would have one hash.
    name: String,
    map: Map,
    ground: Option<Ground>,
    #[serde(deserialize_with = "at_most::<MAX_PAGES, _, _>")]
    pages: Vec<Page>,
}

/// Numbers first, then Common, then the maps by name.
pub fn cut(bundle: &Bundle) -> Result<Vec<Pack>, PartError> {
    let mut by_kind: BTreeMap<PackKind, Vec<Page>> = BTreeMap::new();
    let mut slots = Vec::new();
    for page in &bundle.pages {
        let kind = page.map.clone().map_or(PackKind::Common, PackKind::Map);
        let pages = by_kind.entry(kind.clone()).or_default();
        slots.push(Slot {
            // A page that is none gets a size that no page has, and the client refuses it.
            size: page_size(page).unwrap_or_default(),
            kind,
            at: pages.len() as u8,
        });
        pages.push(page.clone());
    }
    let mut pages_of = |kind| by_kind.remove(&kind).unwrap_or_default();

    let numbers = Numbers {
        content: bundle.content.clone(),
        sprites: bundle.sprites.clone(),
        pages: slots,
    };
    let common = Common {
        pages: pages_of(PackKind::Common),
    };
    let mut bodies = vec![
        (PackKind::Numbers, encode(&numbers)),
        (PackKind::Common, encode(&common)),
    ];
    for (name, map) in &bundle.maps {
        let kind = PackKind::Map(name.clone());
        let body = MapPack {
            name: name.clone(),
            map: map.clone(),
            ground: bundle.grounds.get(name).cloned(),
            pages: pages_of(kind.clone()),
        };
        bodies.push((kind, encode(&body)));
    }

    let too_large = |bytes: usize| PartError::ContentTooLarge(bytes.try_into().unwrap_or(u32::MAX));
    let unpacked: usize = bodies.iter().map(|(_, body)| body.len()).sum();
    if unpacked > MAX_CONTENT {
        return Err(too_large(unpacked));
    }
    let packs: Vec<_> = bodies
        .into_iter()
        .map(|(kind, body)| {
            let packed = pack(&body);
            let info = PackInfo {
                kind,
                hash: PackHash::of(&packed),
                bytes: packed.len() as u32,
            };
            Pack { info, packed }
        })
        .collect();
    let packed: usize = packs.iter().map(|pack| pack.packed.len()).sum();
    if packed > MAX_CONTENT {
        return Err(too_large(packed));
    }
    Ok(packs)
}

/// Why a list or a pack is not taken.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PackError {
    #[error("the list of packs is too long, too large or not whole")]
    BadList,
    #[error("the pack is not on the list")]
    NotListed,
    #[error("the pack is not the one that the list names")]
    WrongHash,
    #[error("the pack cannot be unpacked, or is not as long as it says")]
    Unpacked,
    #[error("the pack is unsound: {0}")]
    Unsound(&'static str),
}

/// What a client has of one list.
pub struct Held {
    list: Vec<PackInfo>,
    numbers: Option<Numbers>,
    common: Option<Vec<Page>>,
    maps: BTreeMap<String, MapPack>,
    /// How long each pack that is there is without packing.
    unpacked: BTreeMap<PackKind, usize>,
}

impl Held {
    /// Err if the list is longer than `MAX_PACKS`, names a kind or a hash twice, has no Numbers or no
    /// Common, or its bytes together are over `MAX_CONTENT`.
    pub fn new(list: Vec<PackInfo>) -> Result<Self, PackError> {
        let mut kinds: Vec<_> = list.iter().map(|info| &info.kind).collect();
        kinds.sort();
        let hashes: BTreeSet<_> = list.iter().map(|info| info.hash).collect();
        let bytes: u64 = list.iter().map(|info| u64::from(info.bytes)).sum();
        // Sorted, these two come before every map.
        if list.len() > MAX_PACKS
            || !kinds.starts_with(&[&PackKind::Numbers, &PackKind::Common])
            || kinds.windows(2).any(|pair| pair[0] == pair[1])
            // A pack is of one kind, so the other one would never be there.
            || hashes.len() < list.len()
            || bytes > MAX_CONTENT as u64
        {
            return Err(PackError::BadList);
        }
        Ok(Self {
            list,
            numbers: None,
            common: None,
            maps: BTreeMap::new(),
            unpacked: BTreeMap::new(),
        })
    }

    /// Goes on with a newer list. What is there and is named by both stays: one hash never means two
    /// packs. So a client has to download only what has changed, and need not keep any pack as it came.
    pub fn renew(self, list: Vec<PackInfo>) -> Result<Self, PackError> {
        let mut new = Self::new(list)?;
        new.numbers = self.numbers;
        new.common = self.common;
        new.maps = self.maps;
        new.unpacked = self.unpacked;
        for info in self.list.iter().filter(|info| !new.list.contains(info)) {
            new.unpacked.remove(&info.kind);
            match &info.kind {
                PackKind::Numbers => new.numbers = None,
                PackKind::Common => new.common = None,
                PackKind::Map(name) => drop(new.maps.remove(name)),
            }
        }
        if let Some(numbers) = &new.numbers {
            new.check_numbers(numbers)?;
        }
        Ok(new)
    }

    pub fn list(&self) -> &[PackInfo] {
        &self.list
    }

    /// Before Numbers are there too, nobody knows whether it fits them.
    pub fn has(&self, kind: &PackKind) -> bool {
        self.unpacked.contains_key(kind)
    }

    /// `packed` must be a pack of the list: its hash and length are checked before it is unpacked,
    /// then its content against the numbers. What comes before the numbers is checked when they are
    /// added. No client can forget these checks here: `sim` indexes maps without any, and the renderer
    /// looks for every sprite on its page.
    pub fn add(&mut self, packed: &[u8]) -> Result<PackKind, PackError> {
        let hash = PackHash::of(packed);
        let length = |info: &PackInfo| info.bytes as usize == packed.len();
        let found = self.list.iter().find(|info| info.hash == hash);
        let kind = match found {
            Some(info) if length(info) => info.kind.clone(),
            // A pack as long as a listed one is taken for that one, damaged.
            _ if found.is_some() || self.list.iter().any(length) => {
                return Err(PackError::WrongHash);
            }
            _ => return Err(PackError::NotListed),
        };
        let body = unpack(packed).map_err(|_| PackError::Unpacked)?;
        let others = self.unpacked.iter().filter(|(other, _)| **other != kind);
        if body.len() + others.map(|(_, bytes)| bytes).sum::<usize>() > MAX_CONTENT {
            return Err(PackError::Unsound("the packs are too large together"));
        }
        match &kind {
            PackKind::Numbers => {
                let numbers = read(&body)?;
                self.check_numbers(&numbers)?;
                if let Some(pages) = &self.common {
                    numbers.check_pages(&PackKind::Common, pages)?;
                }
                for pack in self.maps.values() {
                    numbers.check_map(pack)?;
                }
                self.numbers = Some(numbers);
            }
            PackKind::Common => {
                let Common { pages } = read(&body)?;
                if let Some(numbers) = &self.numbers {
                    numbers.check_pages(&kind, &pages)?;
                }
                self.common = Some(pages);
            }
            PackKind::Map(name) => {
                let pack: MapPack = read(&body)?;
                if pack.name != *name {
                    return Err(PackError::Unsound("the pack is of another map"));
                }
                sound_map(&pack.map).map_err(PackError::Unsound)?;
                if let Some(numbers) = &self.numbers {
                    numbers.check_map(&pack)?;
                }
                self.maps.insert(name.clone(), pack);
            }
        }
        self.unpacked.insert(kind.clone(), body.len());
        Ok(kind)
    }

    /// The bundle with what is there. `None` before Numbers and Common. A map whose pack is missing
    /// is not in `maps` and `grounds`, and its pages have no strips.
    pub fn bundle(&self) -> Option<Bundle> {
        let numbers = self.numbers.as_ref()?;
        let common = self.common.as_ref()?;
        let page = |slot: &Slot| {
            let (map, pages) = match &slot.kind {
                PackKind::Map(name) => (Some(name), self.maps.get(name).map(|pack| &pack.pages)),
                _ => (None, Some(common)),
            };
            let page = pages.and_then(|pages| pages.get(usize::from(slot.at)));
            page.cloned().unwrap_or_else(|| Page {
                map: map.cloned(),
                strips: Vec::new(),
            })
        };
        let maps = self.maps.iter();
        let grounds = maps.clone().filter_map(|(name, pack)| {
            let ground = pack.ground.clone()?;
            Some((name.clone(), ground))
        });
        Some(Bundle {
            content: numbers.content.clone(),
            pages: numbers.pages.iter().map(page).collect(),
            sprites: numbers.sprites.clone(),
            maps: maps
                .map(|(name, pack)| (name.clone(), pack.map.clone()))
                .collect(),
            grounds: grounds.collect(),
        })
    }

    fn check_numbers(&self, numbers: &Numbers) -> Result<(), PackError> {
        let sizes: Vec<_> = numbers.pages.iter().map(|slot| slot.size).collect();
        sound_pages(&sizes, &numbers.sprites).map_err(PackError::Unsound)?;
        let mut counts: BTreeMap<&PackKind, usize> = BTreeMap::new();
        for slot in &numbers.pages {
            let listed = self.list.iter().any(|info| info.kind == slot.kind);
            if slot.kind == PackKind::Numbers || !listed {
                return Err(PackError::Unsound(
                    "a page is for a pack that is not listed",
                ));
            }
            let count = counts.entry(&slot.kind).or_default();
            if usize::from(slot.at) != *count {
                return Err(PackError::Unsound("the pages of a pack are out of order"));
            }
            *count += 1;
        }
        Ok(())
    }
}

impl Numbers {
    /// Whether these are the pages that the numbers expect in the pack of `kind`.
    fn check_pages(&self, kind: &PackKind, pages: &[Page]) -> Result<(), PackError> {
        let slots: Vec<_> = self.pages.iter().filter(|s| s.kind == *kind).collect();
        if pages.len() != slots.len() {
            return Err(PackError::Unsound(
                "a pack has not as many pages as the numbers say",
            ));
        }
        let map = match kind {
            PackKind::Map(name) => Some(name),
            _ => None,
        };
        for (page, slot) in pages.iter().zip(slots) {
            if page.map.as_ref() != map {
                return Err(PackError::Unsound("a page is in the wrong pack"));
            }
            let size = page_size(page).ok_or(PackError::Unsound("a page is not made of strips"))?;
            if size != slot.size {
                return Err(PackError::Unsound(
                    "a page is not as large as the numbers say",
                ));
            }
        }
        Ok(())
    }

    fn check_map(&self, pack: &MapPack) -> Result<(), PackError> {
        let MapPack {
            name, map, pages, ..
        } = pack;
        self.check_pages(&PackKind::Map(name.clone()), pages)?;
        let page_map = |page: u8| match &self.pages.get(usize::from(page))?.kind {
            PackKind::Map(other) => Some(other.as_str()),
            _ => None,
        };
        if has_its_pages(name, map, &self.sprites, page_map) {
            Ok(())
        } else {
            Err(PackError::Unsound("a map needs the page of another one"))
        }
    }
}

/// The body of a pack, and nothing after it.
fn read<T: DeserializeOwned>(body: &[u8]) -> Result<T, PackError> {
    decode(body).map_err(|_| PackError::Unsound("the pack is malformed"))
}

#[cfg(test)]
mod tests {
    use std::iter;

    use glam::{UVec2, uvec2, vec2};
    use sim::defs::{Ground, MAX_GROUND_BYTES, MAX_STRIPS, Page, STRIP, Sprite};
    use sim::map::{BLOCK, Block, Picture};

    use super::*;
    use crate::ServerMsg;
    use crate::tests::{bundle, noise, reads_at_most, single, webp};

    fn page_of(map: &str, width: u32, height: u32) -> Page {
        Page {
            map: Some(map.to_owned()),
            ..single(webp(width, height))
        }
    }

    /// Two maps, and a page of one of them between the common ones.
    fn two_maps() -> Bundle {
        let mut bundle = bundle(uvec2(2, 3), 6, 6);
        let town = bundle.maps["town"].clone();
        bundle.maps.insert("attic".to_owned(), town);
        bundle.pages.push(page_of("attic", 16, 16));
        bundle.pages.push(single(webp(8, 8)));
        let ground = Ground {
            per_tile: 1,
            picture: webp(2, 3),
        };
        bundle.grounds.insert("town".to_owned(), ground);
        bundle
    }

    fn list(packs: &[Pack]) -> Vec<PackInfo> {
        packs.iter().map(|pack| pack.info.clone()).collect()
    }

    fn pack<'a>(packs: &'a [Pack], kind: &PackKind) -> &'a Pack {
        let found = packs.iter().find(|pack| pack.info.kind == *kind);
        found.expect("no such pack")
    }

    fn map(name: &str) -> PackKind {
        PackKind::Map(name.to_owned())
    }

    /// What has the packs of `kinds`, added in this order.
    fn held(packs: &[Pack], kinds: &[PackKind]) -> Held {
        let mut held = Held::new(list(packs)).unwrap();
        for kind in kinds {
            assert_eq!(held.add(&pack(packs, kind).packed), Ok(kind.clone()));
        }
        held
    }

    /// Why a client does not take one of the packs of `bundle`. `None` if it takes all of them.
    fn refusal(bundle: &Bundle) -> Option<PackError> {
        let packs = cut(bundle).unwrap();
        let mut held = held(&packs, &[]);
        packs.iter().find_map(|pack| held.add(&pack.packed).err())
    }

    /// Only for what is in them may they be refused.
    fn accepts(bundle: &Bundle) -> bool {
        match refusal(bundle) {
            None => true,
            Some(PackError::Unsound(_)) => false,
            Some(other) => panic!("{other:?}"),
        }
    }

    /// `body` as a pack of `kind`, whatever it is.
    fn packed(kind: PackKind, body: &[u8]) -> Pack {
        let packed = crate::parts::pack(body);
        let info = PackInfo {
            kind,
            hash: PackHash::of(&packed),
            bytes: packed.len() as u32,
        };
        Pack { info, packed }
    }

    /// The packs whose hashes are not the same in both.
    fn changed(old: &Bundle, new: &Bundle) -> Vec<PackKind> {
        let (old, new) = (cut(old).unwrap(), cut(new).unwrap());
        let changed = new
            .iter()
            .filter(|new| pack(&old, &new.info.kind).info.hash != new.info.hash);
        changed.map(|pack| pack.info.kind.clone()).collect()
    }

    #[test]
    fn the_packs_make_up_the_bundle_again() {
        let bundle = two_maps();
        let packs = cut(&bundle).unwrap();
        let kinds: Vec<_> = packs.iter().map(|pack| pack.info.kind.clone()).collect();
        let order = [
            PackKind::Numbers,
            PackKind::Common,
            map("attic"),
            map("town"),
        ];
        assert_eq!(kinds, order);
        for pack in &packs {
            assert_eq!(pack.info.bytes as usize, pack.packed.len());
            assert_eq!(pack.info.hash, PackHash::of(&pack.packed));
        }
        let held = held(&packs, &order);
        assert_eq!(held.list(), list(&packs));
        assert!(order.iter().all(|kind| held.has(kind)));
        assert_eq!(held.bundle(), Some(bundle));
    }

    #[test]
    fn without_a_map_its_pages_are_empty() {
        let bundle = two_maps();
        let packs = cut(&bundle).unwrap();
        let mut held = held(&packs, &[PackKind::Numbers]);
        assert_eq!(held.bundle(), None);
        held.add(&pack(&packs, &map("town")).packed).unwrap();
        // The common pages are still missing.
        assert_eq!(held.bundle(), None);
        held.add(&pack(&packs, &PackKind::Common).packed).unwrap();
        assert!(!held.has(&map("attic")));
        let part = held.bundle().unwrap();
        assert!(part.maps.keys().eq(["town"]));
        assert!(part.grounds.keys().eq(["town"]));
        assert_eq!(part.sprites, bundle.sprites);
        let empty = Page {
            map: Some("attic".to_owned()),
            strips: Vec::new(),
        };
        assert_eq!(part.pages[2], empty);
        assert_eq!(part.pages[..2], bundle.pages[..2]);
        assert_eq!(part.pages[3], bundle.pages[3]);
    }

    /// A shelf gives the packs in any order.
    #[test]
    fn what_comes_before_the_numbers_is_checked_with_them() {
        let bundle = two_maps();
        let packs = cut(&bundle).unwrap();
        let early = [map("attic"), PackKind::Common, map("town")];
        let mut whole = held(&packs, &early);
        assert!(early.iter().all(|kind| whole.has(kind)));
        assert_eq!(whole.bundle(), None);
        let numbers = &pack(&packs, &PackKind::Numbers).packed;
        assert_eq!(whole.add(numbers), Ok(PackKind::Numbers));
        assert_eq!(whole.bundle(), Some(bundle));

        let refused = |packs: &[Pack], why| {
            let mut held = held(packs, &early);
            let numbers = held.add(&pack(packs, &PackKind::Numbers).packed);
            assert_eq!(numbers, Err(PackError::Unsound(why)));
            assert!(!held.has(&PackKind::Numbers));
            assert_eq!(held.bundle(), None);
        };
        let mut other = two_maps();
        other.pages[3] = single(webp(8, 9));
        let mut mixed = packs;
        mixed[1] = cut(&other).unwrap().swap_remove(1);
        refused(&mixed, "a page is not as large as the numbers say");
        let borrowed = cut(&borrowed_page()).unwrap();
        refused(&borrowed, "a map needs the page of another one");
    }

    #[test]
    fn what_a_newer_list_names_too_stays() {
        let (old, mut new) = (cut(&two_maps()).unwrap(), two_maps());
        new.pages.push(page_of("attic", 4, 4));
        let all = [
            PackKind::Numbers,
            PackKind::Common,
            map("attic"),
            map("town"),
        ];
        let packs = cut(&new).unwrap();
        let mut held = held(&old, &all).renew(list(&packs)).unwrap();
        assert_eq!(held.list(), list(&packs));
        assert_eq!(
            all.clone().map(|kind| held.has(&kind)),
            [false, true, false, true]
        );
        assert_eq!(held.bundle(), None);
        held.add(&packs[0].packed).unwrap();
        assert!(held.bundle().unwrap().maps.keys().eq(["town"]));
        held.add(&packs[2].packed).unwrap();
        assert_eq!(held.bundle().as_ref(), Some(&new));
        // Nothing has changed.
        let held = held.renew(list(&packs)).unwrap();
        assert_eq!(held.bundle(), Some(new));
    }

    #[test]
    fn what_stays_has_to_fit_the_newer_list() {
        let packs = cut(&two_maps()).unwrap();
        let numbers = || held(&packs, &[PackKind::Numbers]);
        let without = |kind: PackKind| {
            let mut list = list(&packs);
            list.retain(|info| info.kind != kind);
            numbers().renew(list).err()
        };
        assert_eq!(without(PackKind::Common), Some(PackError::BadList));
        let lost = PackError::Unsound("a page is for a pack that is not listed");
        assert_eq!(without(map("attic")), Some(lost));

        // The new numbers are for another pack of the town.
        let mut other = two_maps();
        other.pages.push(page_of("town", 4, 4));
        let mut mixed = packs.clone();
        mixed[0] = cut(&other).unwrap().swap_remove(0);
        let mut held = held(&packs, &[PackKind::Numbers, map("town")]);
        held = held.renew(list(&mixed)).unwrap();
        let why = "a pack has not as many pages as the numbers say";
        assert_eq!(held.add(&mixed[0].packed), Err(PackError::Unsound(why)));
    }

    #[test]
    fn a_pack_that_is_not_listed_is_refused() {
        let packs = cut(&two_maps()).unwrap();
        let mut held = held(&packs, &[PackKind::Numbers]);
        let mut other = two_maps();
        other.pages.push(page_of("attic", 4, 4));
        let other = cut(&other).unwrap();
        let other = &pack(&other, &map("attic")).packed;
        assert_eq!(held.add(other), Err(PackError::NotListed));
    }

    #[test]
    fn a_changed_pack_is_refused() {
        let packs = cut(&two_maps()).unwrap();
        let mut held = held(&packs, &[]);
        // The numbers would be unpacked and read at once if the hash were not looked at first.
        let mut numbers = pack(&packs, &PackKind::Numbers).packed.clone();
        *numbers.last_mut().unwrap() ^= 1;
        assert_eq!(held.add(&numbers), Err(PackError::WrongHash));
        assert!(!held.has(&PackKind::Numbers));
        // Nor is a pack taken whose length is not the listed one.
        let mut lying = list(&packs);
        lying[0].bytes += 1;
        let mut held = Held::new(lying).unwrap();
        assert_eq!(held.add(&packs[0].packed), Err(PackError::WrongHash));
    }

    #[test]
    fn a_new_page_of_one_map_changes_only_its_pack_and_the_numbers() {
        let mut new = two_maps();
        new.pages.push(page_of("attic", 4, 4));
        assert_eq!(
            changed(&two_maps(), &new),
            [PackKind::Numbers, map("attic")]
        );
    }

    #[test]
    fn other_numbers_change_only_the_numbers() {
        let mut new = two_maps();
        new.content.rules.attic.players += 1;
        assert_eq!(changed(&two_maps(), &new), [PackKind::Numbers]);
    }

    /// The hash of a pack says which map it is, so two maps that look alike need two hashes.
    #[test]
    fn maps_that_look_alike_are_two_packs() {
        let mut alike = two_maps();
        alike.pages.retain(|page| page.map.is_none());
        alike.grounds.clear();
        let packs = cut(&alike).unwrap();
        let order = [
            PackKind::Numbers,
            PackKind::Common,
            map("attic"),
            map("town"),
        ];
        assert_eq!(held(&packs, &order).bundle(), Some(alike));
    }

    #[test]
    fn a_list_must_be_short_and_whole() {
        let good = list(&cut(&two_maps()).unwrap());
        let refused = |list| assert_eq!(Held::new(list).err(), Some(PackError::BadList));
        let mut long = good.clone();
        for number in long.len()..=MAX_PACKS {
            long.push(PackInfo {
                kind: map(&number.to_string()),
                hash: PackHash([number as u8; 32]),
                bytes: 1,
            });
        }
        assert_eq!(long.len(), MAX_PACKS + 1);
        refused(long.clone());
        long.pop();
        assert!(Held::new(long).is_ok());
        let mut twice = good.clone();
        twice.push(PackInfo {
            hash: PackHash([0; 32]),
            ..good[2].clone()
        });
        refused(twice);
        // One pack is never two of them, so a client would wait for the other one forever.
        let mut same = good.clone();
        same[3].hash = same[2].hash;
        refused(same);
        for needed in [PackKind::Numbers, PackKind::Common] {
            let mut without = good.clone();
            without.retain(|info| info.kind != needed);
            refused(without);
        }
        let mut large = good.clone();
        large[0].bytes = MAX_CONTENT as u32;
        refused(large.clone());
        // Nor does a sum that is too large for its type pass.
        large[1].bytes = u32::MAX;
        refused(large);
    }

    #[test]
    fn a_page_of_another_size_than_the_numbers_say_is_refused() {
        let packs = cut(&two_maps()).unwrap();
        let mut other = two_maps();
        other.pages[3] = single(webp(8, 9));
        let mut other = cut(&other).unwrap();
        let mut mixed = packs;
        mixed[1] = other.swap_remove(1);
        let mut held = held(&mixed, &[PackKind::Numbers]);
        assert_eq!(
            held.add(&mixed[1].packed),
            Err(PackError::Unsound(
                "a page is not as large as the numbers say"
            ))
        );
        assert!(!held.has(&PackKind::Common));
    }

    /// The wood of both maps is on a page of the attic.
    fn borrowed_page() -> Bundle {
        let mut bundle = two_maps();
        let wood = Sprite {
            page: 2,
            rect: [0, 0, 8, 8],
            density: 8,
        };
        bundle.sprites.insert("wood".to_owned(), wood);
        bundle
    }

    #[test]
    fn a_map_that_needs_the_page_of_another_one_is_refused() {
        let packs = cut(&borrowed_page()).unwrap();
        let mut held = held(&packs, &[PackKind::Numbers, map("attic")]);
        assert_eq!(
            held.add(&pack(&packs, &map("town")).packed),
            Err(PackError::Unsound("a map needs the page of another one"))
        );
    }

    #[test]
    fn unsound_numbers_are_refused() {
        let refused = |bundle: &Bundle, why| {
            let packs = cut(bundle).unwrap();
            let mut held = held(&packs, &[]);
            let numbers = held.add(&packs[0].packed);
            assert_eq!(numbers, Err(PackError::Unsound(why)));
        };
        let mut off = two_maps();
        off.sprites.get_mut("wood").unwrap().page = 9;
        refused(&off, "a sprite is not on its page");
        let mut lost = two_maps();
        lost.pages.push(page_of("cellar", 4, 4));
        refused(&lost, "a page is for a pack that is not listed");
    }

    #[test]
    fn packs_that_are_too_large_together_are_refused() {
        // About 9 MB of tiles, which pack to very little.
        let (width, height) = (2200, 2048);
        let tiles = width * height;
        let size = uvec2(width as u32, height as u32);
        let mut large = bundle(size, tiles, tiles);
        let first = cut(&large).unwrap();
        let town = large.maps.remove("town").unwrap();
        large.maps.insert("attic".to_owned(), town.clone());
        let second = cut(&large).unwrap();
        large.maps.insert("town".to_owned(), town);
        assert!(matches!(cut(&large), Err(PartError::ContentTooLarge(_))));

        let mut packs = first;
        packs.extend(
            second
                .into_iter()
                .filter(|pack| pack.info.kind == map("attic")),
        );
        let mut held = held(&packs, &[PackKind::Numbers, map("town")]);
        // The same once more is no more than before.
        assert!(held.add(&pack(&packs, &map("town")).packed).is_ok());
        assert_eq!(
            held.add(&pack(&packs, &map("attic")).packed),
            Err(PackError::Unsound("the packs are too large together"))
        );
    }

    /// `two_maps` with so much of `filler` behind a picture that it has `bytes` before packing.
    fn filled(bytes: usize, filler: impl Iterator<Item = u8>) -> Bundle {
        let mut bundle = two_maps();
        let bodies = |bundle: &Bundle| {
            let packs = cut(bundle).unwrap();
            let bodies = packs.iter().map(|pack| unpack(&pack.packed).unwrap().len());
            bodies.sum::<usize>()
        };
        // The length of a longer strip takes three more bytes.
        let room = bytes - bodies(&bundle) - 3;
        bundle.pages[0].strips[0].extend(filler.take(room));
        bundle
    }

    #[test]
    fn content_that_no_client_would_take_is_not_cut() {
        let most = MAX_CONTENT;
        let refused = |bundle: &Bundle| match cut(bundle) {
            Err(PartError::ContentTooLarge(bytes)) => bytes as usize,
            other => panic!("{:?}", other.map(|packs| list(&packs))),
        };
        assert_eq!(refused(&filled(most + 1, iter::repeat(0))), most + 1);
        assert_eq!(refusal(&filled(most, iter::repeat(0))), None);
        // Short enough, but not any more once it is packed.
        let packed = refused(&filled(most, noise()));
        assert!((most + 1..most + most / 1000).contains(&packed), "{packed}");
    }

    #[test]
    fn nothing_but_its_body_is_in_a_pack() {
        let good = cut(&two_maps()).unwrap();
        let refused = |at: usize, body: &[u8]| {
            let mut packs = good.clone();
            packs[at] = packed(good[at].info.kind.clone(), body);
            let mut held = held(&packs, &[]);
            let mut added = packs.iter().map(|pack| held.add(&pack.packed));
            added.nth(at).unwrap().unwrap_err()
        };
        let malformed = PackError::Unsound("the pack is malformed");
        for (at, pack) in good.iter().enumerate() {
            let body = unpack(&pack.packed).unwrap();
            assert_eq!(refused(at, &encode(&ServerMsg::Pong(1))), malformed);
            assert_eq!(refused(at, &body[..body.len() - 1]), malformed);
            assert_eq!(refused(at, &[&body[..], &[0]].concat()), malformed);
        }
    }

    #[test]
    fn a_pack_that_cannot_be_unpacked_is_refused() {
        let mut packs = cut(&two_maps()).unwrap();
        // It is the pack that the list names, and it says that it is longer than it is.
        let common = &mut packs[1];
        common.packed[0] = common.packed[0].wrapping_add(1);
        common.info.hash = PackHash::of(&common.packed);
        let mut held = held(&packs, &[PackKind::Numbers]);
        assert_eq!(held.add(&packs[1].packed), Err(PackError::Unpacked));
    }

    #[test]
    fn the_pack_of_another_map_is_refused() {
        let mut packs = cut(&two_maps()).unwrap();
        packs[2].info.kind = map("town");
        packs[3].info.kind = map("attic");
        let mut held = held(&packs, &[PackKind::Numbers]);
        for pack in &packs[2..] {
            assert_eq!(
                held.add(&pack.packed),
                Err(PackError::Unsound("the pack is of another map"))
            );
        }
    }

    #[test]
    fn a_pack_with_more_or_fewer_pages_than_the_numbers_say_is_refused() {
        let (few, mut many) = (two_maps(), two_maps());
        many.pages.push(single(webp(4, 4)));
        many.pages.push(page_of("attic", 4, 4));
        let (few, many) = (cut(&few).unwrap(), cut(&many).unwrap());
        for (numbers, others) in [(&few, &many), (&many, &few)] {
            let mut mixed = others.clone();
            mixed[0] = numbers[0].clone();
            let mut held = held(&mixed, &[PackKind::Numbers]);
            for kind in [PackKind::Common, map("attic")] {
                assert_eq!(
                    held.add(&pack(&mixed, &kind).packed),
                    Err(PackError::Unsound(
                        "a pack has not as many pages as the numbers say"
                    ))
                );
            }
        }
    }

    #[test]
    fn pages_that_are_out_of_order_in_the_numbers_are_refused() {
        let good = cut(&two_maps()).unwrap();
        let add = |change: fn(&mut Vec<Slot>)| {
            let mut numbers: Numbers = read(&unpack(&good[0].packed).unwrap()).unwrap();
            change(&mut numbers.pages);
            let mut packs = good.clone();
            packs[0] = packed(PackKind::Numbers, &encode(&numbers));
            held(&packs, &[]).add(&packs[0].packed)
        };
        assert_eq!(add(|_| {}), Ok(PackKind::Numbers));
        // Two that say to be the same one, one that is skipped, and two that have changed places.
        let unsound: [fn(&mut Vec<Slot>); 3] = [
            |pages| pages[1].at = 0,
            |pages| pages[2].at = 1,
            |pages| pages.swap(0, 1),
        ];
        for (i, change) in unsound.into_iter().enumerate() {
            assert_eq!(
                add(change),
                Err(PackError::Unsound("the pages of a pack are out of order")),
                "change {i}"
            );
        }
    }

    /// An item can take a single byte of a pack, and many more in memory.
    #[test]
    fn a_list_is_not_read_beyond_the_most_that_it_may_have() {
        let empty = |strips| Page {
            map: None,
            strips: vec![Vec::new(); strips],
        };
        let common = |pages| encode(&Common { pages });
        reads_at_most::<Common>(|pages| common(vec![empty(0); pages]), MAX_PAGES);
        reads_at_most::<Common>(|strips| common(vec![empty(strips)]), MAX_STRIPS);
        let town = two_maps();
        let map = |pages| {
            encode(&MapPack {
                name: "town".to_owned(),
                map: town.maps["town"].clone(),
                ground: None,
                pages: vec![empty(0); pages],
            })
        };
        reads_at_most::<MapPack>(map, MAX_PAGES);
        let numbers = |pages| {
            let slot = || Slot {
                size: [1, 1],
                kind: PackKind::Common,
                at: 0,
            };
            encode(&Numbers {
                content: town.content.clone(),
                sprites: BTreeMap::new(),
                pages: iter::repeat_with(slot).take(pages).collect(),
            })
        };
        reads_at_most::<Numbers>(numbers, MAX_PAGES);
    }

    /// A page of this size with strips that `strip` makes, given the size of each.
    fn page(strip: impl Fn(u32, u32) -> Vec<u8>, width: u32, height: u32) -> Page {
        let tops = (0..height).step_by(STRIP as usize);
        let strips = tops.map(|top| strip(width, STRIP.min(height - top)));
        Page {
            map: None,
            strips: strips.collect(),
        }
    }

    #[test]
    fn content_with_a_ground_of_too_many_bytes_is_refused() {
        let accepts = |bytes| {
            let mut bundle = bundle(uvec2(2, 3), 6, 6);
            let ground = Ground {
                per_tile: 8,
                picture: vec![0; bytes],
            };
            bundle.grounds.insert("town".to_owned(), ground);
            accepts(&bundle)
        };
        assert!(accepts(MAX_GROUND_BYTES));
        assert!(!accepts(MAX_GROUND_BYTES + 1));
    }

    #[test]
    fn content_with_a_map_of_the_wrong_shape_is_refused() {
        for (size, floor, solid) in [
            (uvec2(2, 3), 6, 5),
            (uvec2(2, 3), 7, 6),
            (uvec2(0, 3), 0, 0),
            (uvec2(2, 0), 0, 0),
            // 2^32 tiles, which is 0 in 32 bits.
            (uvec2(1 << 16, 1 << 16), 0, 0),
        ] {
            assert_eq!(
                refusal(&bundle(size, floor, solid)),
                Some(PackError::Unsound("a map has unsound tiles")),
                "{size}, {floor} floor tiles, {solid} solid flags"
            );
        }
    }

    #[test]
    fn content_with_sprites_that_cannot_be_drawn_is_refused() {
        let accepts = |change: fn(&mut Bundle)| {
            let mut bundle = bundle(uvec2(2, 3), 6, 6);
            change(&mut bundle);
            accepts(&bundle)
        };
        fn wood(bundle: &mut Bundle) -> &mut Sprite {
            bundle.sprites.get_mut("wood").unwrap()
        }
        let sound: [fn(&mut Bundle); 5] = [
            |_| {},
            |b| b.pages.resize(MAX_PAGES, single(webp(1, 1))),
            |b| wood(b).density = 1,
            |b| wood(b).density = 2,
            |b| wood(b).density = 4,
        ];
        for (i, change) in sound.into_iter().enumerate() {
            assert!(accepts(change), "change {i}");
        }
        let unsound: [fn(&mut Bundle); 11] = [
            |b| b.pages.resize(MAX_PAGES + 1, single(webp(1, 1))),
            |b| wood(b).density = 0,
            |b| wood(b).density = 3,
            |b| wood(b).density = 16,
            |b| wood(b).page = 2,
            |b| wood(b).rect = [9, 8, 24, 48],
            |b| wood(b).rect = [8, 9, 24, 48],
            // More than 16 bits together.
            |b| wood(b).rect = [u16::MAX, 0, 1, 1],
            |b| b.pages[0].strips[0].clear(),
            |b| b.pages[0].strips[0].truncate(23),
            |b| b.pages[1].strips[0][1] = b'J',
        ];
        for (i, change) in unsound.into_iter().enumerate() {
            assert!(!accepts(change), "change {i}");
        }
    }

    /// Whether a client takes the map of `bundle` after `change`.
    fn takes_map(change: impl FnOnce(&mut Map)) -> bool {
        takes_map_of(uvec2(2, 3), change)
    }

    fn takes_map_of(size: UVec2, change: impl FnOnce(&mut Map)) -> bool {
        let tiles = size.element_product() as usize;
        let mut bundle = bundle(size, tiles, tiles);
        change(bundle.maps.get_mut("town").unwrap());
        match refusal(&bundle) {
            None => true,
            Some(PackError::Unsound(
                "a map has unsound tiles" | "the pictures of a map are out of order",
            )) => false,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_map_with_a_tile_beyond_its_names_is_not_taken() {
        // The last name there is, and the first that there is not.
        assert!(takes_map(|map| map.tiles[5] = 1));
        assert!(!takes_map(|map| map.tiles[5] = map.names.len() as u16));
    }

    #[test]
    fn a_map_without_the_empty_name_is_not_taken() {
        assert!(takes_map(|_| {}));
        assert!(!takes_map(|map| map.names[0] = "wood".to_owned()));
        assert!(!takes_map(|map| map.names.clear()));
    }

    /// `sim` and the renderer look for the block of a tile and for the tiles of a block.
    #[test]
    fn a_map_with_unsound_blocks_is_not_taken() {
        // 10×5 tiles with a box of 2×2 at (1, 1) and a trunk of 6×3 at (4, 2), up to two edges.
        let takes = |change: fn(&mut Map)| {
            takes_map_of(uvec2(10, 5), |map| {
                map.put_block(uvec2(1, 1), uvec2(2, 2), "box").unwrap();
                map.put_block(uvec2(4, 2), uvec2(6, 3), "trunk").unwrap();
                change(map);
            })
        };
        /// Makes tiles look as if there was a block on them.
        fn cover(map: &mut Map, tiles: impl IntoIterator<Item = usize>) {
            for i in tiles {
                map.tiles[i] = BLOCK;
                map.solid[i] = true;
            }
        }
        fn block(corner: UVec2, size: UVec2) -> Block {
            Block {
                corner,
                size,
                name: 1,
            }
        }
        let sound: [fn(&mut Map); 3] = [
            |_| {},
            |map| map.put_block(uvec2(0, 0), uvec2(8, 1), "book").unwrap(),
            // The last name there is.
            |map| map.blocks[0].name = 3,
        ];
        for (i, change) in sound.into_iter().enumerate() {
            assert!(takes(change), "change {i}");
        }
        let unsound: [fn(&mut Map); 20] = [
            // The first name that there is not, and the one of no picture.
            |map| map.blocks[0].name = 4,
            |map| map.blocks[0].name = BLOCK,
            |map| map.blocks[0].name = 0,
            // Beyond the right edge and the lower one, and too far for a sum.
            |map| map.blocks[1].corner.x = 5,
            |map| map.blocks[1].corner.y = 3,
            |map| map.blocks[1].corner = UVec2::MAX,
            |map| map.blocks[1].size.y = 4,
            // Too small, and too large with all of its tiles there.
            |map| map.blocks[0].size.x = 0,
            |map| map.blocks[0].size = UVec2::ZERO,
            |map| {
                cover(map, 0..9);
                map.blocks.insert(0, block(uvec2(0, 0), uvec2(9, 1)));
            },
            // Not in their order.
            |map| map.blocks.reverse(),
            // A tile without its block, and one of a block that does not say so or lets through.
            |map| cover(map, [0]),
            |map| map.blocks.truncate(1),
            |map| map.tiles[11] = 1,
            |map| map.solid[11] = false,
            |map| map.blocks[0].size.x = 3,
            // Two on one tile. The second time, as many tiles are covered as there should be.
            |map| map.blocks.push(map.blocks[1]),
            |map| {
                cover(map, [23]);
                map.blocks.insert(1, block(uvec2(2, 2), uvec2(2, 1)));
            },
            |map| {
                cover(map, [23, 0]);
                map.blocks.insert(1, block(uvec2(2, 2), uvec2(2, 1)));
            },
            // Near the number of a block, but it is none.
            |map| map.tiles[0] = BLOCK - 1,
        ];
        for (i, change) in unsound.into_iter().enumerate() {
            assert!(!takes(change), "change {i}");
        }
    }

    /// The renderer looks only at a part of each list, and that part has to be the right one.
    #[test]
    fn a_map_whose_pictures_are_not_in_their_order_is_not_taken() {
        let lists: [fn(&mut Map) -> &mut Vec<Picture>; 2] = [|m| &mut m.decals, |m| &mut m.props];
        for (i, list) in lists.into_iter().enumerate() {
            let takes = |change: fn(&mut Vec<Picture>)| {
                takes_map(|map| {
                    // Two in a row, one below them, and one in the very same place as that.
                    let places = [(0.5, 2.5), (1.5, 0.5), (0.5, 2.5), (0.5, 0.5)];
                    *list(map) = Picture::sorted(places.map(|(x, y)| (vec2(x, y), "wood")));
                    change(list(map));
                })
            };
            let sound: [fn(&mut Vec<Picture>); 4] = [
                |_| {},
                Vec::clear,
                // What covers what is of no matter here, and neither is how large the numbers are.
                |pictures| pictures[0].order = u32::MAX,
                |pictures| pictures.swap(2, 3),
            ];
            for (j, change) in sound.into_iter().enumerate() {
                assert!(takes(change), "list {i}, change {j}");
            }
            let unsound: [fn(&mut Vec<Picture>); 7] = [
                |pictures| pictures.swap(0, 1),
                |pictures| pictures.swap(1, 2),
                |pictures| pictures.reverse(),
                |pictures| pictures[3].pos.y = -1.0,
                // In their order, but at no place.
                |pictures| pictures[0].pos.y = -f32::NAN,
                |pictures| pictures[3].pos.y = f32::INFINITY,
                |pictures| pictures[3].pos.x = f32::NAN,
            ];
            for (j, change) in unsound.into_iter().enumerate() {
                assert!(!takes(change), "list {i}, change {j}");
            }
        }
    }

    /// Whoever is on a map has only the common pages and those of this map.
    #[test]
    fn a_map_without_its_pictures_is_refused() {
        // The map is `town`, with `wood` on page 1. The other one is just like it.
        let refusal = |place: Option<&str>, change: fn(&mut Bundle)| {
            let mut bundle = bundle(uvec2(2, 3), 6, 6);
            let mut attic = bundle.maps["town"].clone();
            attic.names[1] = "stone".to_owned();
            bundle.maps.insert("attic".to_owned(), attic);
            bundle.pages[1].map = place.map(str::to_owned);
            change(&mut bundle);
            refusal(&bundle)
        };
        assert_eq!(refusal(None, |_| {}), None);
        assert_eq!(refusal(Some("town"), |_| {}), None);
        let no_map = PackError::Unsound("a page is for a pack that is not listed");
        for nowhere in ["cellar", ""] {
            assert_eq!(refusal(Some(nowhere), |_| {}), Some(no_map.clone()));
        }
        // The town needs it, too.
        let of_another = Some(PackError::Unsound("a map needs the page of another one"));
        assert_eq!(refusal(Some("attic"), |_| {}), of_another);
        let needs_both = refusal(Some("town"), |b| {
            let attic = b.maps.get_mut("attic").unwrap();
            attic.names.push("wood".to_owned());
            attic.tiles[5] = 2;
        });
        assert_eq!(needs_both, of_another);
        // The top of a wall, a decal, a prop and the backdrop.
        let others: [fn(&mut Bundle); 4] = [
            |b| {
                let wood = b.sprites["wood"];
                b.sprites.insert("stone.top".to_owned(), wood);
                b.maps.get_mut("attic").unwrap().solid[2] = true;
            },
            |b| {
                let attic = b.maps.get_mut("attic").unwrap();
                attic.decals = Picture::sorted([(vec2(1.0, 1.0), "wood")]);
            },
            |b| {
                let attic = b.maps.get_mut("attic").unwrap();
                attic.props = Picture::sorted([(vec2(1.0, 1.0), "wood")]);
            },
            |b| b.maps.get_mut("attic").unwrap().backdrop = Some("wood".to_owned()),
        ];
        for (i, change) in others.into_iter().enumerate() {
            assert_eq!(refusal(None, change), None, "change {i}");
            assert_eq!(refusal(Some("town"), change), of_another, "change {i}");
        }
    }

    /// Whether content with these pages, besides those of `bundle`, is accepted.
    fn accepts_pages(pages: impl IntoIterator<Item = Page>) -> bool {
        let mut bundle = bundle(uvec2(2, 3), 6, 6);
        bundle.pages.extend(pages);
        accepts(&bundle)
    }

    /// They are put one below the other, in the texture of their page and for the icons.
    #[test]
    fn strips_that_make_up_no_page_are_refused() {
        let accepts = |sizes: &[(u32, u32)]| {
            let strips = sizes.iter().map(|&(width, height)| webp(width, height));
            accepts_pages([Page {
                map: None,
                strips: strips.collect(),
            }])
        };
        for sound in [
            &[(40, 1)][..],
            &[(40, 256)],
            &[(40, 256), (40, 1)],
            &[(40, 256), (40, 256)],
            &[(40, 256), (40, 256), (40, 100)],
        ] {
            assert!(accepts(sound), "{sound:?}");
        }
        for unsound in [
            &[][..],
            // Nobody has to unpack more than that at once.
            &[(40, 257)],
            &[(40, 256), (40, 257)],
            // Of another width.
            &[(40, 256), (39, 256), (40, 100)],
            &[(40, 256), (40, 256), (41, 100)],
            // Short, but not the last.
            &[(40, 255), (40, 256)],
            &[(40, 256), (40, 100), (40, 100)],
        ] {
            assert!(!accepts(unsound), "{unsound:?}");
        }
    }

    /// The header of a strip says how much memory it takes, and that is not in the message.
    #[test]
    fn a_small_message_cannot_ask_for_gigabytes() {
        let largest = |strip: fn(u32, u32) -> Vec<u8>| page(strip, 4096, 4096);
        assert!(accepts_pages([largest(webp)]));
        assert!(accepts_pages(vec![largest(webp); 3]));
        assert!(!accepts_pages(vec![largest(webp); 4]));
        assert!(!accepts_pages([page(webp, 4097, 1)]));
        assert!(!accepts_pages([page(webp, 1, 4097)]));
        assert!(!accepts_pages(vec![page(webp, 16384, 16384); 2]));

        // Those that lose a little of their colours tell it in another way.
        let clear = |width, height| with_alpha((width, height), lossy(width, height));
        assert!(accepts_pages([largest(lossy)]));
        assert!(accepts_pages(vec![largest(clear); 3]));
        assert!(!accepts_pages(vec![largest(clear); 4]));
        assert!(!accepts_pages([page(lossy, 4097, 1)]));
        assert!(!accepts_pages([page(clear, 1, 4097)]));
        assert!(!accepts_pages([single(lossy(0, 8))]));
        assert!(!accepts_pages([single(lossy(8, 0))]));
        // Whoever believes one of the two sizes is surprised by the other.
        assert!(!accepts_pages([single(with_alpha((8, 8), lossy(16, 16)))]));
        assert!(!accepts_pages([single(with_alpha((16, 16), lossy(8, 8)))]));
        let nothing = with_alpha((8, 8), b"RIFF\0\0\0\0WEBP".to_vec());
        assert!(!accepts_pages([single(nothing)]));
        // Regression guard: the decoder believes the first such header, and the last one counted.
        let small = clear(8, 8);
        assert!(accepts_pages([single(small.clone())]));
        assert!(!accepts_pages([single(with_alpha(
            (16, 16),
            small.clone()
        ))]));
        assert!(!accepts_pages([single(with_alpha((8, 8), small.clone()))]));
        // It is the first of all or none.
        let late = [&small[..12], b"ALPH\0\0\0\0", &small[12..]].concat();
        assert!(!accepts_pages([single(late)]));
    }

    /// The same as `webp` for a file without alpha that is not exact.
    fn lossy(width: u32, height: u32) -> Vec<u8> {
        let size = [width, height].map(|side| (side as u16).to_le_bytes());
        let start = b"RIFF\0\0\0\0WEBPVP8 \0\0\0\0\0\0\0\x9d\x01\x2a";
        [start, size.as_flattened()].concat()
    }

    /// `file` behind the header that alpha needs, and behind five bytes of alpha.
    fn with_alpha(size: (u32, u32), file: Vec<u8>) -> Vec<u8> {
        let [w, h] = [size.0, size.1].map(|side| (side - 1).to_le_bytes());
        let head = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x10\0\0\0";
        let alpha = b"ALPH\x05\0\0\0alpha\0";
        [&head[..], &w[..3], &h[..3], alpha, &file[12..]].concat()
    }
}
