//! The panel beside the field, as in docs/art-tasks/10-right-panel.md: where the player is, how it is
//! and what it has. Everything has a place of its own, so nothing moves in a fight.

use egui::{
    Align, Align2, Color32, FontFamily, FontId, Layout, Rect, RichText, Sense, TextStyle, Ui,
    UiBuilder, Vec2, pos2, vec2,
};
use protocol::ClientMsg;
use render::Viewport;
use sim::arena::ArenaPhase;
use sim::character::{Character, effective_stats};
use sim::defs::{EnemyDefId, Ground, OwnSprite, Stat};
use sim::levels::xp_to_leave;
use sim::map::PORTAL_REACH;
use sim::world::WorldKind;

use super::hint::{self, picture_of};
use super::inventory::{self, Pointed, Touched, What};
use super::keys::{HOME, OVER, key_of, small_key_of, way_to};
use super::settings::Change;
use super::skin::{Skin, TEA};
use super::widgets::{
    Mouse, area_at, back_of_panel, bar, draw_at, fitted, galley_at, line_of, map_frame, picture,
    piece, piece_sized, size_of, small_button, strip, text_at, tube,
};
use super::{
    ACCENT, Answer, DIM, GOOD, MAIN_STAT, Shown, TEXT, TITLE, WARNING, bold, class_name, ornate,
};
use crate::hands::Things;
use crate::settings::Command;

/// In points from the corner of the panel. In a higher window, the tubes are longer by what there is
/// more.
const HEALTH: Rect = place(5.0, 7.0, 12.0, 330.0);
const MANA: Rect = place(17.0, 7.0, 9.0, 330.0);
/// Below the tubes.
const HEALTH_SIGN: Rect = place(5.0, 341.0, 12.0, 12.0);
const MANA_SIGN: Rect = place(15.5, 341.0, 12.0, 12.0);
const MAP_FRAME: Rect = place(27.0, 7.0, 118.0, 118.0);
/// The window of the frame.
pub(super) const MAP: Rect = place(31.0, 11.0, 110.0, 110.0);
/// In the upper right corner of the map: closer, and below it farther.
pub(super) const MAP_BUTTONS: [Rect; 2] = [
    place(127.0, 13.0, 13.0, 13.0),
    place(127.0, 28.0, 13.0, 13.0),
];
/// The name of the map and the round, on the map.
const WHERE: Rect = place(31.0, 110.6, 110.0, 11.0);
/// The name of the boss, or when it comes.
const BOSS: Rect = place(31.0, 127.0, 110.0, 9.0);
const BOSS_BAR: Rect = place(31.0, 136.0, 110.0, 12.0);
const CHARACTER: Rect = place(31.0, 150.0, 110.0, 16.0);
const NUMBERS: Rect = place(31.0, 169.0, 110.0, 10.0);
/// In the middle of the numbers, at its right end: «авто» has what is left of it.
/// Numbers of four digits and a level of two do not fit together; today's caps cannot reach that.
const LEVEL: Rect = place(91.0, 169.0, 12.0, 10.0);
const XP: Rect = place(31.0, 180.0, 110.0, 3.0);
const WORN: Rect = place(31.0, 184.0, 110.0, 26.0);
const BACKPACK: Rect = place(31.0, 217.0, 110.0, 54.0);
const LINE: Rect = place(31.0, 277.0, 110.0, 10.0);
/// Or the bag if there is one near by.
const LOWEST: Rect = place(31.0, 292.0, 110.0, 54.0);
/// In the place of the boss.
const BUTTONS: [Rect; 2] = [
    place(31.0, 127.0, 54.0, 20.0),
    place(87.0, 127.0, 54.0, 20.0),
];

/// What the town says to whoever stands at none of its doors.
pub(super) const DOORS: &str = "Дверцы: ковёр и чердак";

const HEIGHT: f32 = 2.0 * Viewport::BASE_HALF.y;
const EMPTY_MAP: Color32 = {
    let [r, g, b] = Ground::DARK;
    Color32::from_rgb(r, g, b)
};
/// Of the ground below the name.
const SHADE: f32 = 0.82;
const HEALTH_NUMBER: Color32 = Color32::from_rgb(0x8f, 0xe3, 0x94);
const MANA_NUMBER: Color32 = Color32::from_rgb(0x9c, 0xc8, 0xff);

