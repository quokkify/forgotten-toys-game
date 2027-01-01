//! The things of the player on the panel: what it wears, what it carries, and what lies on the rug
//! before it.

use egui::{
    Align, FontFamily, Layout, PointerButton, Rect, Response, Sense, Ui, UiBuilder, Vec2, vec2,
};
use sim::EntityId;
use sim::character::Item;
use sim::defs::Slot;
use sim::loot::Bag;

use super::keys::{OVER, small_key_of};
use super::widgets::{SLOT_SIZE, frame_around, line_of, slot};
use super::{ACCENT, DIM, Shown, TEXT, WARNING, bold};
use crate::hands::{Press, Spot, Things};
use crate::settings::Command;

/// In the order of `Character::gear`.
pub(super) const SLOTS: [Slot; 4] = [Slot::Weapon, Slot::Ability, Slot::Armor, Slot::Ring];
pub(super) const SLOT_GAP: f32 = 2.0;
/// How many slots stand beside each other.
const COLUMNS: usize = SLOTS.len();
/// Of the line above the bag, between two things.
const GAP: f32 = 3.0;
/// At most so much of that line is for the key.
const KEY: f32 = 38.0;
/// How much is left to see of a thing with which nothing can be done for the moment.
const FADED: f32 = 0.45;

/// What the mouse does on the panel.
#[derive(Default)]
pub(super) struct Touched {
    pub press: Option<Press>,
    pub pointed: Option<Pointed>,
}

/// What the player wants to know more of, and where on the panel it begins.
#[derive(Clone, Copy)]
pub(super) struct Pointed {
    pub what: What,
    pub top: f32,
}

#[derive(Clone, Copy)]
pub(super) enum What {
    Stats,
    Thing(Spot),
}

pub(super) fn worn(ui: &mut Ui, shown: &Shown, things: Things, at: Rect, touched: &mut Touched) {
    let gear = SLOTS.into_iter().zip(&things.character.gear);
    let gear = gear.map(|(kind, item)| Place {
        kind: Some(kind),
        thing: item.as_ref().map(|item| (Spot::Worn(kind), item)),
    });
    slots(ui, shown, "worn", gear, at, touched);
}

pub(super) fn backpack(
    ui: &mut Ui,
    shown: &Shown,
    things: Things,
    at: Rect,
    touched: &mut Touched,
) {
    let numbers = (0..things.character.bag.len()).map(|place| Some(place as u8));
    let backpack = places(things, numbers, Spot::Backpack);
    slots(ui, shown, "backpack", backpack, at, touched);
}

/// The one on the rug, with how to take all of it at the right end of `line`. Returns what else the
/// line may tell of it, and the room that is left there.
pub(super) fn bag(
    ui: &mut Ui,
    shown: &Shown,
    things: Things,
    bag: &Bag,
    line: Rect,
    at: Rect,
    touched: &mut Touched,
) -> (String, Rect) {
    let cells = &shown.hands.cells;
    let mut what = "Мешок".to_owned();
    // More than the slots show.
    if cells.hidden() > 0 {
        what += &format!(" +{}", cells.hidden());
    }
    if let Some(until) = bag.until {
        what += &format!(", {} с", shown.view.seconds_until(until));
    }
    let take_all = take_all(ui, shown, line, &what);
    // Whoever holds it while the bag goes, or through a portal, stands before another one.
    if clicked(ui, &take_all, PointerButton::Primary, (things.you, bag.id)) {
        touched.press = Some(Press::TakeAll);
    }
    let places = places(things, cells.places(), Spot::Bag);
    slots(ui, shown, "bag", places, at, touched);
    (what, line.with_max_x(take_all.rect.left() - GAP))
}

/// At the right end of `line`. If the key has a name so long that `what` would be cut beside it, only
/// the key is there. It takes no focus, or the key of the volley would press it.
fn take_all(ui: &mut Ui, shown: &Shown, line: Rect, what: &str) -> Response {
    let line = line.expand2(OVER);
    let builder = UiBuilder::new()
        .scope_id(ui.scope_id().with("take all"))
        .max_rect(line)
        .layout(Layout::right_to_left(Align::Center))
        .sense(Sense::CLICK);
    let inside = ui.scope_builder(builder, |ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        ui.allocate_ui_with_layout(vec2(KEY, line.height()), *ui.layout(), |ui| {
            small_key_of(ui, shown, Command::TakeAll);
        });
        let colour = if ui.response().hovered() { TEXT } else { DIM };
        let room = ui.available_width();
        let words = line_of(ui, "взять всё", room, colour, FontFamily::Proportional);
        let beside = room - words.size().x - GAP;
        if !line_of(ui, what, beside, ACCENT, bold()).elided {
            ui.label(words);
        }
    });
    inside.response
}

struct Place<'a> {
    /// If nothing else belongs there.
    kind: Option<Slot>,
    thing: Option<(Spot, &'a Item)>,
}

fn places<'a>(
    things: Things<'a>,
    places: impl Iterator<Item = Option<u8>>,
    spot: fn(u8) -> Spot,
) -> impl Iterator<Item = Place<'a>> {
    let thing = move |place: u8| Some((spot(place), things.at(spot(place))?));
    places.map(move |place| Place {
        kind: None,
        thing: place.and_then(thing),
    })
}

/// In rows from the corner of `at` on. Each keeps its id whatever else is on the panel, or a click
/// would be lost.
fn slots<'a>(
    ui: &mut Ui,
    shown: &Shown,
    name: &str,
    places: impl Iterator<Item = Place<'a>>,
    at: Rect,
    touched: &mut Touched,
) {
    for (number, place) in places.enumerate() {
        let (row, column) = (number / COLUMNS, number % COLUMNS);
        let corner = at.min + vec2(column as f32, row as f32) * (SLOT_SIZE + SLOT_GAP);
        let builder = UiBuilder::new()
            .scope_id(ui.scope_id().with((name, number)))
            .max_rect(Rect::from_min_size(corner, Vec2::splat(SLOT_SIZE)));
        ui.scope_builder(builder, |ui| thing(ui, shown, &place, touched));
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
        touched.pointed = Some(Pointed {
            what: What::Thing(spot),
            top: slot.rect.top(),
        });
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
