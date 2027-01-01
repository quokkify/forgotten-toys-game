//! What players do with their things. An action happens as a whole or, if it is refused, not at all.

use std::mem;

use serde::{Deserialize, Serialize};

use crate::character::{Character, Item};
use crate::defs::{Content, ItemKind, Slot, Stat, Tier};
use crate::loot::{Bag, BagId};

/// A place for a thing of one's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Place {
    Worn(Slot),
    Backpack(u8),
}

/// The numbers are places: in the bag on the rug for `Take` and `TakeTo`, in the backpack for `Use`,
/// `Equip` and what `TakeTo` names after the place of the bag. Only `Drop` has the `Item::uid` of a
/// thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InvAction {
    /// Tea goes to the tea, everything else into the backpack.
    Take(BagId, u8),
    /// As much as there is room for, by `rank`.
    TakeAll(BagId),
    /// Drinks it.
    Use(u8),
    /// What was worn before goes to the same place of the backpack.
    Equip(u8),
    Unequip(Slot),
    /// Onto the floor, whether it was worn or carried. By the time this arrives, something else may be
    /// in the place where the player saw the thing, so it does not go by the place.
    Drop(u64),
    /// Two things change places, or one goes to a free place.
    Move {
        from: Place,
        to: Place,
    },
    /// Like `Take`, but into this place of the backpack. Tea still goes to the tea.
    TakeTo(BagId, u8, u8),
}

/// What the world has done for a player.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Done {
    /// The bag for everyone in which something lies now, and its `Item::uid` there. Nobody else hears
    /// of it until `World::settle` is told that the player is on disk without it. The two numbers mean
    /// something only in the world that has returned them: each world counts its own bags.
    pub dropped: Option<(BagId, u64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InvReject {
    /// There is no room in the backpack, or for more tea.
    BagFull,
    StatAtCap,
    /// Gear is not for drinking, and potions are not for wearing.
    WrongSlot,
    /// There is nothing in this place, or no such place.
    Nothing,
    TooFar,
    /// The thing cannot lie where it is sent, or that place is taken.
    WrongPlace,
}

/// `loot` is the bag that `action` names, if there is one in reach. What `Drop` takes from the player
/// is returned, and whoever calls this has to put it somewhere.
pub fn apply(
    c: &mut Character,
    loot: Option<&mut Bag>,
    action: InvAction,
    content: &Content,
) -> Result<Option<Item>, InvReject> {
    let items = loot.map_or(&mut [][..], |bag| &mut bag.items);
    let done = match action {
        InvAction::Take(_, place) => {
            let from = items.get_mut(usize::from(place));
            take(c, from.ok_or(InvReject::Nothing)?, content)
        }
        InvAction::TakeAll(_) => {
            let mut best: Vec<_> = items.iter_mut().collect();
            // The sort is stable: of equals, the first in the bag stays first.
            best.sort_by_key(|from| from.as_ref().map(|item| rank(item, content)));
            let taken = best.into_iter().map(|from| take(c, from, content));
            let taken: Vec<_> = taken.collect();
            let best = [Ok(()), Err(InvReject::BagFull)];
            let best = best.into_iter().find(|result| taken.contains(result));
            best.unwrap_or(Err(InvReject::Nothing))
        }
        InvAction::Use(place) => {
            match kind(c, place, content)? {
                Some(ItemKind::StatPotion(stat)) => grow(c, *stat, content)?,
                Some(ItemKind::HealPotion) => pour(c, content)?,
                Some(ItemKind::Gear { .. }) | None => return Err(InvReject::WrongSlot),
            }
            c.bag[usize::from(place)] = None;
            Ok(())
        }
        InvAction::Equip(place) => {
            let Some(ItemKind::Gear { slot, .. }) = kind(c, place, content)? else {
                return Err(InvReject::WrongSlot);
            };
            mem::swap(&mut c.gear[*slot as usize], &mut c.bag[usize::from(place)]);
            Ok(())
        }
        InvAction::Unequip(slot) => stow(&mut c.bag, &mut c.gear[slot as usize]),
        InvAction::Drop(uid) => {
            let wanted = |item: &mut Item| item.uid == uid;
            let mut places = c.gear.iter_mut().chain(&mut c.bag);
            let item = places.find_map(|place| place.take_if(wanted));
            return item.map(Some).ok_or(InvReject::Nothing);
        }
        InvAction::Move { from, to } => shift(c, from, to, content),
        InvAction::TakeTo(_, place, to) => {
            let from = items.get_mut(usize::from(place));
            take_to(c, from.ok_or(InvReject::Nothing)?, to, content)
        }
    };
    done.map(|()| None)
}

/// Whether `Take` would put it away, to the tea or into the backpack.
pub fn can_take(c: &Character, item: &Item, content: &Content) -> bool {
    take(&mut c.clone(), &mut Some(item.clone()), content).is_ok()
}

pub fn has_room_for_tea(c: &Character, content: &Content) -> bool {
    c.heals < content.rules.player.heal_max
}

/// What a potion of `stat` would add to it now, and how far potions can take it. Without a class
/// there is no telling that.
pub fn growth(c: &Character, stat: Stat, content: &Content) -> Option<(u32, u32)> {
    let rules = &content.rules.player;
    let points = match stat {
        Stat::Hp | Stat::Mp => rules.pot_vitals,
        _ => rules.pot_points,
    };
    let cap = content.classes.get(&c.class)?.cap.get(stat);
    Some((points.min(cap.saturating_sub(c.base.get(stat))), cap))
}

/// What is worth more has less of it: the unique ones, gear from the highest tier down, potions,
/// tea, and what the content does not know any more. Whoever shows or takes a bag goes by this.
pub fn rank(item: &Item, content: &Content) -> (u8, u8) {
    match content.items.get(&item.def).map(|def| &def.kind) {
        Some(ItemKind::Gear { tier, .. }) => (0, Tier::Unique as u8 - *tier as u8),
        Some(ItemKind::StatPotion(_)) => (1, 0),
        Some(ItemKind::HealPotion) => (2, 0),
        None => (3, 0),
    }
}

/// What is in a place of the backpack. `None` for a thing that the content does not know any more.
fn kind<'a>(
    c: &Character,
    place: u8,
    content: &'a Content,
) -> Result<Option<&'a ItemKind>, InvReject> {
    let item = c.bag.get(usize::from(place)).and_then(Option::as_ref);
    let item = item.ok_or(InvReject::Nothing)?;
    Ok(content.items.get(&item.def).map(|def| &def.kind))
}

