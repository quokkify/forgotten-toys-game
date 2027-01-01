//! The things of the player in the left column: what it wears, what it carries, and what lies on
//! the rug before it.

use egui::{PointerButton, Response, RichText, Sense, Ui};
use sim::EntityId;
use sim::character::Item;
use sim::defs::Slot;
use sim::loot::{BAG_REACH, LootBag};

use super::hud::key_of;
use super::widgets::{SLOT_SIZE, button, frame_around, row, slot};
use super::{DIM, Shown, WARNING, bold};
use crate::hands::{Press, Spot, Things};
use crate::settings::Command;

/// In the order of `Character::gear`.
pub(super) const SLOTS: [Slot; 4] = [Slot::Weapon, Slot::Ability, Slot::Armor, Slot::Ring];
pub(super) const SLOT_GAP: f32 = 2.0;
/// How many slots stand beside each other.
const COLUMNS: usize = SLOTS.len();
/// Of the line that says what it is.
const LINE: f32 = 10.0;
/// Of the line with a button.
const BUTTONS: f32 = 20.0;
/// How much is left to see of a thing with which nothing can be done for the moment.
const FADED: f32 = 0.45;

/// What the mouse does in the left column.
#[derive(Default)]
pub(super) struct Touched {
    pub press: Option<Press>,
    pub pointed: Option<Pointed>,
}

/// What the player wants to know more of.
#[derive(Clone, Copy)]
pub(super) enum Pointed {
    Stats,
    Thing(Spot),
}

pub(super) fn show(ui: &mut Ui, shown: &Shown) -> Touched {
    let mut touched = Touched::default();
    let Some(things) = shown.things else {
        return touched;
    };
    // Below the settings, all of it is only a picture.
    ui.add_enabled_ui(shown.open.is_none(), |ui| {
        ui.spacing_mut().item_spacing.y = SLOT_GAP;
        let gear = SLOTS.into_iter().zip(&things.character.gear);
        let gear = gear.map(|(kind, item)| Place {
            kind: Some(kind),
            thing: item.as_ref().map(|item| (Spot::Worn(kind), item)),
        });
        slots(ui, shown, gear.collect(), &mut touched);
        ui.add_space(SLOT_GAP);
        let backpack = (0..things.character.bag.len()).map(|place| Some(place as u8));
        let backpack = places(things, backpack, Spot::Backpack);
        slots(ui, shown, backpack, &mut touched);
        if bag_in_reach(shown) {
            loot(ui, shown, things, &mut touched);
        }
    });
    touched
}

/// Whether there is something in it for the player.
fn bag_in_reach(shown: &Shown) -> bool {
    let near = |bag: &LootBag| bag.pos.distance(shown.view.me.pos) <= BAG_REACH;
    let bag = shown.things.and_then(|things| things.bag);
    bag.is_some_and(|bag| bag.has_any() && near(bag))
}

fn loot(ui: &mut Ui, shown: &Shown, things: Things, touched: &mut Touched) {
    let cells = &shown.hands.cells;
    row(ui, LINE, |ui| {
        ui.label(RichText::new("Мешок рядом").family(bold()));
        let more = cells.hidden();
        if more > 0 {
            ui.colored_label(DIM, format!("ещё {more}"));
        }
    });
    // Fewer things stand in as much room, or the column would jump.
    let places = places(things, cells.places(), Spot::Bag);
    slots(ui, shown, places, touched);
    row(ui, BUTTONS, |ui| {
        let button = button(ui, "Взять всё");
        // Or the key of the volley would press it.
        button.surrender_focus();
        // Whoever holds it through a portal stands before another bag.
        if clicked(ui, &button, PointerButton::Primary, things.you) {
            touched.press = Some(Press::TakeAll);
        }
        key_of(ui, shown, Command::TakeAll);
    });
}

struct Place<'a> {
    /// If nothing else belongs there.
    kind: Option<Slot>,
    thing: Option<(Spot, &'a Item)>,
}

fn places(
    things: Things<'_>,
    places: impl Iterator<Item = Option<u8>>,
    spot: fn(u8) -> Spot,
) -> Vec<Place<'_>> {
    let thing = |place: u8| Some((spot(place), things.at(spot(place))?));
    let places = places.map(|place| Place {
        kind: None,
        thing: place.and_then(thing),
    });
    places.collect()
}

fn slots(ui: &mut Ui, shown: &Shown, places: Vec<Place>, touched: &mut Touched) {
    for places in places.chunks(COLUMNS) {
        row(ui, SLOT_SIZE, |ui| {
            ui.spacing_mut().item_spacing.x = SLOT_GAP;
            for place in places {
                thing(ui, shown, place, touched);
            }
        });
    }
}

/// What lies in a slot, and for whom.
type Below = Option<(EntityId, u64)>;

fn thing(ui: &mut Ui, shown: &Shown, place: &Place, touched: &mut Touched) {
    let sense = match place.thing {
        // Without the focus: no key does anything here.
        Some(_) => Sense::CLICK,
        None => Sense::hover(),
    };
    let waits = |(spot, _)| shown.hands.is_waiting(spot);
    let faded = place.thing.is_some_and(waits);
    let slot = ui.scope(|ui| {
        if faded {
            ui.multiply_opacity(FADED);
        }
        let item = place.thing.map(|(_, item)| item);
        slot(ui, place.kind, item, shown.bundle, sense)
    });
    let slot = slot.inner;
    let you = shown.things.map(|things| things.you);
    let below: Below = you.zip(place.thing.map(|(_, item)| item.uid));
    let [left, right] = [PointerButton::Primary, PointerButton::Secondary]
        .map(|button| clicked(ui, &slot, button, below));
    let Some((spot, _)) = place.thing else {
        return;
    };
    if shown.hands.is_marked(spot) {
        frame_around(ui, slot.rect, WARNING);
    }
    if slot.hovered() {
        touched.pointed = Some(Pointed::Thing(spot));
    }
    if left {
        touched.press = Some(Press::Left(spot));
    } else if right {
        touched.press = Some(Press::Right(spot));
    }
}

/// Whether `at` was clicked and is still for `below`. A click is reported when the button is let go, and
/// by then something else may be there. What the press was for is forgotten then, or it would also do for
/// a click that began elsewhere.
fn clicked<T>(ui: &Ui, at: &Response, button: PointerButton, below: T) -> bool
where
    T: Clone + PartialEq + Send + Sync + 'static,
{
    let id = at.id.with(button as usize);
    let mut pressed_for = ui.data(|data| data.get_temp::<T>(id));
    if at.contains_pointer() && ui.input(|input| input.pointer.button_pressed(button)) {
        ui.data_mut(|data| data.insert_temp(id, below.clone()));
        // A press from before this frame has ended first, and the click is that one.
        pressed_for.get_or_insert_with(|| below.clone());
    }
    let clicked = at.clicked_by(button) && pressed_for == Some(below);
    if !ui.input(|input| input.pointer.button_down(button)) {
        ui.data_mut(|data| data.remove::<T>(id));
    }
    clicked
}
