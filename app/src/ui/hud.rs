//! The two columns beside the fight. Between them, there are no words while the player plays.

use egui::{Align, Align2, FontId, Layout, Rect, RichText, Ui, pos2, vec2};
use protocol::ClientMsg;
use render::Viewport;
use sim::arena::ArenaPhase;
use sim::defs::EnemyDefId;
use sim::world::WorldKind;
use winit::keyboard::KeyCode;

use super::inventory::{self, Pointed};
use super::settings::Change;
use super::skin::{Skin, TEA};
use super::widgets::{bar, button, divider, height_of, icon, key, panel_at, picture, row};
use super::{ACCENT, Answer, DIM, Shown, TEXT, WARNING, bold, class_name, hint, title};
use crate::frames::Pace;
use crate::settings::{Binding, Command, MouseKey, Turning};

/// In points. The fight begins 10 points further in.
const WIDTH: f32 = Viewport::PANEL_WIDTH;
/// Of a line with a bar or a small picture.
const LINE: f32 = 12.0;
/// Of a line with a key.
const KEY_LINE: f32 = 16.0;
/// At least so much is left for the number beside a bar, so that both bars end at the same place.
const NUMBER: f32 = 29.0;

pub(super) fn show(ui: &Ui, field: Rect, shown: &Shown) -> Answer {
    let (left, right) = (field.left_top(), field.right_top());
    let (touched, (request, change)) = panel_at(ui, "left", Align2::LEFT_TOP, left, WIDTH, |ui| {
        let asks = character(ui, shown);
        let mut touched = inventory::show(ui, shown);
        if asks {
            touched.pointed = Some(Pointed::Stats);
        }
        divider(ui);
        place(ui, shown);
        (touched, buttons(ui, shown))
    });
    let mut columns = [height_of(ui, "left"), 0.0];
    let sections = sections(shown, touched.pointed);
    if !sections.is_empty() {
        panel_at(ui, "right", Align2::RIGHT_TOP, right, WIDTH, |ui| {
            for (number, section) in sections.iter().enumerate() {
                if number > 0 {
                    divider(ui);
                }
                match section {
                    Section::Pointed(Pointed::Stats) => hint::stats(ui, shown),
                    Section::Pointed(Pointed::Thing(spot)) => hint::thing(ui, shown, *spot),
                    Section::Report(text) => report(ui, shown, text),
                    Section::Keys => keys(ui, shown),
                    Section::KeyToHints => key_to_hints(ui, shown),
                    Section::Notice(text) => notice(ui, text),
                    Section::BadLink => bad_link(ui),
                    Section::Debug(pace) => debug(ui, shown, pace),
                }
            }
        });
        columns[1] = height_of(ui, "right");
    }
    Answer {
        request,
        change,
        press: touched.press,
        columns,
    }
}

enum Section<'a> {
    Pointed(Pointed),
    Report(&'a str),
    Keys,
    KeyToHints,
    Notice(&'a str),
    BadLink,
    Debug(Pace),
}

/// What the right column has to tell, from top to bottom. Without anything there is no column.
fn sections<'a>(shown: &Shown<'a>, pointed: Option<Pointed>) -> Vec<Section<'a>> {
    let view = shown.view;
    // There is room for only one of these.
    let first = match (pointed, shown.report) {
        (Some(pointed), _) => Some(Section::Pointed(pointed)),
        (None, Some(report)) => Some(Section::Report(report)),
        (None, None) if shown.settings.hints => Some(Section::Keys),
        (None, None) if view.world == WorldKind::Town => Some(Section::KeyToHints),
        (None, None) => None,
    };
    // One at a time, or the column would be too long. That of the hands is younger than the one of
    // the server if both are there, and either is gone sooner than the one of the settings.
    let notice = shown.hands.notice().or(view.notice.as_deref());
    let rest = [
        notice.or(shown.unsaved).map(Section::Notice),
        view.bad_link.then_some(Section::BadLink),
        shown.pace.map(Section::Debug),
    ];
    first
        .into_iter()
        .chain(rest.into_iter().flatten())
        .collect()
}