fn take(c: &mut Character, from: &mut Option<Item>, content: &Content) -> Result<(), InvReject> {
    let def = from.as_ref().and_then(|item| content.items.get(&item.def));
    if def.is_some_and(|def| def.kind == ItemKind::HealPotion) {
        pour(c, content)?;
        *from = None;
        return Ok(());
    }
    stow(&mut c.bag, from)
}

fn take_to(
    c: &mut Character,
    from: &mut Option<Item>,
    to: u8,
    content: &Content,
) -> Result<(), InvReject> {
    let to = usize::from(to);
    if from.is_none() || to >= c.bag.len() {
        return Err(InvReject::Nothing);
    }
    let def = from.as_ref().and_then(|item| content.items.get(&item.def));
    if def.is_some_and(|def| def.kind == ItemKind::HealPotion) {
        return take(c, from, content);
    }
    if c.bag[to].is_some() {
        return Err(InvReject::WrongPlace);
    }
    c.bag[to] = from.take();
    Ok(())
}

/// `None` if there is no such place.
fn at(c: &mut Character, place: Place) -> Option<&mut Option<Item>> {
    match place {
        Place::Worn(slot) => c.gear.get_mut(slot as usize),
        Place::Backpack(place) => c.bag.get_mut(usize::from(place)),
    }
}

/// What is in `from` goes to `to`, and what was there comes back.
fn shift(c: &mut Character, from: Place, to: Place, content: &Content) -> Result<(), InvReject> {
    let moved = at(c, from).and_then(|place| place.clone());
    let moved = moved.ok_or(InvReject::Nothing)?;
    let there = at(c, to).ok_or(InvReject::Nothing)?.clone();
    if from == to {
        return Err(InvReject::Nothing);
    }
    let fits = |item: &Item, slot: Slot| {
        let kind = content.items.get(&item.def).map(|def| &def.kind);
        matches!(kind, Some(ItemKind::Gear { slot: own, .. }) if *own == slot)
    };
    let allowed = match (from, to) {
        (Place::Backpack(_), Place::Backpack(_)) => true,
        (Place::Backpack(_), Place::Worn(slot)) => fits(&moved, slot),
        (Place::Worn(slot), Place::Backpack(_)) => {
            there.as_ref().is_none_or(|item| fits(item, slot))
        }
        (Place::Worn(_), Place::Worn(_)) => false,
    };
    if !allowed {
        return Err(InvReject::WrongPlace);
    }
    *at(c, to).ok_or(InvReject::Nothing)? = Some(moved);
    *at(c, from).ok_or(InvReject::Nothing)? = there;
    Ok(())
}

