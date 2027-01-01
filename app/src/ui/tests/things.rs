//! The things of the player and what is told of them.

use sim::defs::{ItemKind, Slot, Stat, StatBonus};
use sim::loot::BAG_REACH;
use sim::player::damage_to_enemy;

use super::*;
use crate::hands::Spot::{Backpack, Bag, Worn};
use crate::hands::tests::bag;

pub(super) fn item(uid: u64, def: &str) -> Option<Item> {
    let def = ItemDefId(def.to_owned());
    Some(Item { uid, def })
}

/// With something in every place.
pub(super) fn rich() -> Character {
    let bundle = bundle();
    let (class, def) = bundle.content.classes.first_key_value().unwrap();
    let mut character = Character::new(class.clone(), def, || 1);
    character.gear = [
        item(1, "musket_t2"),
        item(2, "volley_t2"),
        item(3, "armor_t2"),
        item(4, "ring_t2"),
    ];
    character.bag = [
        item(10, "musket_spring"),
        item(11, "king_pillow"),
        item(12, "armor_t4"),
        item(13, "ring_t3"),
        item(14, "pot_wis"),
        item(15, "pot_hp"),
        item(16, "lost_long_ago"),
        item(17, "ring_t1"),
    ];
    character
}

/// A bag at `pos` with more than there is room to show.
pub(super) fn heap(pos: Vec2) -> sim::loot::Bag {
    let things = [
        "musket_t4",
        "pot_atk",
        "pot_def",
        "pot_spd",
        "pot_dex",
        "pot_vit",
        "pot_mp",
        "tea",
        "volley_t4",
        "armor_t3",
        "ring_t4",
    ];
    let items = (100..).zip(things).map(|(uid, def)| item(uid, def));
    bag(pos, items.collect())
}

/// In the town, with the backpack of `rich` and nothing on the ground.
fn stage() -> Stage {
    let mut stage = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    stage.character = rich();
    stage
}

/// What is in the slots of the panel, from the first to the last.
fn slots(painted: &Painted) -> Vec<Vec<&str>> {
    let mut slots: Vec<Vec<&str>> = Vec::new();
    for quad in &painted.quads {
        match (&*quad.texture, slots.last_mut()) {
            ("slot" | "slot.hover", _) => slots.push(Vec::new()),
            // The corner comes after the panel.
            ("panel_fill", Some(_)) => break,
            ("key" | "mouse_left", _) | (_, None) => {}
            (name, _) if name.starts_with("stat_") => {}
            (name, Some(slot)) => slot.push(name),
        }
    }
    slots
}

/// Every text is in a frame, and none is written over another.
#[track_caller]
fn assert_tidy(stage: &Stage, painted: &Painted) {
    assert_panel_is_tidy(stage, painted);
    let frames = stage.on_field(painted).into_iter();
    let frames = frames.map(|frame| frame.shrink2(egui::vec2(9.0, 0.0)));
    let frames: Vec<Rect> = frames.chain([stage.panel()]).collect();
    for (number, (text, rect)) in painted.texts.iter().enumerate() {
        let inside = frames.iter().any(|frame| frame.contains_rect(*rect));
        assert!(inside, "{text:?} at {rect} leaves its place");
        for (other, place) in &painted.texts[..number] {
            let shared = rect.shrink(1.0).intersect(place.shrink(1.0));
            assert!(!shared.is_positive(), "{text:?} over {other:?}");
        }
    }
}

/// What the lowest card says, from top to bottom.
fn card_of(stage: &Stage, painted: &Painted) -> Vec<String> {
    let Some(card) = stage.cards(painted).pop() else {
        return Vec::new();
    };
    let texts = painted.texts.iter();
    let texts = texts.filter(|(_, rect)| card.contains_rect(*rect));
    texts.map(|(text, _)| text.clone()).collect()
}

fn card(stage: &Stage) -> Vec<String> {
    card_of(stage, &stage.settled())
}

/// What the card says while the mouse is on the last picture of that name.
fn hint(stage: &Stage, picture: &str) -> (Painted, Vec<String>) {
    let painted = stage.point_at(picture);
    let said = card_of(stage, &painted);
    (painted, said)
}

/// What a thing adds to the stats of whoever wears it.
fn bonus(stage: &Stage, id: &str) -> StatBonus {
    match &stage.bundle.content.items[&ItemDefId(id.to_owned())].kind {
        ItemKind::Gear { stats, .. } => *stats,
        _ => panic!("{id} cannot be worn"),
    }
}

#[test]
fn the_slots_show_what_is_worn_and_carried() {
    let mut stage = stage();
    let painted = stage.settled();
    let expected = [
        vec!["musket_t2", "tier_2"],
        vec!["volley_t2", "tier_2"],
        vec!["armor_t2", "tier_2"],
        vec!["ring_t2", "tier_2"],
        vec!["musket_spring", "tier_unique"],
        vec!["king_pillow", "tier_unique"],
        vec!["armor_t4", "tier_4"],
        vec!["ring_t3", "tier_3"],
        vec!["pot_wis"],
        vec!["pot_hp"],
        vec![],
        vec!["ring_t1", "tier_1"],
    ];
    assert_eq!(slots(&painted)[..12], expected);
    // A thing without a picture is there all the same.
    painted.find("?");

    // Whoever has nothing sees what belongs where.
    stage.character.gear = Default::default();
    stage.character.bag = Default::default();
    let painted = stage.settled();
    let shapes = ["slot_weapon", "slot_ability", "slot_armor", "slot_ring"];
    let slots = slots(&painted);
    assert_eq!(slots[..4], shapes.map(|shape| vec![shape]));
    assert_eq!(slots.len(), 12);
    assert!(slots[4..].iter().all(Vec::is_empty));
    assert!(!painted.text().contains('?'));
}

#[test]
fn the_bag_is_shown_only_near_it() {
    let mut stage = stage();
    let me = stage.view.me.pos;
    assert!(!stage.settled().text().contains("Мешок"));
    for (distance, near) in [(0.0, true), (0.99, true), (1.01, false), (5.0, false)] {
        let pos = me + vec2(0.6, 0.8) * BAG_REACH * distance;
        stage.view.loot = vec![heap(pos)];
        let painted = stage.settled();
        assert_eq!(slots(&painted).len(), if near { 20 } else { 12 });
        let there = painted.texts.iter().any(|(text, _)| text == "Мешок +3");
        assert_eq!(there, near, "{distance}");
    }
    // Neither is one that is empty.
    let mut bag = heap(me);
    bag.items.fill(None);
    stage.view.loot = vec![bag];
    assert_eq!(slots(&stage.settled()).len(), 12);
}

/// A bag at the feet of the player, with the numbers from 0 on.
fn at_the_feet(stage: &mut Stage, things: &[&str]) {
    let items = (0..).zip(things).map(|(uid, def)| item(uid, def));
    stage.view.loot = vec![bag(stage.view.me.pos, items.collect())];
}

/// What is in the eight cells of the bag, and how much more there is.
fn cells(stage: &Stage) -> (Vec<String>, Option<String>) {
    let painted = stage.settled();
    let slots = slots(&painted);
    let bag = slots[12..].iter().map(|slot| slot.first().copied());
    let names: Vec<_> = bag.map(|name| name.unwrap_or("").to_owned()).collect();
    assert_eq!(names.len(), 8);
    let mut texts = painted.texts.iter();
    let more = texts.find_map(|(text, _)| text.strip_prefix("Мешок +"));
    (names, more.map(str::to_owned))
}

/// In the order of `sim::loot::roll`: the best one is the last.
const ELEVEN: [&str; 11] = [
    "pot_atk",
    "pot_def",
    "pot_spd",
    "pot_dex",
    "pot_vit",
    "pot_wis",
    "heal",
    "ring_t1",
    "musket_t4",
    "armor_t3",
    "king_pillow",
];