const NAME_FONT: f32 = 12.5;
const NUMBER_FONT: f32 = 9.0;
const TEA_FONT: f32 = 7.5;
const STAT_FONT: f32 = 8.0;
/// No letter of a long name is smaller.
const LEAST_NAME: f32 = 7.0;
/// Between two things beside each other.
const GAP: f32 = 3.0;
const TEA_SIZE: f32 = 14.0;
const TEA_GAP: f32 = 2.0;
/// At most so much is for the key beside the tea. The rest is for the name.
const TEA_KEY: f32 = 43.0;
/// From the left edge to the signs of the stats.
const STAT_COLUMNS: [f32; 2] = [10.0, 61.0];
const STAT_LINE: f32 = 14.0;
const STAT_SIGN: f32 = 12.0;
const STAT_GAP: f32 = 4.0;
/// Of the whole sign of a bad link, which is higher than the line.
const SIGN: f32 = 0.8;

const fn place(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect::from_min_max(pos2(x, y), pos2(x + width, y + height))
}

/// Fills `at`, with a card beside it for what it has no room for.
pub(super) fn show(ui: &Ui, at: Rect, shown: &Shown) -> Answer {
    let (side, corner) = (Align2::LEFT_TOP, at.min);
    let (answer, pointed, message) = area_at(ui, "panel", side, corner, Mouse::Area, |ui| {
        ui.allocate_rect(at, Sense::hover());
        ui.painter().add(back_of_panel(ui, at));
        let to = |place: Rect| place.translate(at.min.to_vec2());
        let more = at.height() - HEIGHT;

        let me = &shown.view.me;
        for (fill, share, place, name, sign) in [
            ("tube_hp", me.hp / me.max_hp, HEALTH, "stat_hp", HEALTH_SIGN),
            ("tube_mp", me.mp / me.max_mp, MANA, "stat_mp", MANA_SIGN),
        ] {
            let place = to(place.with_max_y(place.max.y + more));
            let sign = to(sign.translate(vec2(0.0, more)));
            tube(ui, fill, share, place);
            draw_at(ui, &piece(ui, name), Align2::CENTER_CENTER, sign);
        }
        map(ui, shown, to(MAP), to(WHERE), to(MAP_FRAME));
        let corner = at.min.to_vec2();
        let (zoom, zoom_asked) = super::map::controls(ui, shown, to(MAP), corner);
        let (request, change) = match shown.view.world {
            WorldKind::Town => buttons(ui, shown, BUTTONS.map(to)),
            WorldKind::Arena => {
                boss(ui, shown, to(BOSS), to(BOSS_BAR));
                (None, None)
            }
            // Of a boss and its round there is nothing to tell.
            WorldKind::Attic => (None, None),
        };
        let name = character(ui, shown, to(CHARACTER));
        let experience = experience(ui, shown, to(XP));
        let level = numbers(ui, shown, to(NUMBERS), to(LEVEL));
        let mut asked = asks_at(ui, name, What::Stats);
        for (place, what) in [(experience, What::Experience), (level, What::Level)] {
            if let Some(place) = place {
                asked = asked.or(asks_at(ui, place, what));
            }
        }

        let change = change.or(zoom);
        asked = asked.or(zoom_asked);

        let mut in_bag = None;
        let mut touched = Touched::default();
        let mut carried = false;
        if let Some(things) = shown.things {
            ui.scope_builder(UiBuilder::new().max_rect(at), |ui| {
                if shown.open.is_some() {
                    // Below the settings, all of it is only a picture.
                    ui.disable();
                }
                inventory::worn(ui, shown, things, to(WORN), &mut touched);
                inventory::backpack(ui, shown, things, to(BACKPACK), &mut touched);
                if let Some(bag) = things.bag {
                    let lowest = to(LOWEST);
                    in_bag = Some(inventory::bag(ui, shown, things, bag, lowest, &mut touched));
                }
            });
            carried = inventory::carry(ui, shown, things, at, &mut touched);
            if things.bag.is_none() {
                stats(ui, things, to(LOWEST));
                asked = asked.or(asks_at(ui, to(LOWEST), What::Stats));
            }
        }
        let message = line(ui, shown, in_bag.as_deref(), to(LINE));
        let answer = Answer {
            request,
            change,
            presses: touched.presses,
            drag: touched.drag,
        };
        // A thing on its way asks for no card.
        let pointed = touched.pointed.or(asked).filter(|_| !carried);
        (answer, pointed, message)
    });
    // The settings have the field to themselves.
    if shown.open.is_none() {
        if let Some(pointed) = pointed {
            hint::card(ui, at, shown, pointed);
        }
        if let Some(message) = message {
            hint::message(ui, at, message);
        }
    }
    answer
}