/// Into the first free place of the backpack.
pub(crate) fn stow(bag: &mut [Option<Item>], from: &mut Option<Item>) -> Result<(), InvReject> {
    if from.is_none() {
        return Err(InvReject::Nothing);
    }
    let free = bag.iter_mut().find(|place| place.is_none());
    // Not in one line with the next: there `take` would come first, and a full bag would lose it.
    let free = free.ok_or(InvReject::BagFull)?;
    *free = from.take();
    Ok(())
}

/// One more tea.
fn pour(c: &mut Character, content: &Content) -> Result<(), InvReject> {
    if !has_room_for_tea(c, content) {
        return Err(InvReject::BagFull);
    }
    c.heals += 1;
    Ok(())
}

fn grow(c: &mut Character, stat: Stat, content: &Content) -> Result<(), InvReject> {
    let gain = growth(c, stat, content).map_or(0, |(gain, _)| gain);
    if gain == 0 {
        return Err(InvReject::StatAtCap);
    }
    *c.base.get_mut(stat) += gain;
    Ok(())
}

#[cfg(test)]
mod tests {
    use glam::Vec2;

    use super::*;
    use crate::character::{CharacterId, effective_stats};
    use crate::defs::{ItemDefId, Tier};
    use crate::testkit;

    const PLACES: u8 = 8;
    const BAG: BagId = BagId(6);

    fn thing(uid: u64, def: &str) -> Option<Item> {
        let def = ItemDefId(def.to_owned());
        Some(Item { uid, def })
    }

    /// The items get the numbers from 100 on.
    fn bag(items: &[&str]) -> Bag {
        Bag {
            id: BAG,
            pos: Vec2::ZERO,
            items: (100..)
                .zip(items)
                .map(|(uid, def)| thing(uid, def))
                .collect(),
            owner: None,
            until: None,
            pending: Vec::new(),
        }
    }

    /// A soldier who carries these. They get the numbers from 10 on.
    fn carrier(items: &[&str]) -> Character {
        let mut c = testkit::soldier();
        c.gear = [thing(1, "musket"), thing(2, "volley"), None, None];
        for (uid, (place, def)) in (10..).zip(c.bag.iter_mut().zip(items)) {
            *place = thing(uid, def);
        }
        c
    }

    /// What comes of it. A refused action must not have changed anything, and only what is dropped is
    /// given back.
    #[track_caller]
    fn act(c: &mut Character, loot: &mut Bag, action: InvAction) -> Result<(), InvReject> {
        let before = (c.clone(), loot.clone());
        let result = apply(c, Some(loot), action, &testkit::content());
        let Ok(dropped) = &result else {
            assert_eq!((&*c, &*loot), (&before.0, &before.1), "{action:?}");
            return result.map(drop);
        };
        assert_ne!((&*c, &*loot), (&before.0, &before.1), "{action:?}");
        let wanted = |item: &&Item| action == InvAction::Drop(item.uid);
        assert_eq!(dropped.as_ref(), before.0.items().find(wanted));
        result.map(drop)
    }

    #[test]
    fn full_bag_refuses_and_keeps_the_item() {
        let mut c = carrier(&["skates"; 8]);
        let mut loot = bag(&["locket", "tea", "cannon"]);
        let full = Err(InvReject::BagFull);
        assert_eq!(act(&mut c, &mut loot, InvAction::Take(BAG, 0)), full);
        assert_eq!(
            act(&mut c, &mut loot, InvAction::Unequip(Slot::Weapon)),
            full
        );
        // Tea does not go into the backpack.
        assert_eq!(act(&mut c, &mut loot, InvAction::TakeAll(BAG)), Ok(()));
        assert_eq!(c.heals, 3);
        assert_eq!(
            loot.items,
            [thing(100, "locket"), None, thing(102, "cannon")]
        );
        assert_eq!(act(&mut c, &mut loot, InvAction::TakeAll(BAG)), full);

        // One place is enough for one of them, and the other one stays.
        assert_eq!(act(&mut c, &mut loot, InvAction::Drop(15)), Ok(()));
        assert_eq!(act(&mut c, &mut loot, InvAction::TakeAll(BAG)), Ok(()));
        assert_eq!(c.bag[5], thing(100, "locket"));
        assert_eq!(loot.items, [None, None, thing(102, "cannon")]);
        // Nothing needs a free place to be swapped.
        assert_eq!(act(&mut c, &mut loot, InvAction::Equip(5)), Ok(()));
        assert_eq!((&c.gear[3], &c.bag[5]), (&thing(100, "locket"), &None));
        assert_eq!(act(&mut c, &mut loot, InvAction::Take(BAG, 2)), Ok(()));
        assert_eq!(act(&mut c, &mut loot, InvAction::Equip(5)), Ok(()));
        assert_eq!(c.gear[0], thing(102, "cannon"));
        assert_eq!(c.bag[5], thing(1, "musket"));
    }