#[test]
fn the_best_of_a_full_bag_is_seen_first() {
    let mut stage = stage();
    at_the_feet(&mut stage, &ELEVEN.map(id_of));
    let (names, more) = cells(&stage);
    let best = [
        "king_pillow",
        "musket_t4",
        "armor_t3",
        "ring_t1",
        "pot_atk",
        "pot_def",
        "pot_spd",
        "pot_dex",
    ];
    assert_eq!(names, best);
    assert_eq!(more.as_deref(), Some("3"));

    // Another bag has nothing to do with it, and if all of it fits, it lies there as it fell.
    at_the_feet(&mut stage, &["pot_def", "tea", "armor_t3", "king_pillow"]);
    let (names, more) = cells(&stage);
    let all = ["pot_def", "heal", "armor_t3", "king_pillow", "", "", "", ""];
    assert_eq!(names, all);
    assert_eq!(more, None);
    // What is taken leaves its place empty.
    stage.view.loot[0].items[1] = None;
    let all = ["pot_def", "", "armor_t3", "king_pillow", "", "", "", ""];
    assert_eq!(cells(&stage), (all.map(str::to_owned).into(), None));
}

/// The tea has the picture of something else.
fn id_of(picture: &str) -> &str {
    if picture == "heal" { "tea" } else { picture }
}

/// Whichever is taken, the next one comes to its place, and the others stay where they are.
#[test]
fn every_thing_in_the_bag_is_seen_and_none_moves() {
    for first in 0..8 {
        let mut stage = stage();
        at_the_feet(&mut stage, &ELEVEN.map(id_of));
        let (mut names, _) = cells(&stage);
        let mut seen: Vec<String> = names.clone();
        for left in (0..ELEVEN.len()).rev() {
            // Not always from the same place.
            let there = (0..8).map(|n| (first + n * 3 + left) % 8);
            let cell = there.clone().find(|cell| !names[*cell].is_empty());
            let cell = cell.unwrap();
            let place = ELEVEN.iter().position(|name| *name == names[cell]);
            stage.view.loot[0].items[place.unwrap()] = None;
            if left == 0 {
                break;
            }
            let (next, more) = cells(&stage);
            for other in (0..8).filter(|other| *other != cell) {
                assert_eq!(next[other], names[other], "{left} left");
            }
            let shown = next.iter().filter(|name| !name.is_empty()).count();
            assert_eq!(shown, left.min(8), "{next:?}");
            let hidden = (left > 8).then(|| (left - 8).to_string());
            assert_eq!(more, hidden);
            seen.push(next[cell].clone());
            names = next;
        }
        seen.retain(|name| !name.is_empty());
        seen.sort();
        let mut all = ELEVEN.map(str::to_owned);
        all.sort();
        // Each of them once: what has gone does not come back.
        assert_eq!(seen, all);
        assert_eq!(slots(&stage.settled()).len(), 12);
    }
}

#[test]
fn a_click_tells_which_place_it_was() {
    let mut stage = stage();
    stage.view.loot = vec![heap(stage.view.me.pos)];
    let pos = |picture: &str| {
        let place = stage.settled().picture(picture);
        (place / viewport(stage.window).scale).center()
    };
    let button = |pos, button, pressed| Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    };
    for (picture, spot) in [
        ("musket_t2", Worn(Slot::Weapon)),
        ("volley_t2", Worn(Slot::Ability)),
        ("armor_t2", Worn(Slot::Armor)),
        ("ring_t2", Worn(Slot::Ring)),
        ("musket_spring", Backpack(0)),
        ("ring_t3", Backpack(3)),
        ("pot_wis", Backpack(4)),
        ("ring_t1", Backpack(7)),
        ("musket_t4", Bag(0)),
        ("pot_dex", Bag(4)),
        // The place in the bag, wherever it is shown.
        ("ring_t4", Bag(10)),
    ] {
        let pos = pos(picture);
        let clicked = stage.click_at(pos);
        assert_eq!(clicked.press, Some(Press::Left(spot)), "{picture}");
        assert_eq!((clicked.asked, clicked.change), (None, None));
        stage.wait();
        let down = stage.pass(vec![button(pos, PointerButton::Secondary, true)]);
        assert_eq!(down.press, None);
        let up = stage.pass(vec![button(pos, PointerButton::Secondary, false)]);
        assert_eq!(up.press, None, "{picture}");
        assert!(stage.covers(pos));
    }
    // Nothing takes more than one of them: what is said of the bag is no button.
    for x in [35.0, 110.0, 135.0] {
        let line = stage.panel().min + egui::vec2(x, 282.0);
        assert_eq!(stage.click_at(line).press, None);
    }
    // Neither Space nor Enter does anything there, whatever was clicked last.
    for pressed in [Key::Tab, Key::Space, Key::Tab, Key::Enter, Key::Space] {
        for down in [true, false] {
            assert_eq!(stage.pass(vec![key(pressed, down)]).press, None);
        }
    }

    // An empty place takes no click, and nothing does while the settings are open.
    stage.character.gear[3] = None;
    let ring = stage.settled().picture("slot_ring") / viewport(stage.window).scale;
    assert_eq!(stage.click_at(ring.center()).press, None);
    stage.open = settings(Place::Town, None).open;
    for picture in ["musket_t2", "musket_spring", "musket_t4"] {
        let place = stage.settled().picture(picture) / viewport(stage.window).scale;
        assert_eq!(stage.click_at(place.center()).press, None, "{picture}");
    }
}

/// A click is reported when the button is let go, and by then something else may be below the mouse.
#[test]
fn a_click_is_for_what_was_there_when_the_button_went_down() {
    let mut stage = stage();
    let place = stage.settled().picture("armor_t4") / viewport(stage.window).scale;
    let pos = place.center();
    for (which, press) in [(PointerButton::Primary, Press::Left(Backpack(2)))] {
        let button = |pressed| Event::PointerButton {
            pos,
            button: which,
            pressed,
            modifiers: Modifiers::NONE,
        };
        // What happens while the button is down, and what comes of the click.
        type Meanwhile = fn(&mut Stage);
        let cases: [(Meanwhile, Option<Press>); 4] = [
            (|_| {}, Some(press)),
            // It looks the same, but it is another one.
            (|stage| stage.character.bag[2] = item(70, "armor_t4"), None),
            // The player has gone through a portal with all of its things.
            (|stage| stage.you = EntityId(2), None),
            (|_| {}, Some(press)),
        ];
        for (number, (meanwhile, expected)) in cases.into_iter().enumerate() {
            (stage.character, stage.you) = (rich(), EntityId(1));
            stage.wait();
            stage.pass(vec![Event::PointerMoved(pos)]);
            stage.pass(vec![button(true)]);
            meanwhile(&mut stage);
            stage.pass(Vec::new());
            let up = stage.pass(vec![button(false)]);
            assert_eq!(up.press, expected, "{which:?} {number}");
        }
        // Both in one frame.
        stage.wait();
        let at_once = stage.pass(vec![button(true), button(false)]);
        assert_eq!(at_once.press, Some(press), "{which:?}");
        assert_eq!(at_once.presses, 1);
        // A quick hand clicks twice between two pictures.
        stage.wait();
        let twice = [true, false, true, false].map(button);
        let at_once = stage.pass(twice.to_vec());
        assert_eq!((at_once.press, at_once.presses), (Some(press), 2));
    }
    // Nothing was there when the button went down.
    stage.character = rich();
    stage.character.bag[2] = None;
    stage.wait();
    let button = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    stage.pass(vec![Event::PointerMoved(pos)]);
    stage.pass(vec![button(true)]);
    stage.character = rich();
    stage.pass(Vec::new());
    assert_eq!(stage.pass(vec![button(false)]).press, None);
}

