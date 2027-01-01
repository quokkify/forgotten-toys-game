//! What the presses on the things ask of the server. A thing is acted on by a double click.

use client::ViewState;
use protocol::Notice;
use sim::EntityId;
use sim::character::{Character, Item};
use sim::defs::{Content, ItemKind, Slot};
use sim::inventory::{InvAction, InvReject, Place, apply};
use sim::loot::Bag;

use crate::cells::Cells;

/// For how many seconds a place takes no press while its answer is on the way.
const LONGEST_LOCK: f64 = 1.0;
/// For how many seconds it is still told what is left of a bag that was to be emptied.
const LONGEST_TRIP: f64 = 5.0;
/// So soon after the first, in seconds, a second click on a thing makes a double one. A second
/// `TakeAll` is then by mistake. After a double click, only a pause this long ends the run of clicks.
const DOUBLE_CLICK: f64 = 0.4;
/// A worn button gives two clicks for one. None that drops something comes sooner after the first.
const BOUNCE: f64 = 0.15;
/// How many seconds there are to press again.
const MARK_TIME: f64 = 2.0;
/// As long as one of the server.
const NOTICE_TIME: f64 = 5.0;
const LEFT_OVER: &str = "В мешке ещё есть вещи";
const UNKNOWN: &str = "Игра не знает эту вещь. Её можно только хранить или выбросить на пол";

/// Where a thing can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Spot {
    Worn(Slot),
    Backpack(u8),
    /// In the bag on the rug.
    Bag(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Press {
    /// Twice, it takes, wears, drinks or takes off what is there.
    Left(Spot),
    /// Twice, it drops what is there on the floor.
    Right(Spot),
    TakeAll,
}

/// What a drag has picked up.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the panel starts dragging things once it has moved to the right"
    )
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Dragged {
    pub from: Spot,
    /// The `Item::uid` of the thing that was there when the drag began, not when it is let go.
    pub uid: u64,
}

/// Where a thing that is dragged is let go.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the panel starts dragging things once it has moved to the right"
    )
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Spot(Spot),
    Floor,
}

/// What the player has and what lies on the rug for it, as the server has told last.
#[derive(Clone, Copy)]
pub(crate) struct Things<'a> {
    pub you: EntityId,
    pub character: &'a Character,
    /// The one that `client::nearest_bag` picks.
    pub bag: Option<&'a Bag>,
    pub content: &'a Content,
}

impl<'a> Things<'a> {
    /// What is there.
    pub fn at(&self, spot: Spot) -> Option<&'a Item> {
        let place = match spot {
            Spot::Worn(slot) => self.character.gear.get(slot as usize),
            Spot::Backpack(place) => self.character.bag.get(usize::from(place)),
            Spot::Bag(place) => self.bag?.items.get(usize::from(place)),
        };
        place?.as_ref()
    }
}

/// What has made a request.
enum Asked {
    Press(Press),
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the panel starts dragging things once it has moved to the right"
        )
    )]
    Drag,
}

impl PartialEq<Press> for Asked {
    fn eq(&self, press: &Press) -> bool {
        matches!(self, Self::Press(own) if own == press)
    }
}

/// A request that the server has not answered yet.
struct Waiting {
    press: Asked,
    /// The places it is about, with what was there. As soon as one of them changes, the server has
    /// done it, or another player was quicker at a bag for everyone: then the next press may come too
    /// early, and at worst the server says that nothing is there. The same goes for `TakeTo`: the bag
    /// changes before the character, so for a moment its cell of the backpack is open and still looks
    /// free.
    was: Vec<(Spot, Option<Item>)>,
    since: f64,
}

/// How everything was when the player asked for the whole bag.
struct Wanted {
    character: Character,
    bag: Bag,
    since: f64,
}

/// What will be dropped if it is pressed once more.
struct Marked {
    spot: Spot,
    item: Item,
    since: f64,
}

#[derive(Default)]
pub(crate) struct Hands {
    now: f64,
    /// Whose things they are. `None` outside the world.
    you: Option<EntityId>,
    waiting: Vec<Waiting>,
    wanted: Option<Wanted>,
    marked: Option<Marked>,
    /// The last press, with the `Item::uid` of the thing if it was a click on one.
    last: Option<(Press, Option<u64>, f64)>,
    /// The places a double click has acted on, with when each was clicked last.
    acted: Vec<(Spot, f64)>,
    /// With the time it was said.
    notice: Option<(&'static str, f64)>,
    /// What the server has said last.
    heard: Option<String>,
    /// What the player sees of the bag on the rug.
    pub cells: Cells,
}

impl Hands {
    /// Goes on to `now`, in seconds. There are no things outside the world.
    pub fn go_on(&mut self, now: f64, things: Option<Things>, view: &ViewState) {
        self.now = now;
        let you = things.map(|things| things.you);
        // After a portal or an escape, nothing that was begun before goes on.
        if self.you != you {
            *self = Self {
                now,
                you,
                ..Self::default()
            };
        }
        let Some(things) = things else { return };
        if self.heard != view.notice {
            self.heard.clone_from(&view.notice);
            // It is the answer to one of them, and nobody knows to which.
            if self.heard.is_some() {
                self.waiting.clear();
                self.wanted = None;
                self.notice = None;
            }
        }
        self.cells.go_on(now, things.bag, things.content);
        let fresh = |since: f64, life: f64| now - since < life;
        self.waiting.retain(|waiting| {
            let same = |(spot, item): &(Spot, Option<Item>)| things.at(*spot) == item.as_ref();
            fresh(waiting.since, LONGEST_LOCK) && waiting.was.iter().all(same)
        });
        self.marked.take_if(|marked| {
            !fresh(marked.since, MARK_TIME) || things.at(marked.spot) != Some(&marked.item)
        });
        self.notice
            .take_if(|(_, since)| !fresh(*since, NOTICE_TIME));
        self.wanted
            .take_if(|wanted| !fresh(wanted.since, LONGEST_TRIP));
        if self
            .wanted
            .as_ref()
            .is_some_and(|wanted| wanted.is_done(things, &view.loot))
        {
            self.wanted = None;
            self.say(LEFT_OVER);
        }
    }