    #[test]
    fn capped_stat_does_not_eat_the_potion() {
        let cap = testkit::content().classes[&carrier(&[]).class].cap;
        assert_eq!((cap.hp, cap.atk), (250, 20));
        for (potion, stat) in testkit::STATS {
            let mut c = carrier(&["skates", potion]);
            *c.base.get_mut(stat) = cap.get(stat);
            let refused = act(&mut c, &mut bag(&[]), InvAction::Use(1));
            assert_eq!(refused, Err(InvReject::StatAtCap));
            assert_eq!(c.bag[1], thing(11, potion));
            // The last step may be a shorter one, but it does not go beyond the cap.
            *c.base.get_mut(stat) = cap.get(stat) - 1;
            assert_eq!(act(&mut c, &mut bag(&[]), InvAction::Use(1)), Ok(()));
            assert_eq!((c.base.get(stat), &c.bag[1]), (cap.get(stat), &None));
        }
    }

    #[test]
    fn ten_potions_reach_the_cap() {
        let content = testkit::content();
        let cap = content.classes[&carrier(&[]).class].cap;
        let mut c = carrier(&[]);
        for (potion, stat) in testkit::STATS {
            let start = c.base.get(stat);
            for n in 1..=10 {
                c.bag[7] = thing(n, potion);
                assert_eq!(act(&mut c, &mut bag(&[]), InvAction::Use(7)), Ok(()));
                let grown = (cap.get(stat) - start) / 10 * n as u32;
                assert_eq!(c.base.get(stat), start + grown, "{potion}");
            }
        }
        assert_eq!(c.base, cap);
        assert_eq!(effective_stats(&c.base, &c.gear, &content), cap);
    }

    #[test]
    fn heals_stack_to_six() {
        let mut c = carrier(&["tea"]);
        c.heals = 4;
        let mut loot = bag(&["tea", "tea", "tea"]);
        assert_eq!(act(&mut c, &mut loot, InvAction::Take(BAG, 1)), Ok(()));
        assert_eq!(c.heals, 5);
        assert_eq!(act(&mut c, &mut loot, InvAction::TakeAll(BAG)), Ok(()));
        assert_eq!(c.heals, 6);
        assert_eq!(loot.items, [None, None, thing(102, "tea")]);
        let full = Err(InvReject::BagFull);
        assert_eq!(act(&mut c, &mut loot, InvAction::Take(BAG, 2)), full);
        assert_eq!(act(&mut c, &mut loot, InvAction::TakeAll(BAG)), full);
        assert_eq!(act(&mut c, &mut loot, InvAction::Use(0)), full);
        c.heals = 5;
        assert_eq!(act(&mut c, &mut loot, InvAction::Use(0)), Ok(()));
        assert_eq!((c.heals, &c.bag[0]), (6, &None));
    }