/// Of the word that tells that the player shoots without holding anything.
const MARK: f32 = 7.25;

/// Whether the player points at the name or the bars to know more.
fn character(ui: &mut Ui, shown: &Shown) -> bool {
    let me = &shown.view.me;
    let begin = ui.scope(|ui| {
        let name = ui.label(title(class_name(shown.bundle, &me.class)));
        if shown.auto {
            // Not a row of its own: the column must not grow in a fight.
            let at = pos2(ui.max_rect().right(), name.rect.center().y);
            let font = FontId::new(MARK, bold());
            ui.painter()
                .text(at, Align2::RIGHT_CENTER, "авто", font, ACCENT);
        }
        // The last bit of health is not nothing, but mana is only worth what it can pay for.
        let hp = format!("{}/{}", me.hp.ceil(), me.max_hp);
        level(ui, "bar_hp", me.hp / me.max_hp, hp);
        let mp = format!("{}/{}", me.mp.floor(), me.max_mp);
        level(ui, "bar_mp", me.mp / me.max_mp, mp);
    });
    row(ui, KEY_LINE, |ui| {
        let skin = Skin::of(ui.ctx());
        let room = vec2(KEY_LINE, KEY_LINE);
        let tea = shown
            .bundle
            .and_then(|b| skin.sprite(ui.ctx(), b, TEA, room));
        if let Some(tea) = tea {
            picture(ui, &tea);
        }
        ui.label(format!("Чай × {}", me.heals));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            key_of(ui, shown, Command::Heal);
        });
    });
    shown.open.is_none() && begin.response.contains_pointer()
}

/// How much of something is left, as a bar and as a number.
fn level(ui: &mut Ui, fill: &str, share: f32, number: String) {
    let font = FontId::new(7.25, bold());
    let number = ui.painter().layout_no_wrap(number, font, TEXT);
    row(ui, LINE, |ui| {
        let room = number.size().x.max(NUMBER);
        let width = ui.available_width() - room - ui.spacing().item_spacing.x;
        bar(ui, fill, share, width);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(number));
    });
}

/// Where the player is and how to get on from there.
fn place(ui: &mut Ui, shown: &Shown) {
    let door = shown
        .map
        .and_then(|map| map.portal_at(shown.view.me.pos, 0.0));
    let onward = door.map(|door| match door.to {
        WorldKind::Town => "вернуться домой",
        WorldKind::Arena => "выйти на ковёр",
        WorldKind::Attic => "подняться на чердак",
    });
    match shown.view.world {
        WorldKind::Town => {
            headline(ui, "icon_home", "Кукольный дом");
            if let Some(onward) = onward {
                way(ui, shown, Command::Portal, onward);
            } else {
                let key = name_of(shown, Command::Portal);
                let hint = format!("Чтобы войти в дверцу, подойдите к ней и нажмите {key}");
                ui.colored_label(DIM, hint);
            }
        }
        WorldKind::Arena => {
            fight(ui, shown);
            way(ui, shown, Command::Escape, "вернуться домой");
        }
        WorldKind::Attic => {
            headline(ui, "icon_home", "Чердак");
            match onward {
                Some(onward) => way(ui, shown, Command::Portal, onward),
                None => way(ui, shown, Command::Escape, "вернуться домой"),
            }
        }
    }
}