    /// In `loot` are the bags out of reach too.
    pub fn press(&mut self, press: Press, things: Things, loot: &[Bag]) -> Option<InvAction> {
        let uid = match press {
            Press::Left(spot) => things.at(spot).map(|item| item.uid),
            Press::Right(_) | Press::TakeAll => None,
        };
        let last = self.last.replace((press, uid, self.now));
        let again = last.is_some_and(|(last, was, at)| {
            (last, was) == (press, uid) && self.now - at < DOUBLE_CLICK
        });
        let marked = self.marked.take();
        let (action, spots) = match press {
            Press::TakeAll => {
                let Some(bag) = things.bag.filter(|bag| bag.has_any()) else {
                    if loot.iter().any(Bag::has_any) {
                        self.say(Notice::Inv(InvReject::TooFar).text());
                    }
                    return None;
                };
                if again || self.waiting.iter().any(|waiting| waiting.press == press) {
                    return None;
                }
                self.wanted = Some(Wanted {
                    character: things.character.clone(),
                    bag: bag.clone(),
                    since: self.now,
                });
                let places = 0..bag.items.len().min(usize::from(u8::MAX));
                let spots = places.map(|place| Spot::Bag(place as u8));
                (InvAction::TakeAll(bag.id), spots.collect())
            }
            Press::Left(spot) => {
                // However long a run of quick clicks is, it acts once.
                let now = self.now;
                self.acted.retain(|(_, at)| now - at < DOUBLE_CLICK);
                if let Some((_, at)) = self.acted.iter_mut().find(|(place, _)| *place == spot) {
                    *at = now;
                    return None;
                }
                let item = things.at(spot)?;
                if self.is_waiting(spot) {
                    self.last = None;
                    return None;
                }
                if !again {
                    return None;
                }
                match (spot, things.content.items.get(&item.def)) {
                    (Spot::Bag(place), _) => (InvAction::Take(things.bag?.id, place), vec![spot]),
                    (Spot::Worn(slot), _) => (InvAction::Unequip(slot), vec![spot]),
                    (Spot::Backpack(place), Some(def)) => match def.kind {
                        // What is worn now comes to the same place.
                        ItemKind::Gear { slot, .. } => {
                            (InvAction::Equip(place), vec![spot, Spot::Worn(slot)])
                        }
                        ItemKind::StatPotion(_) | ItemKind::HealPotion => {
                            (InvAction::Use(place), vec![spot])
                        }
                    },
                    (Spot::Backpack(_), None) => {
                        self.say(UNKNOWN);
                        return None;
                    }
                }
            }
            Press::Right(spot) => {
                if !matches!(spot, Spot::Backpack(_)) || self.is_waiting(spot) {
                    return None;
                }
                let item = things.at(spot)?;
                let Some(marked) =
                    marked.filter(|marked| marked.spot == spot && marked.item == *item)
                else {
                    self.marked = Some(Marked {
                        spot,
                        item: item.clone(),
                        since: self.now,
                    });
                    return None;
                };
                if self.now - marked.since < BOUNCE {
                    self.marked = Some(marked);
                    return None;
                }
                (InvAction::Drop(item.uid), vec![spot])
            }
        };
        if let Press::Left(spot) = press {
            self.acted.push((spot, self.now));
        }
        self.wait_for(Asked::Press(press), spots, things);
        Some(action)
    }

    /// Whether the thing may be put there: as far as the server has told, it would agree, and neither
    /// place waits. `what.uid` is the one read when the thing was picked up, not at release: if
    /// another thing or none is there now, the answer is no.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the panel starts dragging things once it has moved to the right"
        )
    )]
    pub fn can_drag(&self, what: Dragged, to: Target, things: Things) -> bool {
        self.dragged(what, to, things).is_some()
    }

    /// What to send when the thing is let go. Both places wait then, as after a press. `what.uid` is
    /// the one read when the thing was picked up, not at release: nothing is asked for another thing
    /// that has come to its place.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the panel starts dragging things once it has moved to the right"
        )
    )]
    pub fn drag(&mut self, what: Dragged, to: Target, things: Things) -> Option<InvAction> {
        // Something else has been done: no click and no mark from before it counts.
        self.last = None;
        self.marked = None;
        let (action, spots) = self.dragged(what, to, things)?;
        self.wait_for(Asked::Drag, spots, things);
        Some(action)
    }

    /// What a drag asks for, with the places it is about.
    fn dragged(&self, what: Dragged, to: Target, things: Things) -> Option<(InvAction, Vec<Spot>)> {
        let from = what.from;
        let item = things.at(from).filter(|item| item.uid == what.uid)?;
        let spots = match to {
            Target::Spot(to) => vec![from, to],
            Target::Floor => vec![from],
        };
        if spots.iter().any(|&spot| self.is_waiting(spot)) {
            return None;
        }
        let own = |spot| match spot {
            Spot::Worn(slot) => Some(Place::Worn(slot)),
            Spot::Backpack(place) => Some(Place::Backpack(place)),
            Spot::Bag(_) => None,
        };
        let action = match (from, to) {
            (Spot::Bag(place), Target::Spot(Spot::Backpack(to))) => {
                InvAction::TakeTo(things.bag?.id, place, to)
            }
            (Spot::Bag(_), _) => return None,
            (_, Target::Floor | Target::Spot(Spot::Bag(_))) => InvAction::Drop(item.uid),
            (_, Target::Spot(to)) => InvAction::Move {
                from: own(from)?,
                to: own(to)?,
            },
        };
        // Tried on copies, so that what is lit up is what the server will agree to.
        let (mut character, mut bag) = (things.character.clone(), things.bag.cloned());
        apply(&mut character, bag.as_mut(), action, things.content).ok()?;
        Some((action, spots))
    }

    fn wait_for(&mut self, press: Asked, spots: Vec<Spot>, things: Things) {
        self.waiting.push(Waiting {
            press,
            was: spots
                .into_iter()
                .map(|spot| (spot, things.at(spot).cloned()))
                .collect(),
            since: self.now,
        });
    }

    fn say(&mut self, text: &'static str) {
        self.notice = Some((text, self.now));
    }

    /// Whether nothing can be done there now: the server has still to answer what was asked last, or
    /// the thing has only just come there.
    pub fn is_waiting(&self, spot: Spot) -> bool {
        let settling = |place| self.cells.is_settling(self.now, place);
        self.waiting.iter().any(|waiting| waiting.is_about(spot))
            || matches!(spot, Spot::Bag(place) if settling(place))
    }

    /// Whether one more press drops what is there.
    pub fn is_marked(&self, spot: Spot) -> bool {
        let marked = self.marked.as_ref();
        marked.is_some_and(|marked| marked.spot == spot)
    }

    /// What the server does not tell the player by itself.
    pub fn notice(&self) -> Option<&'static str> {
        self.notice.map(|(text, _)| text)
    }
}

impl Waiting {
    fn is_about(&self, spot: Spot) -> bool {
        self.was.iter().any(|(place, _)| *place == spot)
    }
}

