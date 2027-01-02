//! The things of the player on the panel: what it wears, what it carries, and what lies on the rug
//! before it.

use egui::{Event, Id, Key, PointerButton, Pos2, Rect, Response, Sense, Ui, UiBuilder, Vec2, vec2};
use sim::EntityId;
use sim::character::Item;
use sim::defs::Slot;
use sim::loot::Bag;

use super::widgets::{SLOT_SIZE, carried, frame_around, slot};
use super::{ACCENT, Shown, WARNING, hint};
use crate::hands::{Dragged, Press, Spot, Target, Things};

/// In the order of `Character::gear`.
pub(super) const SLOTS: [Slot; 4] = [Slot::Weapon, Slot::Ability, Slot::Armor, Slot::Ring];
pub(super) const SLOT_GAP: f32 = 2.0;
/// How many slots stand beside each other.
const COLUMNS: usize = SLOTS.len();
/// How much is left to see of a thing with which nothing can be done for the moment.
const FADED: f32 = 0.45;

/// What the mouse does on the panel.
#[derive(Default)]
pub(super) struct Touched {
    /// Every click of this frame on a thing, in order.
    pub presses: Vec<Press>,
    pub pointed: Option<Pointed>,
    /// A thing that was let go in this frame, and where.
    pub drag: Option<(Dragged, Target)>,
    /// Where the thing that the mouse carries would go.
    over: Option<Target>,
}

/// What the mouse carries, and whose it is. It is kept from one frame to the next.
#[derive(Clone, Copy)]
struct Held {
    what: Dragged,
    you: EntityId,
}

fn held_id() -> Id {
    Id::unique("held thing")
}

/// Nothing is carried any more.
pub(super) fn forget(ui: &Ui) {
    ui.data_mut(|data| data.remove::<Held>(held_id()));
}

/// Draws the thing that the mouse carries, and tells where it is let go: on a slot, or on the field
/// left of `panel`, which is the floor. Returns whether there is one. Called after the slots.
pub(super) fn carry(
    ui: &mut Ui,
    shown: &Shown,
    things: Things,
    panel: Rect,
    touched: &mut Touched,
) -> bool {
    let Some(held) = ui.data(|data| data.get_temp::<Held>(held_id())) else {
        return false;
    };
    let (down, released, given_up, window) = ui.input(|input| {
        let pointer = &input.pointer;
        // The button goes down anew: its release was lost, and this press is for something else.
        let pressed_first = left_button(&input.events).next() == Some(true);
        let given_up = pressed_first || input.key_pressed(Key::Escape);
        let released = pointer.primary_released();
        (
            pointer.primary_down(),
            released,
            given_up,
            input.viewport_rect(),
        )
    });
    let pos = hand(ui);
    // As it was when it was taken, or it is not the one that follows the mouse.
    let what = held.what;
    let item = things.at(what.from).filter(|item| item.uid == what.uid);
    let lasts = held.you == things.you && shown.open.is_none() && (down || released);
    let Some(item) = item.filter(|_| lasts && !given_up) else {
        forget(ui);
        return false;
    };
    // Whoever carries a thing out of the window wants to be rid of the drag, not of the thing.
    let on_field = pos.is_some_and(|pos| pos.x < panel.left() && window.contains(pos));
    let target = touched.over.or(on_field.then_some(Target::Floor));
    if released {
        forget(ui);
        // egui begins a drag as soon as the mouse leaves the slot, and the same release may still be
        // a click there: then it is one.
        let clicked = touched.presses.contains(&Press::Left(what.from));
        touched.drag = target.filter(|_| !clicked).map(|target| (what, target));
        return true;
    }
    if let Some(pos) = pos {
        let floor = Target::Floor;
        let lost = target == Some(floor) && shown.hands.can_drag(what, floor, things);
        carried(ui, item, shown.bundle, pos, lost);
        if lost {
            hint::loss(ui, pos, things, item);
        }
    }
    true
}

/// Whether the left button went down or up, for each time in this frame, in order.
fn left_button(events: &[Event]) -> impl Iterator<Item = bool> {
    events.iter().filter_map(|event| match event {
        Event::PointerButton {
            button: PointerButton::Primary,
            pressed,
            ..
        } => Some(*pressed),
        _ => None,
    })
}

/// Where the hand is with what it carries: where the left button was let go in this frame, or else
/// where the mouse is. The mouse may have gone on within the frame.
fn hand(ui: &Ui) -> Option<Pos2> {
    ui.input(|input| {
        let let_go = input.events.iter().find_map(|event| match event {
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: false,
                ..
            } => Some(*pos),
            _ => None,
        });
        let_go.or(input.pointer.latest_pos())
    })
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
    Experience,
    Level,
    /// A button of the map: the one for closer, or the other one.
    Zoom(bool),
    Thing(Spot),
}

