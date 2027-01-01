//! The upper left corner of the field: what the player has asked for, and what has gone wrong.

use egui::{Align2, Rect, RichText, Ui};
use sim::world::WorldKind;

use super::inventory::Pointed;
use super::keys::key_of;
use super::widgets::{divider, icon, panel_at, row};
use super::{ACCENT, DIM, Shown, WARNING, bold, hint};
use crate::frames::Pace;
use crate::settings::{Command, Turning};

/// In points.
const WIDTH: f32 = 130.0;
/// Of a line with a small picture.
const LINE: f32 = 12.0;
/// Of a line with a key.
const KEY_LINE: f32 = 16.0;

/// Nothing is there if there is nothing to tell.
pub(super) fn show(ui: &Ui, field: Rect, shown: &Shown, pointed: Option<Pointed>) {
    let sections = sections(shown, pointed);
    if sections.is_empty() {
        return;
    }
    panel_at(ui, "corner", Align2::LEFT_TOP, field.min, WIDTH, |ui| {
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

/// From top to bottom.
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
    // One at a time, or the corner would be too high. That of the hands is younger than the one of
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

fn keys(ui: &mut Ui, shown: &Shown) {
    use Command::*;
    let rows: [(&[Command], &str); 12] = [
        (&[Up, Left, Down, Right], "ходить"),
        // The second one is for shooting without holding anything. A row of its own would make the
        // list too long.
        (&[Shoot, AutoFire], "стрелять, авто"),
        (&[Ability], "залп"),
        (&[Heal], "лечиться"),
        (&[Portal], "на ковёр"),
        (&[Escape], "домой"),
        (&[Menu], "к персонажам"),
        (&[TurnLeft, TurnRight], "поворот вида"),
        (&[ResetView], "вид прямо"),
        (&[Sight], "обзор"),
        (&[Debug], "отладка"),
        (&[Hints], "подсказки"),
    ];
    for (commands, what) in rows {
        // On the rug, there is no more room above the middle.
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
    row(ui, KEY_LINE, |ui| {
        key_of(ui, shown, Command::Debug);
        ui.colored_label(ACCENT, "убрать");
    });
}