    #[test]
    fn only_what_is_there_can_be_used_and_only_for_what_it_is_for() {
        let mut c = carrier(&["pot_atk", "skates", "of the past"]);
        let mut loot = bag(&["of the past"]);
        let nothing = Err(InvReject::Nothing);
        for place in [3, PLACES - 1, PLACES, u8::MAX] {
            for action in [
                InvAction::Take(BAG, place),
                InvAction::Use(place),
                InvAction::Equip(place),
            ] {
                assert_eq!(act(&mut c, &mut loot, action), nothing, "{action:?}");
            }
        }
        let armor = InvAction::Unequip(Slot::Armor);
        assert_eq!(act(&mut c, &mut loot, armor), nothing);
        assert_eq!(act(&mut c, &mut bag(&[]), InvAction::TakeAll(BAG)), nothing);
        for action in [InvAction::Take(BAG, 0), InvAction::TakeAll(BAG)] {
            let without = apply(&mut c, None, action, &testkit::content());
            assert_eq!(without.map(drop), nothing);
        }

        let wrong = Err(InvReject::WrongSlot);
        assert_eq!(act(&mut c, &mut loot, InvAction::Equip(0)), wrong);
        assert_eq!(act(&mut c, &mut loot, InvAction::Use(1)), wrong);
        // What the content has forgotten can only be moved and dropped.
        assert_eq!(act(&mut c, &mut loot, InvAction::Equip(2)), wrong);
        assert_eq!(act(&mut c, &mut loot, InvAction::Use(2)), wrong);
        assert_eq!(act(&mut c, &mut loot, InvAction::Take(BAG, 0)), Ok(()));
        assert_eq!(c.bag[3], thing(100, "of the past"));
        assert_eq!(act(&mut c, &mut loot, InvAction::Drop(100)), Ok(()));
        c.gear[3] = thing(9, "of the past");
        assert_eq!(act(&mut c, &mut loot, InvAction::Equip(1)), Ok(()));
        assert_eq!(c.bag[1], thing(9, "of the past"));
    }

    /// The one that is named, wherever the player has it by now, or none.
    #[test]
    fn only_the_thing_that_is_named_is_dropped() {
        let mut c = carrier(&["skates", "cannon", "pot_atk"]);
        let mut loot = bag(&["locket"]);
        // What lies on the rug, what is nowhere, and what are places.
        for uid in [100, 13, 0, u64::MAX] {
            let refused = act(&mut c, &mut loot, InvAction::Drop(uid));
            assert_eq!(refused, Err(InvReject::Nothing), "{uid}");
        }
        // The old weapon has come to the place of the new one, and the new one is worn.
        assert_eq!(act(&mut c, &mut loot, InvAction::Equip(1)), Ok(()));
        assert_eq!(act(&mut c, &mut loot, InvAction::Drop(11)), Ok(()));
        let left = [
            thing(10, "skates"),
            thing(1, "musket"),
            thing(12, "pot_atk"),
        ];
        assert_eq!((&c.gear[0], &c.bag[..3]), (&None, &left[..]));
        let again = act(&mut c, &mut loot, InvAction::Drop(11));
        assert_eq!(again, Err(InvReject::Nothing));
        assert_eq!(act(&mut c, &mut loot, InvAction::Drop(1)), Ok(()));
        assert_eq!(act(&mut c, &mut loot, InvAction::Drop(2)), Ok(()));
        assert_eq!((&c.gear[1], &c.bag[1]), (&None, &None));
        assert_eq!((&c.bag[0], &c.bag[2]), (&left[0], &left[2]));
    }

    #[test]
    fn take_all_takes_the_best_first() {
        let mut content = testkit::content();
        for (id, wanted) in [("locket", Tier::Unique), ("cannon", Tier::T2)] {
            let def = content.items.get_mut(&ItemDefId(id.to_owned())).unwrap();
            let ItemKind::Gear { tier, .. } = &mut def.kind else {
                panic!("{id} is not gear");
            };
            *tier = wanted;
        }
        let take_all = |c: &mut Character, loot: &mut Bag| {
            apply(c, Some(loot), InvAction::TakeAll(BAG), &content).map(drop)
        };
        let carried = |c: &Character| c.bag.clone().map(|p| p.map(|item| item.def.0));

        // One place for two of them.
        let mut c = carrier(&["skates"; 7]);
        let mut loot = bag(&["pot_hp", "locket"]);
        assert_eq!(take_all(&mut c, &mut loot), Ok(()));
        assert_eq!(c.bag[7], thing(101, "locket"));
        assert_eq!(loot.items, [thing(100, "pot_hp"), None]);

        // Tea needs no place. Of equals, the first in the bag comes first.
        let mut c = carrier(&[]);
        c.heals = 0;
        let mut loot = bag(&[
            "of the past",
            "pot_hp",
            "skates",
            "tea",
            "cannon",
            "musket",
            "locket",
        ]);
        assert_eq!(take_all(&mut c, &mut loot), Ok(()));
        let best = [
            "locket",
            "cannon",
            "skates",
            "musket",
            "pot_hp",
            "of the past",
        ];
        let carried = carried(&c);
        assert_eq!(carried.iter().flatten().collect::<Vec<_>>(), best);
        assert_eq!((c.heals, loot.has_any()), (1, false));
    }

