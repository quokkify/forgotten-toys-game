//! The content cut into packs: one of the numbers, one of the pages that every place needs, and one
//! for every map. A pack is known by the hash of its bytes, so a client that holds it already does
//! not download it again.

use std::collections::BTreeMap;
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
    #[error("the pack of the numbers has to come first")]
    TooEarly,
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
    /// Err if the list is longer than `MAX_PACKS`, names a kind twice, has no Numbers or no Common,
    /// or its bytes together are over `MAX_CONTENT`.
    pub fn new(list: Vec<PackInfo>) -> Result<Self, PackError> {
        let mut kinds: Vec<_> = list.iter().map(|info| &info.kind).collect();
        kinds.sort();
        let bytes: u64 = list.iter().map(|info| u64::from(info.bytes)).sum();
        // Sorted, these two come before every map.
        if list.len() > MAX_PACKS
            || !kinds.starts_with(&[&PackKind::Numbers, &PackKind::Common])
            || kinds.windows(2).any(|pair| pair[0] == pair[1])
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

    pub fn list(&self) -> &[PackInfo] {
        &self.list
    }

    pub fn has(&self, kind: &PackKind) -> bool {
        self.unpacked.contains_key(kind)
    }

    /// `packed` must be a pack of the list: its hash and length are checked before it is unpacked,
    /// then its content against the numbers. Numbers must be added first.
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
        if kind != PackKind::Numbers && self.numbers.is_none() {
            return Err(PackError::TooEarly);
        }
        let body = unpack(packed).map_err(|_| PackError::Unpacked)?;
        let others = self.unpacked.iter().filter(|(other, _)| **other != kind);
        if body.len() + others.map(|(_, bytes)| bytes).sum::<usize>() > MAX_CONTENT {
            return Err(PackError::Unsound("the packs are too large together"));
        }
        match &kind {
            PackKind::Numbers => {
                let numbers = read(&body)?;
                self.check_numbers(&numbers)?;
                self.numbers = Some(numbers);
            }
            PackKind::Common => {
                let Common { pages } = read(&body)?;
                self.check_pages(&kind, &pages)?;
                self.common = Some(pages);
            }
            PackKind::Map(name) => {
                let pack: MapPack = read(&body)?;
                if pack.name != *name {
                    return Err(PackError::Unsound("the pack is of another map"));
                }
                sound_map(&pack.map).map_err(PackError::Unsound)?;
                self.check_pages(&kind, &pack.pages)?;
                self.check_sprites(name, &pack.map)?;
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

    /// Whether these are the pages that the numbers expect in the pack of `kind`.
    fn check_pages(&self, kind: &PackKind, pages: &[Page]) -> Result<(), PackError> {
        let numbers = self.numbers.as_ref().ok_or(PackError::TooEarly)?;
        let slots: Vec<_> = numbers.pages.iter().filter(|s| s.kind == *kind).collect();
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

    fn check_sprites(&self, name: &str, map: &Map) -> Result<(), PackError> {
        let numbers = self.numbers.as_ref().ok_or(PackError::TooEarly)?;
        let page_map = |page: u8| match &numbers.pages.get(usize::from(page))?.kind {
            PackKind::Map(other) => Some(other.as_str()),
            _ => None,
        };
        if has_its_pages(name, map, &numbers.sprites, page_map) {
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
    use glam::uvec2;
    use sim::defs::{Ground, Page, Sprite};

    use super::*;
    use crate::ServerMsg;
    use crate::tests::{bundle, single, webp};

    fn page_of(map: &str, width: u32, height: u32) -> Page {
        Page {
            map: Some(map.to_owned()),
            ..single(webp(width, height))
        }
    }

    /// Two maps, and a page of one of them between the common ones.
    fn two_maps() -> Bundle {
        let ServerMsg::Content(mut bundle) = bundle(uvec2(2, 3), 6, 6) else {
            unreachable!();
        };
        let town = bundle.maps["town"].clone();
        bundle.maps.insert("attic".to_owned(), town);
        bundle.pages.push(page_of("attic", 16, 16));
        bundle.pages.push(single(webp(8, 8)));
        let ground = Ground {
            per_tile: 1,
            picture: webp(2, 3),
        };
        bundle.grounds.insert("town".to_owned(), ground);
        *bundle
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

    #[test]
    fn the_numbers_come_first() {
        let packs = cut(&two_maps()).unwrap();
        let mut held = held(&packs, &[]);
        for kind in [PackKind::Common, map("town")] {
            assert_eq!(
                held.add(&pack(&packs, &kind).packed),
                Err(PackError::TooEarly)
            );
            assert!(!held.has(&kind));
        }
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
            let kind = map(&number.to_string());
            long.push(PackInfo {
                kind,
                ..good[2].clone()
            });
        }
        assert_eq!(long.len(), MAX_PACKS + 1);
        refused(long.clone());
        long.pop();
        assert!(Held::new(long).is_ok());
        let mut twice = good.clone();
        twice.push(good[2].clone());
        refused(twice);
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

    #[test]
    fn a_map_that_needs_the_page_of_another_one_is_refused() {
        let mut bundle = two_maps();
        let wood = Sprite {
            page: 2,
            rect: [0, 0, 8, 8],
            density: 8,
        };
        bundle.sprites.insert("wood".to_owned(), wood);
        let packs = cut(&bundle).unwrap();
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
        let ServerMsg::Content(mut large) = bundle(size, tiles, tiles) else {
            unreachable!();
        };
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
}