#[test]
fn a_click_counts_whatever_else_comes_to_the_panel_meanwhile() {
    let mut stage = fighting();
    let boss = std::mem::take(&mut stage.view.enemies);
    let place = stage.settled().picture("armor_t4") / viewport(stage.window).scale;
    let button = |pressed| Event::PointerButton {
        pos: place.center(),
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    stage.pass(vec![Event::PointerMoved(place.center())]);
    stage.pass(vec![button(true)]);
    stage.view.enemies = boss;
    stage.view.loot = vec![heap(stage.view.me.pos)];
    stage.auto = true;
    stage.pass(Vec::new());
    let up = stage.pass(vec![button(false)]);
    assert_eq!(up.press, Some(Press::Left(Backpack(2))));
}

/// Regression guard: what the left button was for was forgotten as soon as the right one went down.
#[test]
fn each_button_remembers_for_itself_what_it_was_for() {
    use PointerButton::{Primary, Secondary};
    for (first, second, press) in [
        (Primary, Secondary, Some(Press::Left(Backpack(2)))),
        // The right one is for nothing here.
        (Secondary, Primary, None),
    ] {
        for changes in [false, true] {
            let mut stage = stage();
            let place = stage.settled().picture("armor_t4") / viewport(stage.window).scale;
            let pos = place.center();
            let button = |button, pressed| Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            };
            stage.pass(vec![Event::PointerMoved(pos)]);
            stage.pass(vec![button(first, true)]);
            if changes {
                stage.character.bag[2] = item(70, "armor_t4");
            }
            stage.pass(vec![button(second, true)]);
            let up = stage.pass(vec![button(first, false)]);
            assert_eq!(up.press, press.filter(|_| !changes), "{first:?} {changes}");
        }
    }
}

/// Regression guard: while a button is held on a thing, egui takes a click of the other one right beside
/// it for one on that thing. The thing was still known from an older click, so that one counted.
#[test]
fn what_a_press_was_for_is_forgotten_once_the_button_is_up() {
    use PointerButton::{Primary, Secondary};
    for (held, other) in [(Primary, Secondary), (Secondary, Primary)] {
        for lets_go_outside in [false, true] {
            let stage = stage();
            let place = stage.settled().picture("armor_t4") / viewport(stage.window).scale;
            let thing = place.right_center() - egui::vec2(1.0, 0.0);
            let (beside, field) = (thing + egui::vec2(5.0, 0.0), stage.field().center());
            let button = |pos, button, pressed| Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            };
            stage.pass(vec![Event::PointerMoved(thing)]);
            stage.pass(vec![button(thing, other, true)]);
            let end = if lets_go_outside { field } else { thing };
            stage.pass(vec![Event::PointerMoved(end)]);
            let up = stage.pass(vec![button(end, other, false)]);
            assert_eq!(up.press.is_some(), other == Primary && !lets_go_outside);
            stage.wait();

            stage.pass(vec![Event::PointerMoved(thing)]);
            stage.pass(vec![button(thing, held, true)]);
            stage.pass(vec![Event::PointerMoved(beside)]);
            stage.pass(vec![button(beside, other, true)]);
            let up = stage.pass(vec![button(beside, other, false)]);
            assert_eq!(up.press, None, "{other:?} {lets_go_outside}");
        }
    }
}

/// Regression guard: a click that ended in the same frame as the next press began counted for what that
/// press was for.
#[test]
fn a_click_that_ends_as_the_next_one_begins_is_for_its_own_press() {
    for changes in [false, true] {
        let mut stage = stage();
        let place = stage.settled().picture("armor_t4") / viewport(stage.window).scale;
        let pos = place.center();
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let expected = Some(Press::Left(Backpack(2)));
        stage.pass(vec![Event::PointerMoved(pos)]);
        stage.pass(vec![button(true)]);
        if changes {
            stage.character.bag[2] = item(70, "armor_t4");
        }
        let both = stage.pass(vec![button(false), button(true)]);
        assert_eq!(both.press, expected.filter(|_| !changes), "{changes}");
        assert_eq!(both.presses, usize::from(!changes));
        // The second one is for what is there now.
        assert_eq!(stage.pass(vec![button(false)]).press, expected);
    }
}

#[test]
fn the_hint_compares_with_what_is_worn() {
    let mut stage = stage();
    stage.view.loot = vec![heap(stage.view.me.pos)];
    let content = stage.bundle.content.clone();
    let shot = |id: &str| match &content.items[&ItemDefId(id.to_owned())].kind {
        ItemKind::Gear {
            shot: Some(shot), ..
        } => shot.clone(),
        _ => panic!("{id} does not shoot"),
    };
    let atk = effective_stats(&stage.character.base, &stage.character.gear, &content).atk;
    let real = |id: &str| damage_to_enemy(shot(id).damage, atk) as i64;
    let signed = |difference: i64| match difference {
        0.. => format!("+{difference}"),
        _ => format!("−{}", -difference),
    };

    // A better weapon: the damage is that of a real hit, not the one of the thing.
    let (painted, said) = hint(&stage, "musket_t4");
    let more = signed(real("musket_t4") - real("musket_t2"));
    assert!(more.starts_with('+'));
    for text in ["Гвардейский мушкет", "Надето: Жестяной мушкет", &more]
    {
        assert!(
            said.iter().any(|said| said == text),
            "no {text} in {said:?}"
        );
    }
    assert!(said.contains(&real("musket_t4").to_string()), "{said:?}");
    assert_ne!(real("musket_t4"), i64::from(shot("musket_t4").damage));
    assert_eq!(painted.colour(&more), GOOD);
    // What is the same is not worth a word.
    assert!(
        !said
            .iter()
            .any(|said| ["+0", "−0"].contains(&said.as_str()))
    );

    // More bullets, and each of them hurts less.
    let (painted, said) = hint(&stage, "musket_spring");
    let less = signed(real("musket_spring") - real("musket_t2"));
    let bullets = signed(i64::from(shot("musket_spring").count) - 1);
    assert!(said.contains(&less) && said.contains(&bullets), "{said:?}");
    assert!(less.starts_with('−'));
    assert_eq!(painted.colour(&less), WARNING);
    assert_eq!(painted.colour(&bullets), GOOD);
    assert!(said.contains(&"Оружие, уникальное".to_owned()), "{said:?}");

    // What the clothes and the ring add.
    let defence = |id: &str| i64::from(bonus(&stage, id).def);
    let health = |id: &str| i64::from(bonus(&stage, id).hp);
    for (picture, name, worn, stat, more) in [
        (
            "armor_t4",
            "Парадный мундир",
            "Суконный мундир",
            "Защита",
            signed(defence("armor_t4") - defence("armor_t2")),
        ),
        (
            "ring_t3",
            "Колечко с бусиной",
            "Медное колечко",
            "Здоровье",
            signed(health("ring_t3") - health("ring_t2")),
        ),
        (
            "ring_t1",
            "Колечко из бечёвки",
            "Медное колечко",
            "Здоровье",
            signed(health("ring_t1") - health("ring_t2")),
        ),
    ] {
        let (painted, said) = hint(&stage, picture);
        for text in [name, &format!("Надето: {worn}"), stat, &more] {
            assert!(
                said.iter().any(|said| said == text),
                "no {text} in {said:?}"
            );
        }
        let colour = if more.starts_with('+') { GOOD } else { WARNING };
        assert_eq!(painted.colour(&more), colour);
    }

    // What is worn is compared with nothing.
    let (_, said) = hint(&stage, "musket_t2");
    assert!(said.contains(&"Жестяной мушкет".to_owned()), "{said:?}");
    assert!(said.contains(&real("musket_t2").to_string()), "{said:?}");
    let compared = |said: &str| said.starts_with(['+', '−']) || said.contains("Надето");
    assert!(!said.iter().any(|said| compared(said)), "{said:?}");

    // So its numbers need no room beside them.
    let edge = |painted: &Painted, number: String| {
        let card = stage.cards(painted).pop().unwrap();
        let mut texts = painted.texts.iter();
        let place = texts.rfind(|(text, rect)| *text == number && card.contains_rect(*rect));
        card.right() - place.unwrap().1.right()
    };
    let (alone, _) = hint(&stage, "musket_t2");
    assert!(edge(&alone, real("musket_t2").to_string()) < 12.0);
    let (beside, _) = hint(&stage, "musket_t4");
    assert!(edge(&beside, real("musket_t4").to_string()) > 30.0);

    // Without anything there, all of it is a gain.
    let all = signed(defence("armor_t4"));
    stage.character.gear[2] = None;
    let (_, said) = hint(&stage, "armor_t4");
    assert!(said.contains(&all), "{said:?}");
    assert!(
        !said.iter().any(|said| said.contains("Надето:")),
        "{said:?}"
    );
}

