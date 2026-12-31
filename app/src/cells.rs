//! Which things of the bag on the rug are seen. It can have more of them than there are cells.

use sim::character::Item;
use sim::defs::{Content, ItemKind, Tier};
use sim::loot::LootBag;

/// How many there are beside the backpack.
const CELLS: usize = 8;
/// For so many seconds, a thing that has come to the place of another one cannot be taken: the click
/// was meant for the other one.
const SETTLING: f64 = 0.4;

#[derive(Default)]
pub(crate) struct Cells {
    /// As it was last seen.
    bag: Option<LootBag>,
    cells: [Option<Cell>; CELLS],
}

#[derive(Clone, Copy)]
struct Cell {
    /// The place in the bag, which is another one than that of the cell.
    place: u8,
    /// When it has come there. `None` if nothing was there before.
    since: Option<f64>,
}

impl Cells {
    /// Fills the cells that have become empty. The others stay as they are, so that nothing moves
    /// below the mouse.
    pub fn go_on(&mut self, now: f64, bag: Option<&LootBag>, content: &Content) {
        if self.bag.as_ref() == bag {
            return;
        }
        let since = self.bag.is_some().then_some(now);
        let old = self.bag.take();
        self.bag = bag.cloned();
        let Some(bag) = bag else {
            self.cells = Default::default();
            return;
        };
        if !old.is_some_and(|old| is_same(&old, bag)) {
            self.cells = Default::default();
        }

        let mut hidden: Vec<(u8, &Item)> = Vec::new();
        for (place, item) in (0..=u8::MAX).zip(&bag.items) {
            let cell = self.cells.iter_mut().find(|cell| is_of(cell, place));
            match (item, cell) {
                (Some(item), None) => hidden.push((place, item)),
                (None, Some(cell)) => *cell = None,
                _ => {}
            }
        }
        let free = self.cells.iter_mut().filter(|cell| cell.is_none());
        let free: Vec<_> = free.collect();
        // If there is room for all of them, they lie there as they fell.
        if hidden.len() > free.len() {
            hidden.sort_by_key(|(_, item)| rank(item, content));
        }
        for (cell, (place, _)) in free.into_iter().zip(hidden) {
            *cell = Some(Cell { place, since });
        }
    }

    /// The places in the bag of what is in the cells, one after the other.
    pub fn places(&self) -> impl Iterator<Item = Option<u8>> {
        self.cells.iter().map(|cell| cell.map(|cell| cell.place))
    }

    /// How many things have no cell.
    pub fn hidden(&self) -> usize {
        let items = self.bag.iter().flat_map(|bag| &bag.items);
        items.flatten().count() - self.cells.iter().flatten().count()
    }

    /// Whether what is at `place` of the bag has only just taken the cell of something else.
    pub fn is_settling(&self, now: f64, place: u8) -> bool {
        let cell = self.cells.iter().find(|cell| is_of(cell, place));
        let since = cell.and_then(|cell| cell.as_ref()?.since);
        since.is_some_and(|since| now - since < SETTLING)
    }
}

fn is_of(cell: &Option<Cell>, place: u8) -> bool {
    cell.is_some_and(|cell| cell.place == place)
}

/// Things only ever leave a bag. A new one is full, so it differs in at least one of them.
fn is_same(old: &LootBag, new: &LootBag) -> bool {
    let both = old.items.iter().zip(&new.items);
    let mut both = both.filter_map(|(old, new)| old.as_ref().zip(new.as_ref()));
    (old.pos, old.items.len()) == (new.pos, new.items.len()) && both.all(|(old, new)| old == new)
}

/// What is worth more has less of it.
fn rank(item: &Item, content: &Content) -> (u8, u8) {
    match content.items.get(&item.def).map(|def| &def.kind) {
        Some(ItemKind::Gear { tier, .. }) => (0, Tier::Unique as u8 - *tier as u8),
        Some(ItemKind::StatPotion(_)) => (1, 0),
        Some(ItemKind::HealPotion) => (2, 0),
        None => (3, 0),
    }
}