    /// What is shown before a click has to be what the click does.
    #[test]
    fn what_can_be_taken_is_what_take_takes() {
        let content = testkit::content();
        let cap = content.classes[&carrier(&[]).class].cap;
        for (def, carried, heals) in [
            ("skates", 7, 6),
            ("skates", 8, 0),
            ("pot_atk", 8, 0),
            ("of the past", 8, 0),
            ("tea", 8, 5),
            ("tea", 0, 6),
        ] {
            let mut c = carrier(&["skates"; 8][..carried]);
            c.heals = heals;
            let item = thing(100, def).unwrap();
            let asked = can_take(&c, &item, &content);
            let done = apply(
                &mut c,
                Some(&mut bag(&[def])),
                InvAction::Take(BAG, 0),
                &content,
            );
            assert_eq!(asked, done.is_ok(), "{def} {carried} {heals}");
        }
        let mut c = carrier(&[]);
        for base in [cap.atk - 1, cap.atk, cap.atk + 1] {
            c.base.atk = base;
            let (gain, limit) = growth(&c, Stat::Atk, &content).unwrap();
            assert_eq!((gain, limit), (u32::from(base < cap.atk), cap.atk));
        }
    }

    #[test]
    fn a_full_store_has_no_room_for_tea() {
        let content = testkit::content();
        let max = content.rules.player.heal_max;
        let mut c = carrier(&[]);
        // More than that is left over if the rules have changed.
        for (heals, room) in [(0, true), (max - 1, true), (max, false), (max + 1, false)] {
            c.heals = heals;
            assert_eq!(has_room_for_tea(&c, &content), room, "{heals} of {max}");
        }
    }

    fn moves(from: Place, to: Place) -> InvAction {
        InvAction::Move { from, to }
    }

    #[test]
    fn a_thing_moves_to_a_free_place_of_the_backpack() {
        let mut c = carrier(&["skates"]);
        let action = moves(Place::Backpack(0), Place::Backpack(PLACES - 1));
        assert_eq!(act(&mut c, &mut bag(&[]), action), Ok(()));
        assert_eq!((&c.bag[0], &c.bag[7]), (&None, &thing(10, "skates")));
    }

    #[test]
    fn two_things_of_the_backpack_change_places() {
        let mut c = carrier(&["skates", "pot_atk"]);
        let action = moves(Place::Backpack(0), Place::Backpack(1));
        assert_eq!(act(&mut c, &mut bag(&[]), action), Ok(()));
        let swapped = [thing(11, "pot_atk"), thing(10, "skates")];
        assert_eq!(c.bag[..2], swapped);
    }

    #[test]
    fn gear_is_put_on_by_moving_and_the_old_comes_back() {
        let mut c = carrier(&["pot_atk", "cannon", "skates"]);
        let weapon = moves(Place::Backpack(1), Place::Worn(Slot::Weapon));
        assert_eq!(act(&mut c, &mut bag(&[]), weapon), Ok(()));
        assert_eq!(c.gear[0], thing(11, "cannon"));
        assert_eq!(c.bag[1], thing(1, "musket"));
        // Onto a free slot, and the place is left empty.
        let ring = moves(Place::Backpack(2), Place::Worn(Slot::Ring));
        assert_eq!(act(&mut c, &mut bag(&[]), ring), Ok(()));
        assert_eq!((&c.gear[3], &c.bag[2]), (&thing(12, "skates"), &None));
    }

    #[test]
    fn only_gear_of_that_kind_goes_onto_a_slot() {
        let mut c = carrier(&["pot_atk", "skates", "of the past"]);
        let wrong = Err(InvReject::WrongPlace);
        for place in 0..3 {
            for slot in [Slot::Weapon, Slot::Armor] {
                let action = moves(Place::Backpack(place), Place::Worn(slot));
                assert_eq!(act(&mut c, &mut bag(&[]), action), wrong, "{action:?}");
            }
        }
    }

    #[test]
    fn a_worn_thing_moves_to_a_free_place() {
        let mut c = carrier(&["skates"]);
        let action = moves(Place::Worn(Slot::Weapon), Place::Backpack(4));
        assert_eq!(act(&mut c, &mut bag(&[]), action), Ok(()));
        assert_eq!((&c.gear[0], &c.bag[4]), (&None, &thing(1, "musket")));
    }