/// Less of it is better.
#[test]
fn a_volley_that_costs_less_mana_is_better() {
    let mut stage = stage();
    let worn = stage.character.gear[1].clone().unwrap().def;
    let pillow = ItemDefId("king_pillow".to_owned());
    for (id, numbers) in [(worn, (40, 0.7, 12.0)), (pillow, (25, 0.5, 14.0))] {
        let item = stage.bundle.content.items.get_mut(&id).unwrap();
        let ItemKind::Gear {
            shot: Some(shot), ..
        } = &mut item.kind
        else {
            panic!("it does not shoot");
        };
        (shot.mana, shot.life, shot.speed) = numbers;
    }
    let (painted, said) = hint(&stage, "king_pillow");
    assert_eq!(painted.colour("−15"), GOOD, "{said:?}");
    assert!(said.contains(&"25".to_owned()), "{said:?}");
    // 7 tiles instead of 8.4, and 2 more in a second.
    assert_eq!(painted.colour("−1,4"), WARNING);
    assert_eq!(painted.colour("+2"), GOOD);
}

#[test]
fn a_potion_tells_what_it_does_and_how_far_it_goes() {
    let mut stage = stage();
    let rules = &mut stage.bundle.content.rules.player;
    (rules.pot_points, rules.pot_vitals) = (1, 5);
    (rules.heal_amount, rules.heal_max) = (80, 6);
    let class = stage.bundle.content.classes.get_mut(&stage.character.class);
    let cap = &mut class.unwrap().cap;
    (cap.wis, cap.hp) = (20, 250);
    let base = &mut stage.character.base;
    (base.wis, base.hp) = (10, 200);
    let (painted, said) = hint(&stage, "pot_wis");
    for text in [
        "Пузырёк мудрости",
        "Мудрость",
        "10 из 20",
        "+1",
        "Двойной щелчок – выпить",
    ] {
        assert!(
            said.iter().any(|said| said == text),
            "no {text} in {said:?}"
        );
    }
    assert_eq!(painted.colour("+1"), GOOD);
    let (_, said) = hint(&stage, "pot_hp");
    for text in ["200 из 250", "+5"] {
        assert!(
            said.iter().any(|said| said == text),
            "no {text} in {said:?}"
        );
    }
    // The last one gives only what is left, and after it there is nothing to gain.
    stage.character.base.hp = 248;
    let (_, said) = hint(&stage, "pot_hp");
    assert!(said.contains(&"+2".to_owned()), "{said:?}");
    stage.character.base.hp = 250;
    let (_, said) = hint(&stage, "pot_hp");
    assert!(said.contains(&"250 из 250".to_owned()), "{said:?}");
    assert!(said.contains(&"Выше уже не поднять".to_owned()), "{said:?}");
    assert!(!said.iter().any(|said| said.starts_with('+')), "{said:?}");
    assert!(
        !said.contains(&"Двойной щелчок – выпить".to_owned()),
        "{said:?}"
    );

    // Tea goes to the tea.
    stage.view.loot = vec![bag(stage.view.me.pos, vec![item(5, "tea")])];
    stage.character.heals = 2;
    let (_, said) = hint(&stage, "heal");
    let all = said.join("\n");
    for text in ["Кукольный чай", "80", "2 из 6", "Двойной щелчок – взять"]
    {
        assert!(all.contains(text), "no {text} in {said:?}");
    }
    // No more than the player can carry.
    stage.character.heals = 6;
    let (_, said) = hint(&stage, "heal");
    let all = said.join("\n");
    for text in ["6 из 6", "Больше чая не унести"] {
        assert!(all.contains(text), "no {text} in {said:?}");
    }
    assert!(!all.contains("щелчок"), "{said:?}");
}

/// Nothing promises what the rules would refuse.
#[test]
fn a_full_backpack_is_told_of_before_the_click() {
    let mut stage = stage();
    at_the_feet(&mut stage, &["armor_t3", "pot_atk", "tea"]);
    let full = "В рюкзаке нет места";
    for picture in ["armor_t3", "pot_atk"] {
        let (painted, said) = hint(&stage, picture);
        assert!(said.iter().any(|said| said == full), "{said:?}");
        assert_eq!(painted.colour(full), WARNING);
        assert!(!said.join("\n").contains("щелчок"), "{said:?}");
    }
    // Tea needs no place there.
    let (_, said) = hint(&stage, "heal");
    assert!(
        said.contains(&"Двойной щелчок – взять".to_owned()),
        "{said:?}"
    );
    assert!(!said.iter().any(|said| said == full), "{said:?}");
    // What is taken off goes there, too.
    let (_, said) = hint(&stage, "ring_t2");
    assert_eq!(said[0], "Медное колечко");
    assert!(!said.join("\n").contains("щелчок"), "{said:?}");

    stage.character.bag[5] = None;
    let (_, said) = hint(&stage, "ring_t2");
    assert!(
        said.contains(&"Двойной щелчок – снять".to_owned()),
        "{said:?}"
    );
    for picture in ["armor_t3", "pot_atk"] {
        let (_, said) = hint(&stage, picture);
        assert!(
            said.contains(&"Двойной щелчок – взять".to_owned()),
            "{said:?}"
        );
        assert!(!said.iter().any(|said| said == full), "{said:?}");
    }
}

#[test]
fn an_unknown_item_has_a_name() {
    let mut stage = stage();
    stage.view.loot = vec![bag(stage.view.me.pos, vec![item(5, "lost_long_ago")])];
    stage.character.gear[3] = item(4, "lost_too");
    // Room for the one in the bag.
    stage.character.bag[7] = None;
    let painted = stage.settled();
    let marks = painted.texts.iter().filter(|(text, _)| text == "?");
    let places: Vec<Rect> = marks.map(|(_, rect)| *rect).collect();
    // On the finger, in the backpack and in the bag.
    assert_eq!(places.len(), 3);
    for (place, click) in places.iter().zip([
        "Двойной щелчок – снять",
        "Потяните на поле – выбросить",
        "Двойной щелчок – взять",
    ]) {
        stage.pass(vec![Event::PointerMoved(place.center())]);
        let said = card(&stage);
        assert_eq!(said[0], "Неизвестная вещь");
        assert!(said.iter().any(|said| said == click), "{said:?}");
        // It can be neither worn nor drunk.
        for wrong in ["надеть", "выпить", "lost"] {
            assert!(!said.iter().any(|said| said.contains(wrong)), "{said:?}");
        }
    }
    // What it is compared with may be unknown, too.
    let (_, said) = hint(&stage, "ring_t3");
    assert!(
        said.contains(&"Надето: Неизвестная вещь".to_owned()),
        "{said:?}"
    );
}