/// `what` if the player wants to know more of it at `place`. Whoever holds a button may be shooting
/// and only passes it.
pub(super) fn asks_at(ui: &Ui, place: Rect, what: What) -> Option<Pointed> {
    let held = ui.input(|input| input.pointer.any_down());
    (ui.rect_contains_pointer(place) && !held).then_some(Pointed {
        what,
        top: place.top(),
    })
}

fn map(ui: &mut Ui, shown: &Shown, window: Rect, name: Rect, frame: Rect) {
    // Up to the wood.
    let window = window.expand(1.0);
    ui.painter().rect_filled(window, 0.0, EMPTY_MAP);
    super::map::show(ui, shown, window, |ui| {
        let strip = Rect::from_x_y_ranges(window.x_range(), name.y_range());
        let shade = EMPTY_MAP.gamma_multiply(SHADE);
        ui.painter().rect_filled(strip, 0.0, shade);
        let text = place_name(shown);
        text_at(ui, name, Align2::CENTER_CENTER, &text, TITLE, bold());
    });
    ui.painter().add(map_frame(ui, frame));
}

fn place_name(shown: &Shown) -> String {
    let view = shown.view;
    match (view.world, view.phase) {
        (WorldKind::Town, _) => "Кукольный дом".to_owned(),
        (WorldKind::Attic, _) => "Чердак".to_owned(),
        (WorldKind::Arena, ArenaPhase::Empty) => "Ковёр".to_owned(),
        (
            WorldKind::Arena,
            ArenaPhase::Countdown { round, .. }
            | ArenaPhase::Fight { round, .. }
            | ArenaPhase::Loot { round, .. },
        ) => match view.lap {
            0 => format!("Ковёр, круг {round}"),
            lap => format!("Круг {round}, заход {}", lap + 1),
        },
    }
}

/// The content may not have it any more.
fn boss_name<'a>(shown: &Shown<'a>, kind: Option<&EnemyDefId>) -> &'a str {
    let def = kind.and_then(|kind| shown.bundle?.content.enemies.get(kind));
    def.map_or("Босс", |def| &def.name)
}

/// What a countdown is for stands in the place of the name. The boss is there a little sooner than the
/// news of the fight.
fn boss(ui: &Ui, shown: &Shown, name: Rect, health: Rect) {
    if let Some(boss) = shown.view.enemies.iter().find(|enemy| enemy.boss) {
        let kind = boss_name(shown, Some(&boss.kind));
        text_at(ui, name, Align2::LEFT_CENTER, kind, TEXT, bold());
        bar(ui, "bar_boss", boss.hp, health);
    } else if let Some(next) = next(shown) {
        let family = FontFamily::Proportional;
        text_at(ui, name, Align2::LEFT_CENTER, &next, ACCENT, family);
    }
}

/// Back to the list of characters, and to the settings. While these are open, there is nothing else
/// to click.
fn buttons(ui: &mut Ui, shown: &Shown, at: [Rect; 2]) -> (Option<ClientMsg>, Option<Change>) {
    let mut clicked = |at, text, enabled| {
        let button = ui.scope_builder(UiBuilder::new().max_rect(at), |ui| {
            if !enabled {
                ui.disable();
            }
            small_button(ui, at, text)
        });
        // Or the key of the volley would press it.
        button.inner.surrender_focus();
        button.inner.clicked()
    };
    let closed = shown.open.is_none();
    let request = clicked(at[0], "Персонажи", closed && !shown.view.waiting);
    let change = clicked(at[1], "Настройки", closed);
    let request = request.then_some(ClientMsg::ToMenu);
    let change = change.then_some(Change::Open);
    (request, change)
}