pub(super) fn worn(ui: &mut Ui, shown: &Shown, things: Things, at: Rect, touched: &mut Touched) {
    let gear = SLOTS.into_iter().zip(&things.character.gear);
    let gear = gear.map(|(kind, item)| Place {
        kind: Some(kind),
        target: Target::Spot(Spot::Worn(kind)),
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
    let backpack = (0..).zip(backpack).map(|(number, place)| Place {
        target: Target::Spot(Spot::Backpack(number)),
        ..place
    });
    slots(ui, shown, "backpack", backpack, at, touched);
}

/// The one on the rug. Returns what the line above may tell of it.
pub(super) fn bag(
    ui: &mut Ui,
    shown: &Shown,
    things: Things,
    bag: &Bag,
    at: Rect,
    touched: &mut Touched,
) -> String {
    let cells = &shown.hands.cells;
    let mut what = "Мешок".to_owned();
    // More than the slots show.
    if cells.hidden() > 0 {
        what += &format!(" +{}", cells.hidden());
    }
    if let Some(until) = bag.until {
        what += &format!(", {} с", shown.view.seconds_until(until));
    }
    let places = places(things, cells.places(), Spot::Bag);
    slots(ui, shown, "bag", places, at, touched);
    what
}

struct Place<'a> {
    /// If nothing else belongs there.
    kind: Option<Slot>,
    /// Where a thing goes that is let go there. The bag is the floor.
    target: Target,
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
        target: Target::Floor,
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
    let held = ui.data(|data| data.get_temp::<Held>(held_id()));
    let you = shown.things.map(|things| things.you);
    let held = held.filter(|held| Some(held.you) == you && shown.open.is_none());
    let held = held.map(|held| held.what);
    for (number, place) in places.enumerate() {
        let (row, column) = (number / COLUMNS, number % COLUMNS);
        let corner = at.min + vec2(column as f32, row as f32) * (SLOT_SIZE + SLOT_GAP);
        let builder = UiBuilder::new()
            .scope_id(ui.scope_id().with((name, number)))
            .max_rect(Rect::from_min_size(corner, Vec2::splat(SLOT_SIZE)));
        ui.scope_builder(builder, |ui| thing(ui, shown, &place, held, touched));
    }
}

/// What lies in a slot, and for whom.
type Below = Option<(EntityId, u64)>;

fn thing(ui: &mut Ui, shown: &Shown, place: &Place, held: Option<Dragged>, touched: &mut Touched) {
    let sense = match place.thing {
        // Without the focus: no key does anything here.
        Some(_) => Sense::CLICK | Sense::DRAG,
        None => Sense::hover(),
    };
    let taken = |(from, item): (Spot, &Item)| Dragged {
        from,
        uid: item.uid,
    };
    let waits = place
        .thing
        .is_some_and(|(spot, _)| shown.hands.is_waiting(spot));
    // It is on its way with the mouse.
    let faded = waits || (held.is_some() && held == place.thing.map(taken));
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
    let left = PointerButton::Primary;
    let pressed_for = pressed_for(ui, &slot, below);
    let clicks = match slot.clicked_by(left) && pressed_for {
        // Letting go of what was carried is none of them.
        true => (clicks_on(ui, slot.rect) - usize::from(held.is_some())).max(1),
        false => 0,
    };
    if let Some(what) = held
        && hand(ui).is_some_and(|pos| slot.rect.contains(pos))
    {
        touched.over = Some(place.target);
        let fits = |things| shown.hands.can_drag(what, place.target, things);
        if shown.things.is_some_and(fits) {
            let lost = place.target == Target::Floor;
            frame_around(ui, slot.rect, if lost { WARNING } else { ACCENT });
        }
    }
    let Some((spot, _)) = place.thing else {
        return;
    };
    // egui looks for what is pressed at the last place of the frame, which may be the next slot.
    let pressed_here = ui.input(|input| input.pointer.press_origin());
    let pressed_here =
        pressed_here.is_some_and(|pos| slot.rect.expand(SLOT_GAP / 2.0).contains(pos));
    if slot.drag_started_by(PointerButton::Primary)
        && pressed_for
        && pressed_here
        && !waits
        && let Some(you) = you
    {
        let what = place.thing.map(taken);
        ui.data_mut(|data| what.map(|what| data.insert_temp(held_id(), Held { what, you })));
    }
    // With a button down, it is hovered wherever the mouse has gone.
    if slot.hovered() && slot.contains_pointer() {
        touched.pointed = Some(Pointed {
            what: What::Thing(spot),
            top: slot.rect.top(),
        });
    }
    let clicks = std::iter::repeat_n(Press::Left(spot), clicks);
    touched.presses.extend(clicks);
}

/// How often `at`, which was clicked, was clicked in this frame. A quick hand does it twice between
/// two pictures, and egui tells of one.
fn clicks_on(ui: &Ui, at: Rect) -> usize {
    let is_one = |event: &&Event| match event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: false,
            ..
        } => at.contains(*pos),
        _ => false,
    };
    let clicks = ui.input(|input| input.events.iter().filter(is_one).count());
    clicks.max(1)
}

/// Whether the press of the left button on `at` that lasts or ends in this frame began when `below`
/// was there. A click is reported when the button is let go, and by then something else may be there.
/// What the press was for is forgotten then, or it would also do for a click that began elsewhere.
fn pressed_for(ui: &Ui, at: &Response, below: Below) -> bool {
    let (id, button) = (at.id.with("pressed for"), PointerButton::Primary);
    let mut pressed_for = ui.data(|data| data.get_temp::<Below>(id));
    if at.contains_pointer() && ui.input(|input| input.pointer.button_pressed(button)) {
        ui.data_mut(|data| data.insert_temp(id, below));
        // A press from before this frame has ended first, and the click is that one.
        pressed_for.get_or_insert(below);
    }
    if !ui.input(|input| input.pointer.button_down(button)) {
        ui.data_mut(|data| data.remove::<Below>(id));
    }
    pressed_for == Some(below)
}
