//! The upper left corner of the field: what the player has asked for.

use egui::{Align2, Rect, RichText, Ui};
use sim::world::WorldKind;

use super::keys::{HOME, THROUGH_A_DOOR, key_of};
use super::widgets::{divider, panel_at, row};
use super::{ACCENT, DIM, Shown};
use crate::frames::Pace;
use crate::settings::{Command, Turning};

/// In points.
const WIDTH: f32 = 130.0;
/// Of a line with a key.
const KEY_LINE: f32 = 16.0;

/// Nothing is there if the player has asked for nothing.
pub(super) fn show(ui: &Ui, field: Rect, shown: &Shown) {
    let first = first(shown);
    if first.is_none() && shown.pace.is_none() {
        return;
    }
    panel_at(ui, "corner", Align2::LEFT_TOP, field.min, WIDTH, |ui| {
        match first {
            Some(First::Report(text)) => report(ui, shown, text),
            Some(First::Keys) => keys(ui, shown),
            Some(First::KeyToHints) => key_to_hints(ui, shown),
            None => {}
        }
        if let Some(pace) = &shown.pace {
            if first.is_some() {
                divider(ui);
            }
            debug(ui, shown, pace);
        }
    });
}

/// There is room for only one of these above the debug numbers.
#[derive(Clone, Copy)]
enum First<'a> {
    Report(&'a str),
    Keys,
    KeyToHints,
}

fn first<'a>(shown: &Shown<'a>) -> Option<First<'a>> {
    let settings = shown.settings;
    match (shown.report, shown.view.world) {
        (Some(report), _) => Some(First::Report(report)),
        (None, WorldKind::Town) if settings.hints => Some(First::Keys),
        (None, WorldKind::Town) => Some(First::KeyToHints),
        (None, WorldKind::Arena | WorldKind::Attic) => {
            settings.hints_in_fight.then_some(First::Keys)
        }
    }
}

fn keys(ui: &mut Ui, shown: &Shown) {
    use Command::*;
    let rows: [(&[Command], &str); 14] = [
        (&[Up, Left, Down, Right], "ходить"),
        // The second one is for shooting without holding anything. A row of its own would make the
        // list too long.
        (&[Shoot, AutoFire], "стрелять, авто"),
        (&[Ability], "залп"),
        (&[Heal], "лечиться"),
        (&[Portal], THROUGH_A_DOOR),
        (&[Escape], HOME),
        (&[Menu], "к персонажам"),
        (&[Settings], "настройки"),
        (&[TurnLeft, TurnRight], "поворот вида"),
        (&[ResetView], "вид прямо"),
        (&[Sight], "обзор"),
        (&[MapCloser, MapFarther], "карта"),
        (&[Debug], "отладка"),
        (&[Hints], "подсказки"),
    ];
    for (commands, what) in rows {
        // Out of the town, there is no more room above the middle.
        if matches!(commands, [Menu | Hints | Sight | Settings | MapCloser, ..])
            && shown.view.world != WorldKind::Town
        {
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

pub(super) fn debug(ui: &mut Ui, shown: &Shown, pace: &Pace) {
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
    row(ui, KEY_LINE, |ui| {
        key_of(ui, shown, Command::Debug);
        ui.colored_label(ACCENT, "убрать");
    });
}