/// The bar of experience at `at`, full on the last level. Returns where it can be pointed at.
fn experience(ui: &Ui, shown: &Shown, at: Rect) -> Option<Rect> {
    let Character { level, xp, .. } = shown.things?.character;
    let all = xp_to_leave(*level, &shown.things?.content.rules.levels);
    let share = all.map_or(1.0, |all| (*xp as f32 / all as f32).min(1.0));
    let (skin, bundle) = (Skin::of(ui.ctx()), shown.bundle);
    let fill = bundle
        .and_then(|bundle| skin.sprite(ui.ctx(), bundle, OwnSprite::XP_BAR.name(), at.size()));
    strip(ui, fill.as_ref(), share, at);
    // It is too thin to point at.
    Some(at.expand2(vec2(0.0, 1.0)))
}

/// The name and the tea. Returns where the name is.
fn character(ui: &mut Ui, shown: &Shown, at: Rect) -> Rect {
    let from_right = Layout::right_to_left(Align::Center);
    let builder = UiBuilder::new().max_rect(at).layout(from_right);
    let tea = ui.scope_builder(builder, |ui| {
        ui.spacing_mut().item_spacing.x = TEA_GAP;
        let key = vec2(TEA_KEY, at.height());
        ui.allocate_ui_with_layout(key, from_right, |ui| key_of(ui, shown, Command::Heal));
        let font = FontId::new(TEA_FONT, bold());
        let count = format!("×{}", shown.view.me.heals);
        ui.label(RichText::new(count).font(font));
        let (skin, room) = (Skin::of(ui.ctx()), Vec2::splat(TEA_SIZE));
        let cup = shown.bundle;
        let cup = cup.and_then(|bundle| skin.sprite(ui.ctx(), bundle, TEA, room));
        if let Some(cup) = cup {
            picture(ui, &cup);
        }
    });
    let room = at.with_max_x(tea.response.rect.left() - GAP);
    let name = class_name(shown.bundle, &shown.view.me.class);
    let font = FontId::new(NAME_FONT, ornate());
    let name = fitted(ui, name, font, LEAST_NAME, room.width(), TITLE);
    galley_at(ui, room, Align2::LEFT_CENTER, name)
}

/// The last bit of health is not nothing, but mana is only worth what it can pay for.
/// Between them is the level. Returns where it can be pointed at.
fn numbers(ui: &Ui, shown: &Shown, at: Rect, level_at: Rect) -> Option<Rect> {
    let me = &shown.view.me;
    let health = format!("{}/{}", me.hp.ceil(), me.max_hp);
    let mana = format!("{}/{}", me.mp.floor(), me.max_mp);
    let [health, mana] = [
        (health, HEALTH_NUMBER, Align2::LEFT_CENTER),
        (mana, MANA_NUMBER, Align2::RIGHT_CENTER),
    ]
    .map(|(number, colour, side)| {
        let font = FontId::new(NUMBER_FONT, bold());
        let number = ui.painter().layout_no_wrap(number, font, colour);
        galley_at(ui, at, side, number)
    });
    let level = shown.things.map(|things| {
        let font = FontId::new(NUMBER_FONT, bold());
        let level = things.character.level.to_string();
        let level = ui.painter().layout_no_wrap(level, font, TEXT);
        galley_at(ui, level_at, Align2::RIGHT_CENTER, level)
    });
    if shown.auto {
        let font = FontId::new(TextStyle::Body.resolve(ui.style()).size, bold());
        let auto = ui.painter().layout_no_wrap("авто".to_owned(), font, ACCENT);
        // In the middle, unless the numbers need the room.
        let right = level.map_or(mana.left(), |level| level.left().min(mana.left()));
        let room = Rect::from_x_y_ranges(health.right()..=right, at.y_range());
        let free = (room.width() - auto.size().x - 2.0 * GAP).max(0.0) / 2.0;
        let middle = at.center().x - room.center().x;
        let room = room.translate(vec2(middle.clamp(-free, free), 0.0));
        galley_at(ui, room, Align2::CENTER_CENTER, auto);
    }
    // Not all of its place: «авто» may reach into that.
    level.map(|level| level.expand(1.0))
}