#[test]
fn a_hint_belongs_to_the_mouse() {
    for kind in [WorldKind::Town, WorldKind::Arena] {
        for hints in [true, false] {
            let mut stage = with_hints(kind, hints);
            stage.character = rich();
            let calm = stage.settled();
            let (before, list) = (said_on_field(&stage), stage.corner(&calm));
            assert!(stage.cards(&calm).is_empty());

            // At once, and the list stays where it is.
            let place = calm.picture("armor_t4") / viewport(stage.window).scale;
            let painted = stage.pass(vec![Event::PointerMoved(place.center())]);
            let said = card_of(&stage, &painted);
            assert_eq!(said[0], "Парадный мундир");
            assert_eq!(stage.cards(&painted).len(), 1);
            assert_eq!(stage.corner(&painted), list);

            // An empty place has nothing to tell.
            stage.character.bag[7] = None;
            let last = place.translate(egui::vec2(28.0, 28.0)).center();
            stage.pass(vec![Event::PointerMoved(last)]);
            assert_eq!(said_on_field(&stage), before);
            stage.pass(vec![Event::PointerMoved(place.center())]);
            assert_eq!(card(&stage), said);
            stage.pass(vec![Event::PointerGone]);
            assert_eq!(said_on_field(&stage), before);
        }
    }
    // The settings are a menu of their own.
    let mut stage = stage();
    stage.open = settings(Place::Town, None).open;
    let painted = stage.point_at("armor_t4");
    assert!(!painted.text().contains("Парадный мундир"));
}

/// What the player sees while the answer is on its way.
#[test]
fn a_thing_fades_until_the_server_has_answered() {
    let stage = stage();
    let opacity = |stage: &Stage, picture: &str| {
        let mut seen = None;
        let textures = stage.ctx.tex_manager();
        let window = viewport(stage.window);
        let things = Things {
            you: stage.you,
            character: &stage.character,
            bag: None,
            content: &stage.bundle.content,
        };
        let shown = Shown {
            view: &stage.view,
            bundle: Some(&stage.bundle),
            map: None,
            ground: None,
            things: Some(things),
            hands: &stage.hands.borrow(),
            settings: &stage.settings,
            trouble: None,
            unsaved: None,
            open: None,
            pace: None,
            report: None,
            auto: false,
            developing: false,
            angle: 0.0,
            aim: 0.0,
            now: 0.0,
        };
        let output = stage.ctx.run_ui(RawInput::default(), |ui| {
            show(ui, window, &shown);
        });
        for clipped in &output.shapes {
            if let Shape::Mesh(mesh) = &clipped.shape
                && textures.read().meta(mesh.texture_id).unwrap().name == picture
            {
                seen = Some(mesh.vertices[0].color.a());
            }
        }
        output.drop_without_applying_deltas();
        seen.expect("no such picture")
    };
    assert_eq!(opacity(&stage, "armor_t4"), 255);
    let things = Things {
        you: stage.you,
        character: &stage.character,
        bag: None,
        content: &stage.bundle.content,
    };
    for _ in 0..2 {
        let press = Press::Left(Backpack(2));
        stage.hands.borrow_mut().press(press, things);
    }
    assert!(opacity(&stage, "armor_t4") < 160);
    assert_eq!(opacity(&stage, "ring_t3"), 255);
}

#[test]
fn the_name_and_the_signs_tell_of_the_stats() {
    let mut stage = stage();
    let cap = stage.bundle.content.classes[&stage.character.class].cap;
    stage.character.base.def = cap.def;
    let full = format!("{0}/{0}", cap.def);
    let less = format!("{}/{}", stage.character.base.atk, cap.atk);
    let [armor, ring] = [2, 3].map(|slot| stage.character.gear[slot].clone().unwrap().def.0);
    let added = [bonus(&stage, &armor).def, bonus(&stage, &ring).hp].map(|n| format!("+{n}"));
    let painted = stage.settled();
    let scale = viewport(stage.window).scale;
    let places = [
        painted.find("Солдатик"),
        painted.picture("stat_hp") / scale,
        painted.picture("stat_wis") / scale,
    ];
    for place in places {
        stage.pass(vec![Event::PointerGone]);
        assert!(!stage.settled().text().contains("Ловкость"));
        stage.pass(vec![Event::PointerMoved(place.center())]);
        let painted = stage.settled();
        let said = card_of(&stage, &painted);
        for (name, stat) in [
            ("Здоровье", Stat::Hp),
            ("Мана", Stat::Mp),
            ("Атака", Stat::Atk),
            ("Защита", Stat::Def),
            ("Скорость", Stat::Spd),
            ("Ловкость", Stat::Dex),
            ("Живучесть", Stat::Vit),
            ("Мудрость", Stat::Wis),
        ] {
            assert!(
                said.iter().any(|said| said == name),
                "no {name} in {said:?}"
            );
            let number = format!("{}/{}", stage.character.base.get(stat), cap.get(stat));
            assert!(said.contains(&number), "no {number} in {said:?}");
        }
        let card = stage.cards(&painted)[0];
        for icon in ["stat_hp", "stat_wis"] {
            assert!(card.contains_rect(painted.picture(icon) / scale));
        }
        // Only one is as high as it can be. The clothes come on top of that.
        assert_eq!(painted.colour(&full), ACCENT);
        assert_ne!(painted.colour(&less), ACCENT);
        assert_tidy(&stage, &painted);
        for added in &added {
            assert!(said.contains(added), "no {added} in {said:?}");
        }
    }
    // The tea beside the name is something else, and the mouse passes the others in a fight.
    for place in [
        painted.find("×2"),
        painted.find("131/200"),
        painted.find("80/100"),
        painted.picture("tube_hp") / scale,
        painted.picture("tube_mp") / scale,
    ] {
        stage.pass(vec![Event::PointerMoved(place.center())]);
        assert!(!stage.settled().text().contains("Ловкость"), "{place}");
    }
}

/// All the things there are, in every place where they can be. Nothing may be cut off or be written
/// over something else.
#[test]
fn every_thing_has_a_hint_that_fits() {
    let all: Vec<String> = bundle()
        .content
        .items
        .keys()
        .map(|id| id.0.clone())
        .collect();
    assert!(all.len() > 20);
    for kind in [WorldKind::Town, WorldKind::Arena] {
        let mut stage = full(kind);
        stage.report = None;
        for id in &all {
            let slot = match &stage.bundle.content.items[&ItemDefId(id.clone())].kind {
                ItemKind::Gear { slot, .. } => Some(*slot),
                _ => None,
            };
            let (gear, bag) = (stage.character.gear.clone(), stage.character.bag.clone());
            let backpack = stage.settled().quads;
            let slots: Vec<Rect> = backpack
                .iter()
                .filter(|quad| quad.texture.starts_with("slot"))
                .filter(|quad| ["slot", "slot.hover"].contains(&&*quad.texture))
                .map(|quad| quad.to / viewport(stage.window).scale)
                .collect();
            let mut places = vec![4, 12];
            stage.character.bag[0] = item(50, id);
            stage.view.loot[0].items = vec![item(51, id)];
            if let Some(slot) = slot {
                stage.character.gear[slot as usize] = item(52, id);
                places.push(slot as usize);
            }
            for place in places {
                stage.pass(vec![Event::PointerMoved(slots[place].center())]);
                let painted = stage.pass(Vec::new());
                let name = &stage.bundle.content.items[&ItemDefId(id.clone())].name;
                // The other one is the message, which is too long for the line.
                let [message, card] = stage.cards(&painted)[..] else {
                    panic!("two cards expected, {id}");
                };
                assert!(message.bottom() <= card.top() + 0.5, "{message} {card}");
                assert_card_is_in_its_place(&stage, card, slots[place].top());
                assert_tidy(&stage, &painted);
                let said = card_of(&stage, &painted);
                assert_eq!(&said[0], name);
                assert!(said.len() > 3, "{said:?}");
            }
            // And what is told before it is dropped.
            let field = stage.field().center();
            let painted = carry(&stage, slots[4].center(), field);
            assert!(painted.text().contains("Исчезнет с пола"), "{id}");
            assert_tidy(&stage, &painted);
            stage.pass(vec![left(field, false)]);
            stage.wait();
            (stage.character.gear, stage.character.bag) = (gear, bag);
        }
    }
}