impl Wanted {
    /// Whether the player has got all there is room for, and something is left. The bag and the
    /// backpack change one after the other, and by then the player may have run on. So the bag is
    /// looked for in `loot`, which has those out of reach too.
    fn is_done(&self, things: Things, loot: &[Bag]) -> bool {
        let Some(bag) = loot.iter().find(|bag| bag.id == self.bag.id) else {
            return false;
        };
        if *things.character == self.character || *bag == self.bag {
            return false;
        }
        let (mut character, mut bag) = (things.character.clone(), bag.clone());
        let more = apply(
            &mut character,
            Some(&mut bag),
            InvAction::TakeAll(self.bag.id),
            things.content,
        );
        more == Err(InvReject::BagFull)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::LazyLock;

    use glam::Vec2;
    use sim::defs::ItemDefId;
    use sim::loot::BagId;

    use super::*;

    static CONTENT: LazyLock<Content> = LazyLock::new(|| {
        let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../data");
        content::load(data.as_ref()).unwrap().content
    });

    fn item(uid: u64, def: &str) -> Option<Item> {
        let def = ItemDefId(def.to_owned());
        Some(Item { uid, def })
    }

    /// What `bag` makes.
    pub(crate) const BAG: BagId = BagId(6);

    /// As a boss leaves it for the player.
    pub(crate) fn bag(pos: Vec2, items: Vec<Option<Item>>) -> sim::loot::Bag {
        sim::loot::Bag {
            id: BAG,
            pos,
            items,
            owner: Some(1),
            until: None,
            pending: Vec::new(),
        }
    }

    /// What the server knows, with a way to do there what is asked.
    struct World {
        hands: Hands,
        character: Character,
        bag: Option<sim::loot::Bag>,
        /// Whether the player has walked out of the reach of the bag. It is still told of it.
        away: bool,
        view: ViewState,
        you: EntityId,
    }

    impl World {
        fn new(backpack: [Option<Item>; 8], things: Vec<Option<Item>>) -> Self {
            let (class, def) = CONTENT.classes.first_key_value().unwrap();
            let mut character = Character::new(class.clone(), def, || 1);
            character.bag = backpack;
            Self {
                hands: Hands::default(),
                character,
                bag: (!things.is_empty()).then(|| bag(Vec2::ZERO, things)),
                away: false,
                view: ViewState::default(),
                you: EntityId(1),
            }
        }

        /// With one thing of every kind in the backpack and in the bag.
        fn rich() -> Self {
            let things = |uid| {
                [
                    item(uid, "musket_t3"),
                    item(uid + 1, "pot_def"),
                    item(uid + 2, "lost_long_ago"),
                    None,
                ]
            };
            let [a, b, c, _] = things(10);
            let backpack = [a, b, c, None, None, None, None, None];
            Self::new(backpack, things(20).into())
        }

        fn go_on(&mut self, now: f64) {
            self.view.loot = self.bag.iter().cloned().collect();
            let things = Things {
                you: self.you,
                character: &self.character,
                bag: self.bag.as_ref().filter(|_| !self.away),
                content: &CONTENT,
            };
            self.hands.go_on(now, Some(things), &self.view);
        }

        fn press(&mut self, now: f64, press: Press) -> Option<InvAction> {
            self.go_on(now);
            let things = Things {
                you: self.you,
                character: &self.character,
                bag: self.bag.as_ref().filter(|_| !self.away),
                content: &CONTENT,
            };
            self.hands.press(press, things, &self.view.loot)
        }

        /// A double click. The first of the two asks for nothing.
        fn twice(&mut self, now: f64, press: Press) -> Option<InvAction> {
            assert_eq!(self.press(now, press), None, "one click at {now}");
            self.press(now, press)
        }

        /// The answer of the server. Its two parts come one after the other.
        fn answer(&mut self, now: f64, action: InvAction) {
            let mut character = self.character.clone();
            let done = apply(&mut character, self.bag.as_mut(), action, &CONTENT);
            self.bag = self.bag.take().filter(sim::loot::Bag::has_any);
            self.go_on(now);
            match done {
                Ok(_) => self.character = character,
                Err(reject) => {
                    let notice = protocol::Notice::Inv(reject).text();
                    self.view.notice = Some(notice.to_owned());
                }
            }
            self.go_on(now);
        }
    }

    use Spot::{Backpack, Bag, Worn};

    #[test]
    fn a_press_does_what_the_thing_is_for() {
        for (spot, action) in [
            (Bag(0), Some(InvAction::Take(BAG, 0))),
            (Bag(1), Some(InvAction::Take(BAG, 1))),
            // Whatever it is, it can be taken.
            (Bag(2), Some(InvAction::Take(BAG, 2))),
            (Bag(3), None),
            (Bag(4), None),
            (Backpack(0), Some(InvAction::Equip(0))),
            (Backpack(1), Some(InvAction::Use(1))),
            (Backpack(3), None),
            (Backpack(200), None),
            (Worn(Slot::Weapon), Some(InvAction::Unequip(Slot::Weapon))),
            (Worn(Slot::Ability), Some(InvAction::Unequip(Slot::Ability))),
            (Worn(Slot::Ring), None),
        ] {
            let mut world = World::rich();
            assert_eq!(world.twice(1.0, Press::Left(spot)), action, "{spot:?}");
            assert_eq!(world.hands.notice(), None, "{spot:?}");
            assert_eq!(world.hands.is_waiting(spot), action.is_some(), "{spot:?}");
        }
        let mut world = World::new(Default::default(), vec![None, item(5, "tea")]);
        world.character.bag[2] = item(6, "tea");
        let tea = world.twice(1.0, Press::Left(Backpack(2)));
        assert_eq!(tea, Some(InvAction::Use(2)));
        assert_eq!(
            world.press(1.0, Press::TakeAll),
            Some(InvAction::TakeAll(BAG))
        );
        world.bag = None;
        assert_eq!(world.press(9.0, Press::TakeAll), None);
    }

    /// The server would only say that things are worn and potions are drunk.
    #[test]
    fn an_unknown_thing_is_explained_without_the_server() {
        let mut world = World::rich();
        assert_eq!(world.press(1.0, Press::Left(Backpack(2))), None);
        assert_eq!(world.hands.notice(), None);
        assert_eq!(world.press(1.0, Press::Left(Backpack(2))), None);
        let notice = world.hands.notice().expect("nothing is said");
        assert!(notice.contains("выбросить на пол"), "{notice}");
        world.go_on(5.9);
        assert_eq!(world.hands.notice(), Some(notice));
        world.go_on(6.1);
        assert_eq!(world.hands.notice(), None);

        // What the server says next is news.
        world.twice(7.0, Press::Left(Backpack(2)));
        assert!(world.hands.notice().is_some());
        world.view.notice = Some("Подойдите ближе к мешку".to_owned());
        world.go_on(7.1);
        assert_eq!(world.hands.notice(), None);
    }

    #[test]
    fn a_place_asks_once_until_it_is_answered() {
        for (spot, twin) in [
            (Bag(0), Bag(0)),
            (Backpack(0), Backpack(0)),
            (Backpack(1), Backpack(1)),
            (Worn(Slot::Weapon), Worn(Slot::Weapon)),
            // It is on its way there.
            (Backpack(0), Worn(Slot::Weapon)),
        ] {
            // Until something is heard, for a second.
            let mut world = World::rich();
            assert!(world.twice(1.0, Press::Left(spot)).is_some());
            for now in [1.01, 1.45, 1.99] {
                assert!(world.hands.is_waiting(twin));
                assert_eq!(
                    world.twice(now, Press::Left(twin)),
                    None,
                    "{spot:?} at {now}"
                );
            }
            // Something else can be done meanwhile.
            assert!(world.twice(1.99, Press::Left(Bag(1))).is_some());
            assert!(world.twice(2.5, Press::Left(twin)).is_some(), "{spot:?}");

            // Or until the server has done it.
            let mut world = World::rich();
            let action = world.twice(1.0, Press::Left(spot)).unwrap();
            world.answer(1.1, action);
            assert!(!world.hands.is_waiting(twin), "{spot:?}");

            // Or until it says why not.
            let mut world = World::rich();
            assert!(world.twice(1.0, Press::Left(spot)).is_some());
            world.view.notice = Some("Нет".to_owned());
            world.go_on(1.1);
            assert!(!world.hands.is_waiting(twin));
            assert!(world.twice(1.5, Press::Left(twin)).is_some(), "{spot:?}");
        }
    }

    #[test]
    fn one_click_does_nothing() {
        for spot in [
            Bag(0),
            Backpack(0),
            Backpack(1),
            Backpack(2),
            Worn(Slot::Weapon),
        ] {
            let mut world = World::rich();
            assert_eq!(world.press(1.0, Press::Left(spot)), None, "{spot:?}");
            assert!(!world.hands.is_waiting(spot), "{spot:?}");
            assert_eq!(world.hands.notice(), None, "{spot:?}");
        }
    }

    #[test]
    fn two_clicks_take_wear_drink_and_take_off() {
        for (spot, action) in [
            (Bag(0), InvAction::Take(BAG, 0)),
            (Backpack(0), InvAction::Equip(0)),
            (Backpack(1), InvAction::Use(1)),
            (Worn(Slot::Weapon), InvAction::Unequip(Slot::Weapon)),
        ] {
            let mut world = World::rich();
            assert_eq!(world.press(1.0, Press::Left(spot)), None, "{spot:?}");
            let second = world.press(1.39, Press::Left(spot));
            assert_eq!(second, Some(action), "{spot:?}");
        }
    }

    #[test]
    fn two_slow_clicks_do_nothing() {
        let spot = Press::Left(Backpack(0));
        let mut world = World::rich();
        for now in [0.0, 0.4, 0.9] {
            assert_eq!(world.press(now, spot), None, "at {now}");
        }
        // The late one is the first of the next two.
        assert_eq!(world.press(1.0, spot), Some(InvAction::Equip(0)));
    }

    #[test]
    fn two_clicks_on_different_places_do_nothing() {
        let mut world = World::rich();
        for (now, place) in [(1.0, 0), (1.1, 1), (1.2, 0), (1.3, 2)] {
            assert_eq!(world.press(now, Press::Left(Bag(place))), None, "at {now}");
        }
    }

    #[test]
    fn a_second_click_on_another_thing_does_nothing() {
        let spot = Press::Left(Backpack(0));
        let mut world = World::rich();
        assert_eq!(world.press(1.0, spot), None);
        world.character.bag[0] = item(77, "musket_t3");
        assert_eq!(world.press(1.1, spot), None);
        assert_eq!(world.press(1.2, spot), Some(InvAction::Equip(0)));
    }

    /// Here, the server answers at once: a third and a fourth click, or a button that bounces, would
    /// swap the two weapons back.
    #[test]
    fn a_run_of_quick_clicks_acts_once() {
        let spot = Press::Left(Backpack(0));
        for run in [
            &[1.0, 1.15, 1.3, 1.45][..],
            &[1.0, 1.001, 1.2, 1.201],
            // It ends only with a pause, however long it lasts.
            &[1.0, 1.15, 1.45, 1.75, 2.05],
        ] {
            let mut world = World::rich();
            let mut actions = Vec::new();
            for &now in run {
                if let Some(action) = world.press(now, spot) {
                    world.answer(now, action);
                    actions.push(action);
                }
            }
            assert_eq!(actions, [InvAction::Equip(0)], "{run:?}");
        }
    }

    #[test]
    fn after_a_pause_a_double_click_acts_again() {
        let spot = Press::Left(Backpack(0));
        let mut world = World::rich();
        assert_eq!(world.twice(1.0, spot), Some(InvAction::Equip(0)));
        world.answer(1.03, InvAction::Equip(0));
        assert_eq!(world.press(1.2, spot), None);
        assert_eq!(world.twice(1.7, spot), Some(InvAction::Equip(0)));
    }

    #[test]
    fn a_run_on_one_place_does_not_hold_another() {
        let mut world = World::rich();
        let equip = world.twice(1.0, Press::Left(Backpack(0)));
        assert_eq!(equip, Some(InvAction::Equip(0)));
        let drink = world.twice(1.05, Press::Left(Backpack(1)));
        assert_eq!(drink, Some(InvAction::Use(1)));
        // The first run goes on all the same.
        world.view.notice = Some("Нет".to_owned());
        assert_eq!(world.twice(1.1, Press::Left(Backpack(0))), None);
    }

    /// The refusal leaves the same thing in the same place, and nothing waits any more.
    #[test]
    fn a_refused_double_click_is_not_repeated_by_the_next_click() {
        let backpack = std::array::from_fn(|place| item(10 + place as u64, "ring_t1"));
        let mut world = World::new(backpack, vec![item(99, "king_pillow")]);
        let spot = Press::Left(Bag(0));
        let take = world.twice(1.0, spot).unwrap();
        world.answer(1.05, take);
        assert!(!world.hands.is_waiting(Bag(0)));
        for now in [1.1, 1.11] {
            assert_eq!(world.press(now, spot), None, "at {now}");
        }
        assert_eq!(world.twice(1.6, spot), Some(take));
    }

    /// The thing that has come to a free cell takes no click at first.
    #[test]
    fn a_click_while_waiting_is_not_the_first_of_two() {
        let things = (20..29).map(|uid| item(uid, "pot_def")).collect();
        let mut world = World::new(Default::default(), things);
        let take = world.twice(1.0, Press::Left(Bag(3))).unwrap();
        world.answer(1.1, take);
        let spot = Press::Left(Bag(8));
        assert!(world.hands.is_waiting(Bag(8)));
        assert_eq!(world.press(1.4, spot), None);
        assert_eq!(world.press(1.55, spot), None);
        assert_eq!(world.press(1.6, spot), Some(InvAction::Take(BAG, 8)));
    }

    #[test]
    fn taking_all_is_one_request_for_the_whole_bag() {
        let mut world = World::rich();
        assert_eq!(
            world.press(1.0, Press::TakeAll),
            Some(InvAction::TakeAll(BAG))
        );
        assert_eq!(world.press(1.5, Press::TakeAll), None);
        for place in 0..3 {
            assert!(world.hands.is_waiting(Bag(place)));
            assert_eq!(world.twice(1.6, Press::Left(Bag(place))), None);
        }
        assert!(!world.hands.is_waiting(Backpack(0)));
        assert_eq!(
            world.press(2.1, Press::TakeAll),
            Some(InvAction::TakeAll(BAG))
        );
    }

    /// Or the key would seem to be broken.
    #[test]
    fn a_bag_out_of_reach_is_told_of() {
        let closer = protocol::Notice::Inv(InvReject::TooFar).text();
        let mut world = World::rich();
        world.away = true;
        assert_eq!(world.press(1.0, Press::TakeAll), None);
        assert_eq!(world.hands.notice(), Some(closer));
        // Nothing was asked for, so nothing is waited for.
        world.away = false;
        let all = world.press(1.5, Press::TakeAll);
        assert_eq!(all, Some(InvAction::TakeAll(BAG)));

        // Where there is no bag at all, there is nothing to say.
        let mut world = World::new(Default::default(), Vec::new());
        assert_eq!(world.press(1.0, Press::TakeAll), None);
        assert_eq!(world.hands.notice(), None);
    }

    #[test]
    fn what_is_left_in_the_bag_is_told_once() {
        // Five things, and room for `room` of them.
        let crowd = |room: usize| {
            let things = |from: u64| move |place| item(from + place, "ring_t1");
            let mut backpack: [_; 8] = std::array::from_fn(|place| things(100)(place as u64));
            backpack[8 - room..].fill(None);
            World::new(backpack, (0..5).map(things(200)).collect())
        };
        for room in 1..=5 {
            let mut world = crowd(room);
            assert_eq!(
                world.press(1.0, Press::TakeAll),
                Some(InvAction::TakeAll(BAG))
            );
            assert_eq!(world.hands.notice(), None);
            world.answer(1.1, InvAction::TakeAll(BAG));
            let left = (room < 5).then_some("В мешке ещё есть вещи");
            assert_eq!(world.hands.notice(), left, "{room}");
            assert_eq!(world.view.notice, None);
            // The rest is not waited for.
            assert!(!world.hands.is_waiting(Bag(4)));
            world.go_on(6.2);
            assert_eq!(world.hands.notice(), None, "{room}");
        }
        // Even if the player has run on before the answer.
        let mut world = crowd(2);
        world.press(1.0, Press::TakeAll);
        world.away = true;
        world.answer(1.1, InvAction::TakeAll(BAG));
        assert_eq!(world.hands.notice(), Some("В мешке ещё есть вещи"));
        // The server says it itself if nothing at all has room.
        let mut world = crowd(0);
        world.press(1.0, Press::TakeAll);
        world.answer(1.1, InvAction::TakeAll(BAG));
        let full = protocol::Notice::Inv(sim::inventory::InvReject::BagFull).text();
        assert_eq!(world.view.notice.as_deref(), Some(full));
        assert_eq!(world.hands.notice(), None);
        // Whoever takes one thing sees what is left.
        let mut world = crowd(1);
        world.twice(1.0, Press::Left(Bag(0)));
        world.answer(1.1, InvAction::Take(BAG, 0));
        assert_eq!(world.hands.notice(), None);
        // One that was taken just before is not the answer to the whole bag.
        let mut world = crowd(5);
        world.twice(1.0, Press::Left(Bag(0)));
        world.press(1.01, Press::TakeAll);
        world.answer(1.1, InvAction::Take(BAG, 0));
        assert_eq!(world.hands.notice(), None);
        world.answer(1.2, InvAction::TakeAll(BAG));
        assert_eq!(world.hands.notice(), None);
        assert_eq!(world.bag, None);
        // Neither is another bag that is seen once the first one is empty.
        world.bag = Some(sim::loot::Bag {
            id: BagId(BAG.0 + 1),
            ..bag(Vec2::ZERO, vec![item(300, "ring_t1")])
        });
        world.character.bag.fill(item(301, "ring_t1"));
        world.go_on(1.3);
        assert_eq!(world.hands.notice(), None);
    }

    /// Even if it lies in the same place and looks the same.
    #[test]
    fn another_bag_is_laid_out_anew() {
        let things = (20..29).map(|uid| item(uid, "pot_def")).collect();
        let mut world = World::new(Default::default(), things);
        world.go_on(1.0);
        world.bag.as_mut().unwrap().items[3] = None;
        world.go_on(1.1);
        assert_eq!(world.hands.cells.places().nth(3), Some(Some(8)));
        world.bag.as_mut().unwrap().id = BagId(BAG.0 + 1);
        world.go_on(1.2);
        assert_eq!(world.hands.cells.places().nth(3), Some(Some(4)));
        // Whoever clicks then has meant the first one.
        assert_eq!(world.twice(1.3, Press::Left(Bag(4))), None);
        let take = InvAction::Take(BagId(BAG.0 + 1), 4);
        assert_eq!(world.twice(1.8, Press::Left(Bag(4))), Some(take));
        // None ever gets shorter.
        world.bag.as_mut().unwrap().items.truncate(5);
        world.go_on(2.0);
        let places: Vec<_> = world.hands.cells.places().flatten().collect();
        assert_eq!(places, [0, 1, 2, 4]);
    }

    /// It comes to the end of the bag, and until it is on disk, only its place is told of.
    #[test]
    fn what_another_player_drops_moves_nothing() {
        let things = (20..23).map(|uid| item(uid, "pot_def")).collect();
        let mut world = World::new(Default::default(), things);
        let take = world.twice(1.0, Press::Left(Bag(0))).unwrap();
        world.answer(1.1, take);
        let shown = |world: &World| world.hands.cells.places().collect::<Vec<_>>();
        let mut cells = vec![None; 8];
        cells[1] = Some(1);
        cells[2] = Some(2);
        assert_eq!(shown(&world), cells);

        world.bag.as_mut().unwrap().items.push(None);
        world.go_on(2.0);
        assert_eq!(shown(&world), cells);
        assert!(!world.hands.is_waiting(Bag(1)) && !world.hands.is_waiting(Bag(2)));

        // A friend empties the backpack, and one thing after the other is on disk.
        let mut now = 2.0;
        for (place, free) in [(3, 0), (4, 3), (5, 4)] {
            now += 0.1;
            let bag = world.bag.as_mut().unwrap();
            bag.items[usize::from(place)] = item(30 + u64::from(place), "king_pillow");
            bag.items.push(None);
            world.go_on(now);
            cells[free] = Some(place);
            assert_eq!(shown(&world), cells);
            assert!(!world.hands.is_waiting(Bag(1)) && !world.hands.is_waiting(Bag(2)));
            // The click may have been for what was there before.
            assert!(world.hands.is_waiting(Bag(place)));
        }
        assert_eq!(
            world.twice(now, Press::Left(Bag(2))),
            Some(InvAction::Take(BAG, 2))
        );
    }

    /// Not even for something better.
    #[test]
    fn a_full_panel_stays_as_it_is_while_the_bag_grows() {
        let things = (20..30).map(|uid| item(uid, "pot_def")).collect();
        let mut world = World::new(Default::default(), things);
        world.go_on(1.0);
        let shown = |world: &World| world.hands.cells.places().flatten().collect::<Vec<_>>();
        let cells = [0, 1, 2, 3, 4, 5, 6, 7];
        for (now, more) in [(1.1, 1), (1.2, 2), (1.3, 3)] {
            let bag = world.bag.as_mut().unwrap();
            bag.items.push(item(40 + more, "king_pillow"));
            world.go_on(now);
            assert_eq!(shown(&world), cells);
            assert_eq!(world.hands.cells.hidden() as u64, 2 + more);
            let waits = |place: &u8| world.hands.is_waiting(Bag(*place));
            assert!(!cells.iter().any(waits));
        }
        // It is the first to come to a free cell.
        let take = world.twice(1.4, Press::Left(Bag(5))).unwrap();
        world.answer(1.5, take);
        assert_eq!(shown(&world), [0, 1, 2, 3, 4, 10, 6, 7]);
    }

    #[test]
    fn only_a_second_press_drops() {
        let right = |place| Press::Right(Backpack(place));
        let mut world = World::rich();
        assert_eq!(world.press(1.0, right(0)), None);
        assert!(world.hands.is_marked(Backpack(0)));
        assert!(!world.hands.is_marked(Backpack(1)));
        assert_eq!(world.press(2.9, right(0)), Some(InvAction::Drop(10)));
        assert!(!world.hands.is_marked(Backpack(0)));
        // The third one is on its way after the second.
        assert_eq!(world.press(3.0, right(0)), None);
        assert!(!world.hands.is_marked(Backpack(0)));
        world.answer(3.1, InvAction::Drop(10));
        assert_eq!(world.press(3.2, right(0)), None);

        // Even a thing that nobody knows.
        assert_eq!(world.press(4.0, right(2)), None);
        assert_eq!(world.press(4.2, right(2)), Some(InvAction::Drop(12)));

        // Too late, it is the first one again.
        let mut world = World::rich();
        world.press(1.0, right(0));
        world.go_on(3.1);
        assert!(!world.hands.is_marked(Backpack(0)));
        assert_eq!(world.press(3.1, right(0)), None);
        assert_eq!(world.press(3.3, right(0)), Some(InvAction::Drop(10)));

        // Another thing in between, or anything else that is done.
        for between in [
            right(1),
            Press::Left(Backpack(1)),
            Press::Left(Bag(0)),
            Press::Left(Backpack(5)),
            Press::Right(Bag(0)),
            Press::Right(Worn(Slot::Weapon)),
            Press::TakeAll,
        ] {
            let mut world = World::rich();
            world.press(1.0, right(0));
            world.press(1.1, between);
            assert!(!world.hands.is_marked(Backpack(0)), "{between:?}");
            assert_eq!(world.press(1.2, right(0)), None, "{between:?}");
        }

        // Another thing has come to the same place.
        let mut world = World::rich();
        world.press(1.0, right(0));
        world.character.bag[0] = item(77, "musket_t3");
        world.go_on(1.1);
        assert!(!world.hands.is_marked(Backpack(0)));
        assert_eq!(world.press(1.2, right(0)), None);

        // What is worn or lies on the rug stays there.
        for spot in [Worn(Slot::Weapon), Bag(0), Backpack(4)] {
            let mut world = World::rich();
            for now in [1.0, 1.2, 1.4] {
                assert_eq!(world.press(now, Press::Right(spot)), None);
                assert!(!world.hands.is_marked(spot), "{spot:?}");
            }
        }
    }

    #[test]
    fn a_bouncing_button_drops_nothing() {
        let right = Press::Right(Backpack(0));
        let mut world = World::rich();
        for now in [1.0, 1.001, 1.05, 1.14] {
            assert_eq!(world.press(now, right), None, "at {now}");
            assert!(world.hands.is_marked(Backpack(0)), "at {now}");
        }
        // Counted from the click that has marked it, not from the last bounce.
        assert_eq!(world.press(1.16, right), Some(InvAction::Drop(10)));
    }

    /// After a portal or an escape, the player stands elsewhere.
    #[test]
    fn another_place_forgets_what_was_begun() {
        let mut world = World::rich();
        assert!(world.twice(1.0, Press::Left(Bag(0))).is_some());
        assert!(world.press(1.0, Press::TakeAll).is_some());
        world.twice(1.0, Press::Left(Backpack(2)));
        world.press(1.0, Press::Right(Backpack(0)));
        assert!(world.hands.is_waiting(Bag(0)));
        assert!(world.hands.is_marked(Backpack(0)));

        world.you = EntityId(2);
        world.go_on(1.1);
        assert!(!world.hands.is_waiting(Bag(0)));
        assert!(!world.hands.is_marked(Backpack(0)));
        assert_eq!(world.hands.notice(), None);
        assert_eq!(world.press(1.2, Press::Right(Backpack(0))), None);
        assert!(world.twice(1.2, Press::Left(Bag(0))).is_some());
    }

    /// The rest of the bag may come to the cell that the player is still clicking on.
    #[test]
    fn a_double_click_does_not_take_the_next_thing_as_well() {
        let things = (20..29).map(|uid| item(uid, "pot_def")).collect();
        let mut world = World::new(Default::default(), things);
        assert_eq!(
            world.twice(1.0, Press::Left(Bag(3))),
            Some(InvAction::Take(BAG, 3))
        );
        assert!(!world.hands.cells.places().any(|place| place == Some(8)));
        world.answer(1.1, InvAction::Take(BAG, 3));
        assert_eq!(world.hands.cells.places().nth(3), Some(Some(8)));
        for now in [1.15, 1.3, 1.45] {
            assert!(world.hands.is_waiting(Bag(8)));
            assert_eq!(world.press(now, Press::Left(Bag(8))), None, "at {now}");
        }
        // The ones that were there all the time are not concerned.
        assert_eq!(
            world.twice(1.45, Press::Left(Bag(4))),
            Some(InvAction::Take(BAG, 4))
        );
        assert_eq!(
            world.twice(1.9, Press::Left(Bag(8))),
            Some(InvAction::Take(BAG, 8))
        );

        // The same if another bag has fallen meanwhile, but not with the first one.
        let mut world = World::new(Default::default(), vec![item(20, "pot_def")]);
        assert!(world.twice(1.0, Press::Left(Bag(0))).is_some());
        let other = BagId(BAG.0 + 1);
        world.bag = Some(sim::loot::Bag {
            id: other,
            ..bag(
                Vec2::ZERO,
                vec![item(20, "pot_def"), item(30, "king_pillow")],
            )
        });
        for place in [0, 1] {
            assert_eq!(world.twice(1.2, Press::Left(Bag(place))), None);
        }
        assert_eq!(
            world.twice(1.7, Press::Left(Bag(1))),
            Some(InvAction::Take(other, 1))
        );
    }

    /// `server` does at once what is asked for, but the player hears of it only when it is on disk.
    /// The bag is told of right away.
    fn ask(world: &mut World, server: &mut Character, now: f64, press: Press) {
        if let Some(action) = world.press(now, press) {
            let _ = apply(server, world.bag.as_mut(), action, &CONTENT);
            world.bag = world.bag.take().filter(sim::loot::Bag::has_any);
        }
    }

    #[test]
    fn a_slow_disk_costs_nobody_a_thing_that_was_not_marked() {
        let right = Press::Right(Backpack(0));
        let backpack = std::array::from_fn(|place| item(10 + place as u64, "ring_t1"));
        let mut world = World::new(backpack, vec![item(99, "king_pillow")]);
        let mut server = world.character.clone();
        ask(&mut world, &mut server, 1.0, right);
        ask(&mut world, &mut server, 1.2, right);
        assert_eq!(server.bag[0], None);
        ask(&mut world, &mut server, 1.6, Press::Left(Bag(0)));
        ask(&mut world, &mut server, 1.6, Press::Left(Bag(0)));
        assert_eq!(server.bag[0], item(99, "king_pillow"));
        // The player still sees the old ring there.
        assert_eq!(world.character.bag[0], item(10, "ring_t1"));
        ask(&mut world, &mut server, 2.3, right);
        ask(&mut world, &mut server, 2.5, right);
        assert_eq!(server.bag[0], item(99, "king_pillow"));
    }

    #[test]
    fn a_refusal_of_something_else_costs_nobody_a_thing_that_was_not_marked() {
        let right = Press::Right(Backpack(0));
        let mut backpack = std::array::from_fn(|place| item(10 + place as u64, "ring_t1"));
        backpack[0] = item(10, "musket_t3");
        let mut world = World::new(backpack, vec![item(99, "king_pillow")]);
        let mut server = world.character.clone();
        // There is no room for it.
        ask(&mut world, &mut server, 1.0, Press::Left(Bag(0)));
        ask(&mut world, &mut server, 1.0, Press::Left(Bag(0)));
        ask(&mut world, &mut server, 1.3, Press::Left(Backpack(0)));
        ask(&mut world, &mut server, 1.3, Press::Left(Backpack(0)));
        assert_eq!(server.bag[0], item(1, "musket_t1"));
        let full = protocol::Notice::Inv(InvReject::BagFull).text();
        world.view.notice = Some(full.to_owned());
        ask(&mut world, &mut server, 1.5, right);
        ask(&mut world, &mut server, 1.7, right);
        assert_eq!(server.bag[0], item(1, "musket_t1"));
    }

    #[test]
    fn nothing_is_remembered_outside_the_world() {
        let mut world = World::rich();
        world.twice(1.0, Press::Left(Backpack(2)));
        world.twice(1.0, Press::Left(Bag(0)));
        world.press(1.0, Press::Right(Backpack(0)));
        let view = ViewState::default();
        world.hands.go_on(1.1, None, &view);
        assert!(!world.hands.is_waiting(Bag(0)));
        assert!(!world.hands.is_marked(Backpack(0)));
        assert_eq!(world.hands.notice(), None);
    }

    impl World {
        /// What a drag that begins at `from` picks up. No thing has the uid 0.
        fn pick(&self, from: Spot) -> Dragged {
            let things = Things {
                you: self.you,
                character: &self.character,
                bag: self.bag.as_ref().filter(|_| !self.away),
                content: &CONTENT,
            };
            let uid = things.at(from).map_or(0, |item| item.uid);
            Dragged { from, uid }
        }

        fn can_drag(&mut self, now: f64, what: Dragged, to: Target) -> bool {
            self.go_on(now);
            let things = Things {
                you: self.you,
                character: &self.character,
                bag: self.bag.as_ref().filter(|_| !self.away),
                content: &CONTENT,
            };
            self.hands.can_drag(what, to, things)
        }

        fn drag(&mut self, now: f64, what: Dragged, to: Target) -> Option<InvAction> {
            self.go_on(now);
            let things = Things {
                you: self.you,
                character: &self.character,
                bag: self.bag.as_ref().filter(|_| !self.away),
                content: &CONTENT,
            };
            self.hands.drag(what, to, things)
        }

        /// Neither lit up nor asked for.
        #[track_caller]
        fn refuses(&mut self, now: f64, what: Dragged, to: Target) {
            assert!(!self.can_drag(now, what, to), "{what:?} -> {to:?}");
            assert_eq!(self.drag(now, what, to), None, "{what:?} -> {to:?}");
        }
    }

    use Target::Floor;

    const fn on(spot: Spot) -> Target {
        Target::Spot(spot)
    }

    fn moved(from: Place, to: Place) -> Option<InvAction> {
        Some(InvAction::Move { from, to })
    }

    #[test]
    fn a_thing_is_dragged_to_a_free_place_of_the_backpack() {
        let mut world = World::rich();
        let action = world.drag(1.0, world.pick(Backpack(0)), on(Backpack(5)));
        assert_eq!(action, moved(Place::Backpack(0), Place::Backpack(5)));
        world.go_on(1.5);
        assert!(world.hands.is_waiting(Backpack(0)));
        assert!(world.hands.is_waiting(Backpack(5)));
        assert!(!world.hands.is_waiting(Backpack(1)));
        world.answer(1.6, action.unwrap());
        assert!(!world.hands.is_waiting(Backpack(0)));
        assert!(!world.hands.is_waiting(Backpack(5)));
        assert_eq!(world.character.bag[5], item(10, "musket_t3"));
    }

    #[test]
    fn two_things_of_the_backpack_are_dragged_onto_each_other() {
        let mut world = World::rich();
        let action = world.drag(1.0, world.pick(Backpack(0)), on(Backpack(1)));
        assert_eq!(action, moved(Place::Backpack(0), Place::Backpack(1)));
        world.answer(1.1, action.unwrap());
        assert_eq!(world.character.bag[0], item(11, "pot_def"));
        assert_eq!(world.character.bag[1], item(10, "musket_t3"));
    }

    #[test]
    fn gear_is_dragged_onto_its_slot_and_off_it() {
        let weapon = Place::Worn(Slot::Weapon);
        let mut world = World::rich();
        let wear = world.drag(1.0, world.pick(Backpack(0)), on(Worn(Slot::Weapon)));
        assert_eq!(wear, moved(Place::Backpack(0), weapon));
        world.answer(1.1, wear.unwrap());
        let off = world.drag(1.2, world.pick(Worn(Slot::Weapon)), on(Backpack(4)));
        assert_eq!(off, moved(weapon, Place::Backpack(4)));
        world.answer(1.3, off.unwrap());
        assert_eq!(world.character.gear[Slot::Weapon as usize], None);
        assert_eq!(world.character.bag[4], item(10, "musket_t3"));
    }

    #[test]
    fn a_thing_is_not_dragged_where_it_does_not_belong() {
        for (from, to) in [
            // A potion onto a slot.
            (Backpack(1), Worn(Slot::Weapon)),
            // Gear of another kind.
            (Backpack(0), Worn(Slot::Ability)),
            (Backpack(0), Worn(Slot::Ring)),
            (Worn(Slot::Weapon), Worn(Slot::Ability)),
            // The potion would come to the slot.
            (Worn(Slot::Weapon), Backpack(1)),
            // There is no such place.
            (Backpack(0), Backpack(8)),
        ] {
            let mut world = World::rich();
            world.refuses(1.0, world.pick(from), on(to));
            assert!(!world.hands.is_waiting(from), "{from:?}");
            assert!(!world.hands.is_waiting(to), "{to:?}");
        }
    }

    #[test]
    fn a_thing_is_dragged_out_of_the_bag_to_a_place() {
        let mut world = World::rich();
        let action = world.drag(1.0, world.pick(Bag(0)), on(Backpack(5)));
        assert_eq!(action, Some(InvAction::TakeTo(BAG, 0, 5)));
        assert!(world.hands.is_waiting(Bag(0)));
        assert!(world.hands.is_waiting(Backpack(5)));
        world.answer(1.1, action.unwrap());
        assert!(!world.hands.is_waiting(Bag(0)));
        assert!(!world.hands.is_waiting(Backpack(5)));
        assert_eq!(world.character.bag[5], item(20, "musket_t3"));
    }

    #[test]
    fn a_thing_of_the_bag_goes_only_to_a_free_place() {
        let mut world = World::new(
            std::array::from_fn(|place| (place == 0).then(|| item(10, "pot_def")).flatten()),
            vec![item(20, "ring_t1"), item(21, "pot_def")],
        );
        for to in [
            on(Backpack(0)),
            // Even the empty slot that it is for.
            on(Worn(Slot::Ring)),
            on(Bag(1)),
            Floor,
        ] {
            world.refuses(1.0, world.pick(Bag(0)), to);
        }
        assert!(world.can_drag(1.0, world.pick(Bag(0)), on(Backpack(1))));
    }

    #[test]
    fn tea_is_dragged_out_of_the_bag_to_the_tea() {
        let world = || {
            let backpack = std::array::from_fn(|place| item(10 + place as u64, "ring_t1"));
            World::new(backpack, vec![item(20, "tea"), item(21, "pot_def")])
        };
        // Whatever is in the cell stays there.
        for place in 0..8 {
            let mut world = world();
            let heals = world.character.heals;
            let action = world.drag(1.0, world.pick(Bag(0)), on(Backpack(place)));
            assert_eq!(action, Some(InvAction::TakeTo(BAG, 0, place)));
            assert!(world.hands.is_waiting(Bag(0)));
            assert!(world.hands.is_waiting(Backpack(place)));
            // The bag has changed, so both are open long before the second is over.
            world.answer(1.1, action.unwrap());
            assert!(!world.hands.is_waiting(Bag(0)));
            assert!(!world.hands.is_waiting(Backpack(place)));
            assert_eq!(world.character.heals, heals + 1);
        }
        for place in 0..8 {
            let mut world = world();
            world.character.heals = CONTENT.rules.player.heal_max;
            world.refuses(1.0, world.pick(Bag(0)), on(Backpack(place)));
        }
    }

    #[test]
    fn a_thing_is_dragged_to_the_floor() {
        for (from, uid) in [(Backpack(0), 10), (Worn(Slot::Weapon), 1)] {
            // A place of the bag is the floor as well.
            for to in [Floor, on(Bag(0)), on(Bag(3))] {
                let mut world = World::rich();
                let action = world.drag(1.0, world.pick(from), to);
                assert_eq!(action, Some(InvAction::Drop(uid)), "{from:?} -> {to:?}");
                assert!(world.hands.is_waiting(from));
                if let Target::Spot(spot) = to {
                    assert!(world.hands.is_waiting(spot));
                    world.answer(1.1, action.unwrap());
                    assert!(!world.hands.is_waiting(spot));
                } else {
                    world.answer(1.1, action.unwrap());
                }
                assert!(!world.hands.is_waiting(from));
            }
        }
    }

    #[test]
    fn a_thing_dropped_where_it_was_stays() {
        for spot in [Backpack(0), Worn(Slot::Weapon), Bag(0)] {
            let mut world = World::rich();
            world.refuses(1.0, world.pick(spot), on(spot));
            assert!(!world.hands.is_waiting(spot), "{spot:?}");
        }
    }

    #[test]
    fn nothing_is_dragged_from_or_to_a_place_that_waits() {
        let mut world = World::rich();
        assert!(
            world
                .drag(1.0, world.pick(Backpack(0)), on(Backpack(5)))
                .is_some()
        );
        for (from, to) in [
            (Backpack(0), on(Backpack(6))),
            (Backpack(0), Floor),
            (Backpack(1), on(Backpack(0))),
            (Backpack(1), on(Backpack(5))),
        ] {
            world.refuses(1.1, world.pick(from), to);
        }
        assert!(world.can_drag(1.1, world.pick(Backpack(1)), on(Backpack(6))));
        assert!(world.can_drag(2.1, world.pick(Backpack(0)), on(Backpack(6))));

        // A double click locks a place just the same.
        let mut world = World::rich();
        assert!(world.twice(1.0, Press::Left(Bag(0))).is_some());
        world.refuses(1.1, world.pick(Bag(0)), on(Backpack(5)));
        world.refuses(1.1, world.pick(Backpack(0)), on(Bag(0)));
    }

    #[test]
    fn a_thing_that_is_gone_is_not_dragged() {
        let mut world = World::rich();
        let held = world.pick(Backpack(0));
        assert!(world.can_drag(1.0, held, Floor));
        world.character.bag[0] = None;
        world.refuses(1.1, held, Floor);
        world.refuses(1.1, held, on(Backpack(5)));

        // Another player has taken it.
        let mut world = World::rich();
        let held = world.pick(Bag(0));
        assert!(world.can_drag(1.0, held, on(Backpack(5))));
        world.bag.as_mut().unwrap().items[0] = None;
        world.refuses(1.1, held, on(Backpack(5)));

        // The player has walked away from the bag.
        let mut world = World::rich();
        let held = world.pick(Bag(0));
        world.away = true;
        world.refuses(1.0, held, on(Backpack(5)));
    }

    #[test]
    fn a_thing_that_has_replaced_the_dragged_one_is_not_dropped() {
        let mut world = World::rich();
        let equip = world.twice(1.0, Press::Left(Backpack(0))).unwrap();
        // The worn weapon is picked up before the answer brings the better one to its place.
        let held = world.pick(Worn(Slot::Weapon));
        world.answer(1.1, equip);
        assert!(!world.hands.is_waiting(Worn(Slot::Weapon)));
        world.refuses(1.2, held, Floor);
    }

    #[test]
    fn a_dragged_thing_is_not_taken_from_another_bag() {
        let mut world = World::rich();
        let held = world.pick(Bag(0));
        world.go_on(1.0);
        world.bag = Some(sim::loot::Bag {
            id: BagId(77),
            ..bag(Vec2::ZERO, vec![item(30, "king_pillow")])
        });
        world.go_on(1.1);
        // Its places have settled by then, so only the thing itself tells them apart.
        world.refuses(2.0, held, on(Backpack(5)));
    }

    #[test]
    fn a_thing_that_has_only_just_come_to_a_cell_is_not_dragged() {
        let things = (20..29).map(|uid| item(uid, "pot_def")).collect();
        let mut world = World::new(Default::default(), things);
        let take = world.twice(1.0, Press::Left(Bag(3))).unwrap();
        world.answer(1.1, take);
        let (new, taken) = (world.pick(Bag(8)), world.pick(Backpack(0)));
        world.refuses(1.2, new, on(Backpack(5)));
        world.refuses(1.2, taken, on(Bag(8)));
        assert!(world.can_drag(1.6, new, on(Backpack(5))));
        assert!(world.can_drag(1.6, taken, on(Bag(8))));
    }

    /// Both come from `dragged`, so this only guards against the two being split later.
    #[test]
    fn what_may_be_dragged_is_what_is_asked() {
        let slots = [Slot::Weapon, Slot::Ability, Slot::Armor, Slot::Ring];
        let spots: Vec<_> = (slots.into_iter().map(Worn))
            .chain((0..9).map(Backpack))
            .chain((0..5).map(Bag))
            .collect();
        let targets: Vec<_> = spots.iter().copied().map(on).chain([Floor]).collect();
        let mut asked = 0;
        for &from in &spots {
            for &to in &targets {
                let mut world = World::rich();
                world.press(1.0, Press::Right(Backpack(0)));
                let what = world.pick(from);
                let can = world.can_drag(1.0, what, to);
                // Only looking changes nothing.
                assert!(world.hands.is_marked(Backpack(0)), "{from:?} -> {to:?}");
                assert!(!world.hands.is_waiting(from), "{from:?} -> {to:?}");
                let done = world.drag(1.0, what, to).is_some();
                assert_eq!(can, done, "{from:?} -> {to:?}");
                asked += usize::from(done);
            }
        }
        assert!(asked > 0);
    }

    #[test]
    fn a_drag_is_not_a_click() {
        // It is neither of the two clicks, nor does it leave the first one standing.
        let mut world = World::rich();
        assert_eq!(world.press(1.0, Press::Left(Backpack(1))), None);
        assert!(
            world
                .drag(1.1, world.pick(Backpack(0)), on(Backpack(5)))
                .is_some()
        );
        assert_eq!(world.press(1.2, Press::Left(Backpack(1))), None);

        // What was to be dropped by one more press is forgotten, as with anything else done.
        let mut world = World::rich();
        world.press(1.0, Press::Right(Backpack(0)));
        assert!(
            world
                .drag(1.1, world.pick(Backpack(1)), on(Backpack(5)))
                .is_some()
        );
        assert!(!world.hands.is_marked(Backpack(0)));

        // A place that a double click has just acted on can be dragged from at once.
        let mut world = World::rich();
        let equip = world.twice(1.0, Press::Left(Backpack(0))).unwrap();
        world.answer(1.05, equip);
        assert!(
            world
                .drag(1.1, world.pick(Backpack(0)), on(Backpack(5)))
                .is_some()
        );
    }
}