/// The sign of a bad link, and beside it what matters most, or how to get on from here. Returns a
/// message that has no room there. Below the settings, no card can tell it, so it is cut instead.
fn line<'a>(ui: &mut Ui, shown: &Shown<'a>, in_bag: Option<&str>, mut at: Rect) -> Option<&'a str> {
    let view = shown.view;
    if view.bad_link {
        let sign = piece_sized(ui, "icon_link", SIGN);
        draw_at(ui, &sign, Align2::LEFT_CENTER, at);
        at.min.x += size_of(ui, &sign).x + GAP;
    }
    // That of the hands is younger than the one of the server if both are there, and either is gone
    // sooner than the one of the settings. While these are open, they tell their own in full.
    let message = shown.hands.notice().or(view.notice.as_deref());
    let unsaved = shown.unsaved.filter(|_| shown.open.is_none());
    if let Some(message) = message.or(unsaved) {
        let text = line_of(ui, message, at.width(), ACCENT, bold());
        if text.elided && shown.open.is_none() {
            return Some(message);
        }
        galley_at(ui, at, Align2::LEFT_CENTER, text);
        return None;
    }
    let door = shown
        .map
        .and_then(|map| map.portal_at(view.me.pos, PORTAL_REACH));
    match (in_bag, door) {
        (Some(what), _) => text_at(ui, at, Align2::LEFT_CENTER, what, ACCENT, bold()),
        _ if view.bad_link => {
            let (what, family) = ("Плохая связь", FontFamily::Proportional);
            text_at(ui, at, Align2::LEFT_CENTER, what, WARNING, family);
        }
        // At any door of any world, as far from it as the server lets in.
        (None, Some(door)) => way(ui, shown, Command::Portal, way_to(door.to), at),
        (None, None) if view.world == WorldKind::Town => {
            let family = FontFamily::Proportional;
            text_at(ui, at, Align2::LEFT_CENTER, DOORS, DIM, family);
        }
        (None, None) => way(ui, shown, Command::Escape, HOME, at),
    }
    None
}

/// What to press, and where that leads.
fn way(ui: &mut Ui, shown: &Shown, command: Command, what: &str, at: Rect) {
    let builder = UiBuilder::new()
        .max_rect(at.expand2(OVER))
        .layout(Layout::left_to_right(Align::Center));
    ui.scope_builder(builder, |ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        small_key_of(ui, shown, command);
        ui.colored_label(ACCENT, what);
    });
}

/// What a countdown is for.
fn next(shown: &Shown) -> Option<String> {
    let view = shown.view;
    let seconds = view.countdown()?;
    // The round may be one that new content does not have any more.
    let content = shown.bundle.map(|bundle| &bundle.content);
    let rounds = content.map_or(&[][..], |content| &content.rules.arena.rounds);
    let what = match view.phase {
        ArenaPhase::Countdown { round, .. } => {
            let boss = usize::from(round).checked_sub(1);
            boss_name(shown, boss.and_then(|index| rounds.get(index)))
        }
        ArenaPhase::Loot { round, .. } if usize::from(round) < rounds.len() => "Следующий",
        _ => "Новый заход",
    };
    Some(format!("{what} через {seconds} с"))
}

/// As they are with everything that is worn.
fn stats(ui: &Ui, things: Things, at: Rect) {
    let Character {
        base, gear, class, ..
    } = things.character;
    let class = things.content.classes.get(class);
    let (cap, main) = (class.map(|class| class.cap), class.map(|class| class.main));
    let whole = effective_stats(base, gear, things.content);
    for (number, stat) in Stat::ALL.into_iter().enumerate() {
        let (line, column) = (number / 2, number % 2);
        let corner = at.min + vec2(STAT_COLUMNS[column], line as f32 * STAT_LINE);
        let sign = Rect::from_min_size(corner, Vec2::splat(STAT_SIGN));
        draw_at(
            ui,
            &piece(ui, picture_of(stat)),
            Align2::CENTER_CENTER,
            sign,
        );
        // No potion raises it any more.
        let full = cap.is_some_and(|cap| base.get(stat) >= cap.get(stat));
        let colour = match (full, main == Some(stat)) {
            (true, _) => GOOD,
            (false, true) => MAIN_STAT,
            (false, false) => TEXT,
        };
        let beside = sign.right_center() + vec2(STAT_GAP, 0.0);
        let font = FontId::new(STAT_FONT, bold());
        let value = whole.get(stat).to_string();
        ui.painter()
            .text(beside, Align2::LEFT_CENTER, value, font, colour);
    }
}