/// Beside the panel, as high as what it is about, unless it would leave the screen there.
#[track_caller]
fn assert_card_is_in_its_place(stage: &Stage, card: Rect, top: f32) {
    let (field, window) = (stage.field(), stage.window);
    assert!(
        (card.right() - field.right()).abs() < 0.5,
        "{card}, {window}"
    );
    assert!((card.width() - 130.0).abs() < 1.0, "{card}, {window}");
    assert!(field.expand(0.5).contains_rect(card), "{card}, {window}");
    let top = top.min(field.bottom() - card.height());
    assert!((card.top() - top).abs() < 1.0, "{card} {top}, {window}");
}

#[test]
fn a_card_stays_on_the_screen() {
    for window in WINDOWS {
        let mut stage = stage();
        stage.window = window;
        let potions = ["pot_atk", "pot_def", "pot_spd", "pot_dex"];
        let gear = ["musket_t4", "volley_t4", "armor_t3", "ring_t4"];
        at_the_feet(&mut stage, &[potions, gear].concat());
        let scale = viewport(window).scale;
        // In the lower row of the bag, and in the first one of all.
        for (picture, pushed) in [("musket_t4", true), ("ring_t4", true), ("ring_t2", false)] {
            stage.settled();
            let painted = stage.point_at(picture);
            let [card] = stage.cards(&painted)[..] else {
                panic!("one card expected for {picture} in {window}");
            };
            let slot = painted.picture("slot.hover") / scale;
            assert_card_is_in_its_place(&stage, card, slot.top());
            if window == uvec2(1280, 720) {
                assert_eq!(card.top() < slot.top() - 1.0, pushed, "{picture}: {card}");
            }
        }
        // The stats have theirs where the mouse is, too.
        stage.view.loot.clear();
        let painted = stage.settled();
        for place in [
            painted.find("Солдатик"),
            painted.picture("stat_wis") / scale,
        ] {
            stage.pass(vec![Event::PointerMoved(place.center())]);
            let painted = stage.settled();
            let [card] = stage.cards(&painted)[..] else {
                panic!("one card expected at {place} in {window}");
            };
            assert!((card.right() - stage.panel().left()).abs() < 0.5, "{card}");
            assert!(stage.field().expand(0.5).contains_rect(card), "{card}");
            assert!(card.y_range().expand(1.0).contains(place.center().y));
        }
    }
}

/// In the smallest field there is, with all that there can be.
#[test]
fn the_corner_always_fits() {
    for kind in [WorldKind::Town, WorldKind::Arena] {
        for report in [false, true] {
            let mut stage = full(kind);
            stage.settings.hints_in_fight = true;
            stage.report = stage.report.filter(|_| report);
            let corner = stage.corner(&stage.settled());
            assert!(corner.height() > 100.0);
            assert!(corner.height() <= 360.0, "{kind:?}, {report}: {corner}");
        }
    }
}

// --- Dragging --------------------------------------------------------------------------------------

/// Where the slots are, in points: what is worn, the backpack, and the bag if there is one.
fn places(stage: &Stage) -> Vec<Rect> {
    let scale = viewport(stage.window).scale;
    let painted = stage.settled();
    let slots = painted.quads.iter();
    let slots = slots.filter(|quad| matches!(&*quad.texture, "slot" | "slot.hover"));
    slots.map(|quad| quad.to / scale).collect()
}