    #[test]
    fn a_worn_thing_changes_with_gear_of_its_kind_only() {
        let mut c = carrier(&["pot_atk", "skates", "of the past", "cannon"]);
        let from = Place::Worn(Slot::Weapon);
        for place in 0..3 {
            let action = moves(from, Place::Backpack(place));
            let refused = act(&mut c, &mut bag(&[]), action);
            assert_eq!(refused, Err(InvReject::WrongPlace), "{action:?}");
        }
        let action = moves(from, Place::Backpack(3));
        assert_eq!(act(&mut c, &mut bag(&[]), action), Ok(()));
        assert_eq!(c.gear[0], thing(13, "cannon"));
        assert_eq!(c.bag[3], thing(1, "musket"));
    }

    #[test]
    fn nothing_moves_between_two_slots() {
        let mut c = carrier(&[]);
        for to in [Slot::Ability, Slot::Ring] {
            let action = moves(Place::Worn(Slot::Weapon), Place::Worn(to));
            let refused = act(&mut c, &mut bag(&[]), action);
            assert_eq!(refused, Err(InvReject::WrongPlace), "{action:?}");
        }
    }

    #[test]
    fn a_move_from_nowhere_or_to_nowhere_is_nothing() {
        let mut c = carrier(&["skates"]);
        let held = Place::Backpack(0);
        let weapon = Place::Worn(Slot::Weapon);
        for (from, to) in [
            (Place::Backpack(1), held),
            (Place::Worn(Slot::Armor), held),
            (Place::Backpack(PLACES), held),
            (held, held),
            (weapon, weapon),
            (held, Place::Backpack(PLACES)),
            (weapon, Place::Backpack(u8::MAX)),
        ] {
            let refused = act(&mut c, &mut bag(&[]), moves(from, to));
            assert_eq!(refused, Err(InvReject::Nothing), "{from:?} {to:?}");
        }
    }

    #[test]
    fn a_thing_is_taken_to_the_place_that_is_named() {
        let mut c = carrier(&[]);
        let mut loot = bag(&["locket", "cannon"]);
        let action = InvAction::TakeTo(BAG, 1, 5);
        assert_eq!(act(&mut c, &mut loot, action), Ok(()));
        assert_eq!(c.bag[5], thing(101, "cannon"));
        assert_eq!(c.bag.iter().flatten().count(), 1);
        assert_eq!(loot.items, [thing(100, "locket"), None]);
    }

    #[test]
    fn nothing_is_taken_to_a_place_that_is_full() {
        let mut c = carrier(&["skates"]);
        let mut loot = bag(&["locket"]);
        let full = act(&mut c, &mut loot, InvAction::TakeTo(BAG, 0, 0));
        assert_eq!(full, Err(InvReject::WrongPlace));
        for (place, to) in [(1, 1), (u8::MAX, 1), (0, PLACES), (0, u8::MAX)] {
            let action = InvAction::TakeTo(BAG, place, to);
            let refused = act(&mut c, &mut loot, action);
            assert_eq!(refused, Err(InvReject::Nothing), "{action:?}");
        }
        loot.items[0] = None;
        let empty = act(&mut c, &mut loot, InvAction::TakeTo(BAG, 0, 1));
        assert_eq!(empty, Err(InvReject::Nothing));
        let action = InvAction::TakeTo(BAG, 0, 1);
        let before = c.clone();
        let without = apply(&mut c, None, action, &testkit::content());
        assert_eq!(without.map(drop), Err(InvReject::Nothing));
        assert_eq!(c, before);
    }

    #[test]
    fn tea_goes_to_the_tea_wherever_it_is_sent() {
        let mut c = carrier(&["skates"]);
        c.heals = 5;
        let mut loot = bag(&["tea", "tea", "tea"]);
        // Also to a place that is taken.
        assert_eq!(act(&mut c, &mut loot, InvAction::TakeTo(BAG, 0, 0)), Ok(()));
        assert_eq!((c.heals, &c.bag[0]), (6, &thing(10, "skates")));
        let full = act(&mut c, &mut loot, InvAction::TakeTo(BAG, 1, 3));
        assert_eq!(full, Err(InvReject::BagFull));
        c.heals = 0;
        assert_eq!(act(&mut c, &mut loot, InvAction::TakeTo(BAG, 1, 3)), Ok(()));
        assert_eq!((c.heals, &c.bag[3]), (1, &None));
        assert_eq!(loot.items, [None, None, thing(102, "tea")]);
        // But not to a place that there is not.
        let nowhere = act(&mut c, &mut loot, InvAction::TakeTo(BAG, 2, PLACES));
        assert_eq!(nowhere, Err(InvReject::Nothing));
    }

