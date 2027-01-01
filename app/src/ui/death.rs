//! What is left of a character.

use egui::{Align2, Rect, Sense, Ui};
use protocol::{ClientMsg, DeathReport};

use super::inventory::{SLOT_GAP, SLOTS};
use super::widgets::{SLOT_SIZE, background, button, panel_at, row, slot};
use super::{DIM, MENU_WIDTH, Shown, item_name, title};

pub(super) fn show(
    ui: &Ui,
    screen: Rect,
    report: &DeathReport,
    shown: &Shown,
) -> Option<ClientMsg> {
    background(ui, "bg_death");
    let middle = screen.center();
    let back = panel_at(
        ui,
        "dead",
        Align2::CENTER_CENTER,
        middle,
        MENU_WIDTH,
        |ui| {
            ui.vertical_centered(|ui| {
                ui.label(title("Персонаж погиб"));
                ui.label(format!("Кто победил: {}", report.killer));
                ui.label(format!("Ур. {}", report.level));
                ui.label(format!("Пройдено кругов: {}", report.rounds));
                ui.add_space(6.0);
                gear(ui, report, shown);
                ui.add_space(6.0);
                let back = |ui: &mut Ui| button(ui, "К персонажам");
                ui.add_enabled_ui(!shown.view.waiting, back).inner.clicked()
            })
        },
    );
    back.inner.then_some(ClientMsg::ToMenu)
}

fn gear(ui: &mut Ui, report: &DeathReport, shown: &Shown) {
    let worn: Vec<&str> = report
        .gear
        .iter()
        .flatten()
        .map(|item| item_name(item, shown.bundle))
        .collect();
    let nothing = worn.is_empty();
    ui.colored_label(
        DIM,
        if nothing {
            "Ничего не надето:"
        } else {
            "Было надето:"
        },
    );
    let width = SLOTS.len() as f32 * (SLOT_SIZE + SLOT_GAP) - SLOT_GAP;
    row(ui, SLOT_SIZE, |ui| {
        ui.spacing_mut().item_spacing.x = SLOT_GAP;
        ui.add_space((ui.available_width() - width) / 2.0);
        for (kind, item) in SLOTS.into_iter().zip(&report.gear) {
            slot(ui, Some(kind), item.as_ref(), shown.bundle, Sense::hover());
        }
    });
    if !nothing {
        ui.label(worn.join(", "));
    }
}