fn left(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

/// The left button goes down at `from`, and the mouse goes to `to` with it. Returns what is painted
/// then.
fn carry(stage: &Stage, from: Pos2, to: Pos2) -> Painted {
    stage.pass(vec![Event::PointerMoved(from)]);
    let pressed = stage.pass(vec![left(from, true)]);
    assert_eq!((pressed.press, pressed.drag), (None, None));
    for pos in [from + (to - from) / 2.0, to] {
        let moved = stage.pass(vec![Event::PointerMoved(pos)]);
        assert_eq!((moved.press, moved.drag), (None, None));
    }
    stage.pass(Vec::new())
}

/// What the panel tells of a thing that is taken at `from` and let go at `to`.
fn dragged(stage: &Stage, from: Pos2, to: Pos2) -> Option<(Dragged, Target)> {
    carry(stage, from, to);
    let released = stage.pass(vec![left(to, false)]);
    assert_eq!(released.press, None);
    assert_eq!((released.asked, released.change), (None, None));
    // Once.
    assert_eq!(stage.pass(Vec::new()).drag, None);
    stage.wait();
    released.drag
}

fn of(from: Spot, uid: u64) -> Dragged {
    Dragged { from, uid }
}

#[test]
fn a_thing_is_dragged_to_another_slot() {
    let mut stage = stage();
    stage.view.loot = vec![heap(stage.view.me.pos)];
    stage.character.bag[5] = None;
    stage.character.gear[3] = None;
    let at: Vec<Pos2> = places(&stage).iter().map(Rect::center).collect();
    let (worn, backpack, bag) = (&at[..4], &at[4..12], &at[12..]);
    let to = |spot| Target::Spot(spot);
    for (from, what, place, target) in [
        (
            backpack[0],
            of(Backpack(0), 10),
            worn[0],
            to(Worn(Slot::Weapon)),
        ),
        (
            worn[0],
            of(Worn(Slot::Weapon), 1),
            backpack[0],
            to(Backpack(0)),
        ),
        (
            backpack[2],
            of(Backpack(2), 12),
            backpack[3],
            to(Backpack(3)),
        ),
        // A place with nothing in it is one, too.
        (
            worn[1],
            of(Worn(Slot::Ability), 2),
            backpack[5],
            to(Backpack(5)),
        ),
        (
            backpack[3],
            of(Backpack(3), 13),
            worn[3],
            to(Worn(Slot::Ring)),
        ),
        (bag[0], of(Bag(0), 100), backpack[5], to(Backpack(5))),
        // Whether it may be done is not for the panel to say.
        (
            backpack[0],
            of(Backpack(0), 10),
            worn[2],
            to(Worn(Slot::Armor)),
        ),
        // The place in the bag, wherever it is shown.
        (bag[1], of(Bag(8), 108), worn[0], to(Worn(Slot::Weapon))),
    ] {
        assert_eq!(dragged(&stage, from, place), Some((what, target)));
    }
    // Nothing follows the mouse any more.
    let painted = stage.settled();
    let muskets = painted.quads.iter();
    assert_eq!(
        muskets
            .filter(|quad| quad.texture == "musket_spring")
            .count(),
        1
    );
}

/// On the field, and on the bag that lies there.
#[test]
fn a_thing_let_go_over_the_field_is_for_the_floor() {
    let mut stage = stage();
    stage.view.loot = vec![heap(stage.view.me.pos)];
    let at: Vec<Pos2> = places(&stage).iter().map(Rect::center).collect();
    let field = stage.field();
    for (from, what, to) in [
        (at[4], of(Backpack(0), 10), field.center()),
        (
            at[4],
            of(Backpack(0), 10),
            field.left_top() + egui::vec2(3.0, 3.0),
        ),
        (
            at[4],
            of(Backpack(0), 10),
            field.right_bottom() - egui::vec2(1.0, 1.0),
        ),
        (at[0], of(Worn(Slot::Weapon), 1), field.center()),
        (at[6], of(Backpack(2), 12), at[12]),
        (at[6], of(Backpack(2), 12), at[19]),
        (at[12], of(Bag(0), 100), field.center()),
        (at[12], of(Bag(0), 100), at[13]),
    ] {
        assert_eq!(dragged(&stage, from, to), Some((what, Target::Floor)));
    }
}

#[test]
fn a_thing_let_go_elsewhere_stays() {
    let mut stage = stage();
    let at: Vec<Pos2> = places(&stage).iter().map(Rect::center).collect();
    let panel = stage.panel();
    // The map, the name, the gap between two slots, and the edge of the panel by the field.
    for to in [
        panel.min + egui::vec2(80.0, 60.0),
        panel.min + egui::vec2(80.0, 158.0),
        at[4] + egui::vec2(14.0, 0.0),
        egui::pos2(panel.left() + 0.5, at[4].y),
    ] {
        assert_eq!(dragged(&stage, at[4], to), None, "{to}");
    }
    // Nor where the stats are, with no bag in reach.
    let lowest = at[8] + egui::vec2(0.0, 60.0);
    assert_eq!(dragged(&stage, at[4], lowest), None);

    // The settings have come over it meanwhile.
    carry(&stage, at[4], at[5]);
    stage.open = settings(Place::Town, None).open;
    assert_eq!(stage.pass(vec![left(at[5], false)]).drag, None);
    stage.open = None;
    stage.wait();
    // The player has been out of the world and is back, with the button held all the while.
    carry(&stage, at[4], at[5]);
    stage.view.screen = Screen::Connecting;
    stage.pass(Vec::new());
    stage.view.screen = Screen::World;
    assert_eq!(stage.pass(vec![left(at[5], false)]).drag, None);
    stage.wait();
    // A thing that waits for the server is not taken.
    let things = Things {
        you: stage.you,
        character: &stage.character,
        bag: None,
        content: &stage.bundle.content,
    };
    for _ in 0..2 {
        let press = Press::Left(Backpack(2));
        stage.hands.borrow_mut().press(press, things);
    }
    carry(&stage, at[6], at[5]);
    assert_eq!(stage.pass(vec![left(at[5], false)]).drag, None);
}

/// The hand is not still between the two clicks.
#[test]
fn a_shaky_double_click_is_no_drag() {
    let stage = stage();
    let at = places(&stage)[6].center();
    for _ in 0..2 {
        stage.pass(vec![Event::PointerMoved(at)]);
        stage.pass(vec![left(at, true)]);
        let near = at + egui::vec2(3.0, 2.0);
        let moved = stage.pass(vec![Event::PointerMoved(near)]);
        assert_eq!((moved.press, moved.drag), (None, None));
        let released = stage.pass(vec![left(near, false)]);
        assert_eq!(released.press, Some(Press::Left(Backpack(2))));
        assert_eq!(released.drag, None);
    }
}

#[test]
fn the_card_stays_shut_while_a_thing_is_dragged() {
    let stage = stage();
    let at: Vec<Pos2> = places(&stage).iter().map(Rect::center).collect();
    stage.pass(vec![Event::PointerMoved(at[6])]);
    assert_eq!(card(&stage)[0], "Парадный мундир");
    // Neither its own nor the one of the thing it is over.
    for to in [at[6] + egui::vec2(8.0, 0.0), at[7], at[0]] {
        let painted = carry(&stage, at[6], to);
        assert_eq!(stage.cards(&painted), [], "{to}");
        stage.pass(vec![left(to, false)]);
        stage.wait();
    }
    stage.pass(vec![Event::PointerMoved(at[7])]);
    assert_eq!(
        card(&stage)[0],
        item_name(&item(13, "ring_t3").unwrap(), Some(&stage.bundle))
    );
}

/// How many lines are drawn around that place.
fn frames(painted: &Painted, place: Rect) -> usize {
    let near = |a: Pos2, b: Pos2| (a - b).abs().max_elem() < 0.75;
    let rects = painted.rects.iter();
    let around = rects.filter(|rect| near(rect.min, place.min) && near(rect.max, place.max));
    around.count()
}

#[test]
fn a_slot_that_takes_the_thing_is_framed() {
    let mut stage = stage();
    stage.character.bag[5] = None;
    stage.view.loot = vec![heap(stage.view.me.pos)];
    let places = places(&stage);
    let calm = stage.settled();
    let framed = |from: usize, to: usize| {
        let painted = carry(&stage, places[from].center(), places[to].center());
        let more = frames(&painted, places[to]) - frames(&calm, places[to]);
        stage.pass(vec![left(places[to].center(), false)]);
        stage.wait();
        more
    };
    // The musket from the backpack: on the weapon, on another thing, on an empty place.
    for to in [0, 6, 9] {
        assert_eq!(framed(4, to), 1, "{to}");
    }
    // It is no armour, and it is where it is already.
    for to in [2, 4] {
        assert_eq!(framed(4, to), 0, "{to}");
    }
    // From the bag, only to a place that is free.
    assert_eq!(framed(12, 9), 1);
    for to in [4, 0, 13] {
        assert_eq!(framed(12, to), 0, "{to}");
    }
    // The bag is the floor: the thing is framed as well, and it is as large as the slot.
    assert_eq!(framed(4, 12), 2);
    // Nothing is framed for a mouse that carries nothing.
    let idle = stage.pass(vec![Event::PointerMoved(places[9].center())]);
    assert_eq!(frames(&idle, places[9]), frames(&calm, places[9]));
}

/// Whoever drops a thing for a friend has to know of both before it is let go.
#[test]
fn the_floor_tells_what_is_lost() {
    let mut stage = stage();
    stage.view.loot = vec![heap(stage.view.me.pos)];
    let places = places(&stage);
    let alone = "Увидите её только вы";
    let field = stage.field();
    for (life, time) in [
        (60.0, "1 мин"),
        (180.0, "3 мин"),
        (90.0, "90 с"),
        (2.5, "2,5 с"),
    ] {
        stage.bundle.content.rules.player.drop_life = life;
        let gone = format!("Исчезнет с пола через {time}");
        let told =
            |painted: &Painted, text: &str| painted.texts.iter().any(|(said, _)| said == text);
        // The last but one is a thing that the game does not know.
        let things = [
            (4, true),
            (5, true),
            (6, false),
            (8, false),
            (10, false),
            (0, false),
        ];
        for (from, unique) in things {
            let from = places[from].center();
            for to in [
                field.center(),
                field.left_top() + egui::vec2(2.0, 2.0),
                field.right_bottom() - egui::vec2(2.0, 2.0),
                places[12].center(),
            ] {
                let painted = carry(&stage, from, to);
                assert_eq!(painted.colour(&gone), WARNING);
                assert_eq!(told(&painted, alone), unique);
                let screen = stage.screen();
                // The thing itself is where the mouse is, and a nameless one is a text.
                for (text, place) in painted.texts.iter().filter(|(text, _)| text != "?") {
                    assert!(screen.contains_rect(*place), "{text:?} at {place}");
                }
                assert_eq!(painted.cut, [""; 0]);
                stage.pass(vec![left(to, false)]);
                stage.wait();
            }
            // Not yet.
            let painted = carry(&stage, from, places[9].center());
            assert!(!told(&painted, &gone) && !told(&painted, alone));
            stage.pass(vec![left(places[9].center(), false)]);
            stage.wait();
        }
        // What lies on the floor stays there.
        let painted = carry(&stage, places[12].center(), field.center());
        assert!(!told(&painted, &gone));
        stage.pass(vec![left(field.center(), false)]);
        stage.wait();
    }
}

/// Things are dropped by hand alone.
#[test]
fn the_right_button_does_nothing_to_a_thing() {
    let mut stage = stage();
    stage.view.loot = vec![heap(stage.view.me.pos)];
    let places = places(&stage);
    let right = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    // What is worn, carried, and on the floor.
    for place in [0, 6, 12] {
        let calm = frames(&stage.settled(), places[place]);
        let pos = places[place].center();
        stage.pass(vec![Event::PointerMoved(pos)]);
        for _ in 0..3 {
            for pressed in [true, false] {
                let painted = stage.pass(vec![right(pos, pressed)]);
                assert_eq!((painted.press, painted.drag), (None, None));
                assert_eq!(frames(&painted, places[place]), calm);
            }
        }
        // Nor is it carried with that button.
        stage.pass(vec![right(pos, true)]);
        let field = stage.field().center();
        for to in [pos + (field - pos) / 2.0, field] {
            stage.pass(vec![Event::PointerMoved(to)]);
        }
        let painted = stage.pass(vec![right(field, false)]);
        assert_eq!((painted.press, painted.drag), (None, None));
        stage.wait();
    }
}

#[test]
fn the_card_tells_how_to_drop() {
    let mut stage = stage();
    stage.view.loot = vec![heap(stage.view.me.pos)];
    let how = "Потяните на поле – выбросить";
    for (picture, told) in [
        ("armor_t4", true),
        ("pot_wis", true),
        ("armor_t2", true),
        ("musket_t4", false),
    ] {
        let (painted, said) = hint(&stage, picture);
        assert_eq!(said.iter().any(|said| said == how), told, "{said:?}");
        assert_eq!(painted.cut, [""; 0]);
        assert!(!said.iter().any(|said| said.contains("кнопк")), "{said:?}");
    }
}

// --- What the final review found -------------------------------------------------------------------

/// Regression guard: only the right edge of the window was known, so a thing that was carried out of
/// the window to be rid of the drag was thrown on the floor.
#[test]
fn a_thing_let_go_outside_the_window_stays() {
    let stage = stage();
    let from = places(&stage)[4].center();
    let screen = stage.screen();
    for to in [
        egui::pos2(-20.0, 100.0),
        egui::pos2(200.0, -20.0),
        egui::pos2(200.0, screen.bottom() + 20.0),
        egui::pos2(screen.right() + 20.0, 100.0),
    ] {
        assert_eq!(dragged(&stage, from, to), None, "{to}");
    }
}

/// Regression guard: egui begins a drag as soon as the mouse leaves the slot, however little it has
/// moved, and the click that ends there was a drag to the next slot as well.
#[test]
fn a_click_that_slips_over_the_edge_is_a_click() {
    let stage = stage();
    let at = places(&stage)[4].center() + egui::vec2(11.0, 0.0);
    let beside = at + egui::vec2(5.0, 0.0);
    for _ in 0..2 {
        stage.pass(vec![Event::PointerMoved(at)]);
        stage.pass(vec![left(at, true)]);
        let moved = stage.pass(vec![Event::PointerMoved(beside)]);
        assert_eq!((moved.press, moved.drag), (None, None));
        let released = stage.pass(vec![left(beside, false)]);
        assert_eq!(released.press, Some(Press::Left(Backpack(0))));
        assert_eq!(released.drag, None);
    }
}

/// Regression guard: the place was the one of the mouse at the end of the frame.
#[test]
fn a_thing_goes_where_the_button_was_let_go() {
    let stage = stage();
    let at: Vec<Pos2> = places(&stage).iter().map(Rect::center).collect();
    let what = of(Backpack(0), 10);
    let (field, edge) = (stage.field().center(), stage.panel().left());
    let weapon = Some((what, Target::Spot(Worn(Slot::Weapon))));
    for (to, then, expected) in [
        (at[0], field, weapon),
        (at[0], at[5], weapon),
        (at[0], at[0] + egui::vec2(14.0, 0.0), weapon),
        (
            egui::pos2(edge + 2.0, at[0].y),
            egui::pos2(edge - 2.0, at[0].y),
            None,
        ),
        (field, at[0], Some((what, Target::Floor))),
    ] {
        carry(&stage, at[4], to);
        let released = stage.pass(vec![left(to, false), Event::PointerMoved(then)]);
        assert_eq!(released.drag, expected, "{to} {then}");
        stage.wait();
    }
}

/// Regression guard: a release that egui never heard of left the thing in the hand, and the next click
/// on the field threw it away.
#[test]
fn a_new_press_ends_what_was_carried() {
    let stage = stage();
    let from = places(&stage)[4].center();
    let field = stage.field().center();
    carry(&stage, from, field);
    stage.pass(vec![Event::PointerGone]);
    stage.pass(vec![Event::PointerMoved(field)]);
    let pressed = stage.pass(vec![left(field, true)]);
    assert_eq!(pressed.drag, None);
    assert_eq!(stage.pass(vec![left(field, false)]).drag, None);
}

/// Regression guard: egui looks for what is pressed at the last place of the frame.
#[test]
fn the_thing_that_is_taken_is_the_one_that_was_pressed() {
    let stage = stage();
    let places = places(&stage);
    let at = places[4].center() + egui::vec2(10.0, 0.0);
    stage.pass(vec![Event::PointerMoved(at)]);
    stage.pass(vec![
        left(at, true),
        Event::PointerMoved(places[5].center()),
    ]);
    let field = stage.field().center();
    stage.pass(vec![Event::PointerMoved(field)]);
    let released = stage.pass(vec![left(field, false)]);
    assert_ne!(released.drag.map(|(what, _)| what.uid), Some(11));
}

/// Regression guard: a thing that senses drags is hovered wherever the mouse goes with a button down.
#[test]
fn a_card_closes_when_the_mouse_has_left_with_a_button_down() {
    let stage = stage();
    let at = places(&stage)[6].center();
    let right = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    stage.pass(vec![Event::PointerMoved(at)]);
    stage.pass(vec![right(at, true)]);
    let field = stage.field().center();
    stage.pass(vec![Event::PointerMoved(field)]);
    let painted = stage.pass(Vec::new());
    assert_eq!(stage.cards(&painted), []);
    stage.pass(vec![right(field, false)]);
}

#[test]
fn escape_puts_the_thing_back() {
    let stage = stage();
    let from = places(&stage)[4].center();
    let field = stage.field().center();
    carry(&stage, from, field);
    for pressed in [true, false] {
        stage.pass(vec![key(Key::Escape, pressed)]);
    }
    let painted = stage.pass(Vec::new());
    let muskets = painted.quads.iter();
    assert_eq!(
        muskets
            .filter(|quad| quad.texture == "musket_spring")
            .count(),
        1
    );
    assert_eq!(stage.pass(vec![left(field, false)]).drag, None);
}

#[test]
fn the_thing_follows_the_mouse() {
    let stage = stage();
    let places = places(&stage);
    let scale = viewport(stage.window).scale;
    let field = stage.field();
    for to in [
        field.center(),
        field.left_top() + egui::vec2(40.0, 40.0),
        places[9].center(),
    ] {
        let painted = carry(&stage, places[4].center(), to);
        let muskets = painted.quads.iter();
        let muskets: Vec<&Quad> = muskets
            .filter(|quad| quad.texture == "musket_spring")
            .collect();
        let [_, carried] = muskets[..] else {
            panic!("{} pictures of it", muskets.len());
        };
        let middle = (carried.to / scale).center();
        assert!((middle - to).abs().max_elem() < 1.0, "{middle} {to}");
        // All of it, also where the panel is not.
        assert!(carried.clip.contains_rect(carried.to), "{to}");
        stage.pass(vec![left(to, false)]);
        stage.wait();
    }
}