/// Which round it is, who the enemy is and what comes next.
fn fight(ui: &mut Ui, shown: &Shown) {
    let view = shown.view;
    let (ArenaPhase::Countdown { round, .. }
    | ArenaPhase::Fight { round, .. }
    | ArenaPhase::Loot { round, .. }) = view.phase
    else {
        headline(ui, "icon_rug", "Ковёр");
        return;
    };
    let lap = view.lap + 1;
    headline(ui, "icon_rug", &format!("Круг {round}, заход {lap}"));
    let content = shown.bundle.map(|bundle| &bundle.content);
    let name = |kind: &EnemyDefId| {
        let def = content.and_then(|content| content.enemies.get(kind));
        def.map_or("Босс", |def| &def.name)
    };
    if let Some(boss) = view.enemies.iter().find(|enemy| enemy.boss) {
        ui.label(name(&boss.kind));
        // The last bit of health is not nothing.
        let left = format!("{}%", (boss.hp * 100.0).ceil());
        level(ui, "bar_boss", boss.hp, left);
        return;
    }
    let Some(seconds) = view.countdown() else {
        return;
    };
    // The round may be one that new content does not have any more.
    let rounds = content.map_or(&[][..], |content| &content.rules.arena.rounds);
    let (what, next) = match view.phase {
        ArenaPhase::Countdown { .. } => {
            let boss = usize::from(round).checked_sub(1);
            let boss = boss.and_then(|index| rounds.get(index));
            (boss.map_or("Босс", name), "Появится")
        }
        _ if usize::from(round) < rounds.len() => ("Круг пройден", "Следующий"),
        _ => ("Круг пройден", "Новый заход"),
    };
    ui.label(what);
    ui.colored_label(ACCENT, format!("{next} через {seconds} с"));
}

/// Back to the list of characters, and to the settings. While these are open, there is nothing else
/// to click.
fn buttons(ui: &mut Ui, shown: &Shown) -> (Option<ClientMsg>, Option<Change>) {
    if shown.view.world != WorldKind::Town {
        return (None, None);
    }
    let mut clicked = |text, enabled| {
        ui.add_space(1.0);
        let button = |ui: &mut Ui| button(ui, text);
        let button = |ui: &mut Ui| ui.add_enabled_ui(enabled, button).inner;
        let button = ui.vertical_centered(button).inner;
        // Or the key of the volley would press it.
        button.surrender_focus();
        button.clicked()
    };
    let closed = shown.open.is_none();
    let request = clicked("К персонажам", closed && !shown.view.waiting);
    let change = clicked("Настройки", closed);
    let request = request.then_some(ClientMsg::ToMenu);
    let change = change.then_some(Change::Open);
    (request, change)
}

fn headline(ui: &mut Ui, name: &str, text: &str) {
    row(ui, LINE, |ui| {
        icon(ui, name);
        ui.label(RichText::new(text).family(bold()));
    });
}

fn way(ui: &mut Ui, shown: &Shown, command: Command, text: &str) {
    row(ui, KEY_LINE, |ui| {
        key_of(ui, shown, command);
        ui.colored_label(ACCENT, text);
    });
}

fn keys(ui: &mut Ui, shown: &Shown) {
    use Command::*;
    let rows: [(&[Command], &str); 12] = [
        (&[Up, Left, Down, Right], "ходить"),
        // The second one is for shooting without holding anything. A row of its own would make the
        // column too long.
        (&[Shoot, AutoFire], "стрелять, авто"),
        (&[Ability], "залп"),
        (&[Heal], "лечиться"),
        (&[Portal], "в дверцу"),
        (&[Escape], "домой"),
        (&[Menu], "к персонажам"),
        (&[TurnLeft, TurnRight], "поворот вида"),
        (&[ResetView], "вид прямо"),
        (&[Sight], "обзор"),
        (&[Debug], "отладка"),
        (&[Hints], "подсказки"),
    ];
    for (commands, what) in rows {
        // Out of the town, there is no more room above the middle.
        if matches!(commands, [Menu | Hints | Sight]) && shown.view.world != WorldKind::Town {
            continue;
        }
        let turns = matches!(commands, [TurnLeft, ..] | [ResetView]);
        if turns && shown.settings.turning == Turning::Off {
            continue;
        }
        row(ui, KEY_LINE, |ui| {
            for command in commands {
                key_of(ui, shown, *command);
            }
            ui.label(what);
        });
    }
}