    /// However wildly someone clicks, each thing is in one place, and it goes only where it should.
    #[test]
    fn nothing_is_lost_or_doubled() {
        const KINDS: [&str; 7] = [
            "musket", "cannon", "volley", "skates", "locket", "pot_hp", "tea",
        ];
        let mut number = 12345_u32;
        let mut dice = |sides: usize| {
            number = number.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (number >> 16) as usize % sides
        };
        let content = testkit::content();
        let mut c = carrier(&KINDS);
        c.heals = 0;
        c.id = CharacterId::MAX;
        let mut loot = bag(&[]);
        let (mut born, mut done) = (1000, 0);
        for _ in 0..25_000 {
            if dice(20) == 0 {
                loot.items = (born..)
                    .zip(0..dice(9))
                    .map(|(uid, _)| thing(uid, KINDS[dice(7)]))
                    .collect();
                born += 10;
            }
            let place = dice(10) as u8;
            // Of everything there is, so also of what is worn or lies on the rug.
            let uids = c.items().chain(loot.items.iter().flatten());
            let uids: Vec<_> = uids.map(|item| item.uid).chain([0]).collect();
            let uid = uids[dice(uids.len())];
            let had = c.items().any(|item| item.uid == uid);
            let slots = [Slot::Weapon, Slot::Ability, Slot::Armor, Slot::Ring];
            let any = |dice: &mut dyn FnMut(usize) -> usize| match dice(3) {
                0 => Place::Worn(slots[dice(4)]),
                _ => Place::Backpack(dice(10) as u8),
            };
            let action = match dice(16) {
                0..=3 => InvAction::Take(BAG, place),
                4 => InvAction::TakeAll(BAG),
                5 | 6 => InvAction::Use(place),
                7 | 8 => InvAction::Equip(place),
                9 | 10 => InvAction::Unequip(slots[dice(4)]),
                11 => InvAction::Drop(uid),
                12 | 13 => InvAction::Move {
                    from: any(&mut dice),
                    to: any(&mut dice),
                },
                _ => InvAction::TakeTo(BAG, place, dice(10) as u8),
            };
            let all = |c: &Character, loot: &Bag| {
                let items = c.items().chain(loot.items.iter().flatten());
                let mut items: Vec<_> = items.map(|item| (item.uid, item.def.0.clone())).collect();
                items.sort();
                items
            };
            let (before, heals, hp) = (all(&c, &loot), c.heals, c.base.hp);
            let target = c.bag.get(usize::from(place)).cloned().flatten();
            if act(&mut c, &mut loot, action).is_err() {
                continue;
            }
            done += 1;
            let after = all(&c, &loot);
            let gone: Vec<_> = before.iter().filter(|item| !after.contains(item)).collect();
            assert_eq!(
                before.len(),
                after.len() + gone.len(),
                "{action:?} doubles something"
            );
            let teas = usize::from(c.heals - heals);
            match action {
                InvAction::Take(..) | InvAction::TakeAll(_) | InvAction::TakeTo(..) => {
                    assert_eq!(gone.len(), teas);
                    assert!(gone.iter().all(|(_, def)| def == "tea"));
                }
                InvAction::Use(_) => {
                    assert_eq!(gone.len(), 1);
                    assert_eq!(gone[0].0, target.unwrap().uid);
                    assert_eq!(teas + usize::from(c.base.hp > hp), 1);
                }
                InvAction::Drop(uid) => {
                    assert_eq!(gone.len(), 1);
                    assert!(gone[0].0 == uid && had);
                }
                InvAction::Equip(_) | InvAction::Unequip(_) | InvAction::Move { .. } => {
                    assert_eq!(gone.len(), 0);
                }
            }
            for (slot, item) in slots.iter().zip(&c.gear) {
                let Some(item) = item else { continue };
                let kind = &content.items[&item.def].kind;
                assert!(matches!(kind, ItemKind::Gear { slot: s, .. } if s == slot));
            }
            // There is always something to drink again.
            c.heals %= 6;
            c.base.hp = 200 + c.base.hp % 50;
        }
        assert!(done > 5000, "only {done} actions were possible");
    }
}