/// All that is left of the list when it is hidden.
fn key_to_hints(ui: &mut Ui, shown: &Shown) {
    row(ui, KEY_LINE, |ui| {
        key_of(ui, shown, Command::Hints);
        ui.label("подсказки");
    });
}

fn notice(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).family(bold()).color(ACCENT));
}

fn bad_link(ui: &mut Ui) {
    row(ui, LINE, |ui| {
        icon(ui, "icon_link");
        ui.colored_label(WARNING, "Плохая связь");
    });
}

fn debug(ui: &mut Ui, shown: &Shown, pace: &Pace) {
    let view = shown.view;
    ui.spacing_mut().item_spacing.y = 0.0;
    for line in [
        format!("Кадров в секунду: {:.0}", pace.per_second),
        format!("Кадр: {:.1} мс, худший {:.1}", pace.mean, pace.worst),
        format!("Задержка: {:.0} мс", view.rtt_ms),
        format!("Запас нажатий: {}", view.slack),
        format!("Пуль: {}", view.bullets.len()),
    ] {
        ui.label(RichText::new(line).small().color(DIM));
    }
}

fn report(ui: &mut Ui, shown: &Shown, report: &str) {
    ui.label(RichText::new(report).small());
    way(ui, shown, Command::Debug, "убрать");
}

/// What to press for `command`, as a picture.
pub(super) fn key_of(ui: &mut Ui, shown: &Shown, command: Command) {
    match shown.settings.keys.get(&command) {
        Some(Binding::Mouse(MouseKey::Left)) => icon(ui, "mouse_left"),
        _ => key(ui, &name_of(shown, command)),
    }
}

pub(super) fn name_of(shown: &Shown, command: Command) -> String {
    let binding = shown.settings.keys.get(&command);
    binding.map_or("–".to_owned(), |binding| name(*binding))
}

/// As it is written on the key, but short enough for its picture.
fn name(binding: Binding) -> String {
    use KeyCode::*;
    let key = match binding {
        Binding::Key(key) => key,
        Binding::Mouse(button) => {
            let name = match button {
                MouseKey::Left => "ЛКМ",
                MouseKey::Right => "ПКМ",
                MouseKey::Middle => "СКМ",
                MouseKey::Back => "Мышь 4",
                MouseKey::Forward => "Мышь 5",
            };
            return name.to_owned();
        }
    };
    let name = match key {
        Space => "Пробел",
        Enter => "Ввод",
        Escape => "Esc",
        ArrowUp => "↑",
        ArrowLeft => "←",
        ArrowDown => "↓",
        ArrowRight => "→",
        ShiftLeft => "Л. Shift",
        ShiftRight => "П. Shift",
        ControlLeft => "Л. Ctrl",
        ControlRight => "П. Ctrl",
        AltLeft => "Л. Alt",
        AltRight => "П. Alt",
        Backquote => "`",
        Backslash => "\\",
        BracketLeft => "[",
        BracketRight => "]",
        Comma => ",",
        Equal => "=",
        Minus => "-",
        Period => ".",
        Quote => "'",
        Semicolon => ";",
        Slash => "/",
        Delete => "Del",
        Insert => "Ins",
        // As on a Mac, where there is one.
        IntlBackslash => "§",
        PageDown => "PgDn",
        PageUp => "PgUp",
        NumpadAdd => "Num +",
        NumpadDecimal => "Num .",
        NumpadDivide => "Num /",
        NumpadEnter => "Num Ввод",
        NumpadEqual => "Num =",
        NumpadMultiply => "Num *",
        NumpadSubtract => "Num -",
        _ => {
            let name = format!("{key:?}");
            if let Some(digit) = name.strip_prefix("Numpad")
                && digit.len() == 1
            {
                return format!("Num {digit}");
            }
            let short = ["Key", "Digit"]
                .iter()
                .find_map(|prefix| name.strip_prefix(prefix));
            return short.unwrap_or(&name).to_owned();
        }
    };
    name.to_owned()
}
