//! The developer panel: asks the server for what a player has to fight for. It is a tool, so it is
//! made of the plain widgets of egui. A game for players is built without it.

use egui::{Align2, Button, ComboBox, LayerId, Order, Rect, Response, RichText, TextEdit, Ui};
use render::Viewport;
use sim::defs::{Content, EnemyDefId, ItemDefId};
use sim::world::{DevCommand, Switches};
use winit::keyboard::KeyCode;

use super::widgets::{divider, height_of, panel_at};
use super::{ACCENT, DIM, Shown, WARNING, bold};

/// Opens and closes it. It is no command of the settings, or it would be in the file of the player.
pub(crate) const KEY: KeyCode = KeyCode::F1;

const NAME: &str = "dev";
/// Of a line with a button, in points.
const LINE: f32 = 13.0;
/// Of the whole health, in percent.
const STEPS: [u8; 4] = [100, 50, 25, 1];

#[derive(Default)]
pub(crate) struct Panel {
    pub open: bool,
    /// The next click on the floor is where the player goes.
    pub placing: bool,
    /// What is chosen. The content may not have it any more.
    boss: Option<EnemyDefId>,
    phase: usize,
    item: Option<ItemDefId>,
    /// As it is typed.
    xp: String,
}

/// Over the right column, which is as high as `beneath`. Returns what the developer asks for, and how
/// high the column is now.
pub(crate) fn show(
    ui: &Ui,
    field: Rect,
    shown: &Shown,
    switches: Switches,
    panel: &mut Panel,
    beneath: f32,
) -> (Option<DevCommand>, f32) {
    let (corner, width) = (field.right_top(), Viewport::PANEL_WIDTH);
    let command = panel_at(ui, NAME, Align2::RIGHT_TOP, corner, width, |ui| {
        let top = ui.cursor().top();
        // All of it has to fit into the column.
        let spacing = ui.spacing_mut();
        (spacing.button_padding.x, spacing.interact_size.y) = (2.0, LINE);
        ui.label(RichText::new("Панель разработчика").family(bold()));
        let content = shown.bundle.map(|bundle| &bundle.content);
        let asked = [
            content.and_then(|content| fight(ui, content, panel)),
            health(ui, "Моё здоровье", DevCommand::OwnHealth),
            health(ui, "Здоровье босса", DevCommand::BossHealth),
            switch(ui, switches),
            content.and_then(|content| thing(ui, content, panel)),
            experience(ui, panel),
            way(ui, shown, panel),
        ];
        if panel.placing {
            ui.colored_label(ACCENT, "Щёлкните по полу, куда перенестись");
        } else if let Some(notice) = shown.hands.notice().or(shown.view.notice.as_deref()) {
            // The right column has it too, but nobody can see it there now.
            ui.colored_label(WARNING, notice);
        }
        ui.add_space((beneath - (ui.cursor().top() - top)).max(0.0));
        asked.into_iter().flatten().next()
    });
    let layer = LayerId::new(Order::Middle, egui::Id::unique(NAME));
    ui.ctx().move_to_top(layer);
    (command, height_of(ui, NAME))
}

fn fight(ui: &mut Ui, content: &Content, panel: &mut Panel) -> Option<DevCommand> {
    // In the order in which they come in a game, and then those whom they summon.
    let rounds = &content.rules.arena.rounds;
    let others = content.enemies.keys().filter(|id| !rounds.contains(id));
    let bosses = rounds.iter().chain(others);
    let bosses = || {
        bosses
            .clone()
            .filter_map(|id| content.enemies.get_key_value(id))
    };
    let chosen = panel.boss.as_ref();
    let chosen = chosen.and_then(|id| content.enemies.get_key_value(id));
    let (boss, def) = chosen.or_else(|| bosses().next())?;
    divider(ui);
    choose(ui, "boss", &def.name, |ui| {
        for (id, def) in bosses() {
            if clicked(ui.selectable_label(id == boss, &def.name)) {
                (panel.boss, panel.phase) = (Some(id.clone()), 0);
            }
        }
    });
    let last = def.phases.len().saturating_sub(1);
    ui.horizontal(|ui| {
        ui.label("Фаза");
        for phase in 0..=last {
            let name = Button::new((phase + 1).to_string());
            if clicked(ui.add(name.selected(phase == panel.phase))) {
                panel.phase = phase;
            }
        }
    });
    let phase = panel.phase.min(last) as u8;
    let boss = boss.clone();
    clicked(ui.button("Начать")).then_some(DevCommand::Fight { boss, phase })
}

fn health(ui: &mut Ui, whose: &str, command: fn(u8) -> DevCommand) -> Option<DevCommand> {
    divider(ui);
    ui.label(whose);
    let step = ui.horizontal(|ui| {
        let steps = STEPS.map(|step| clicked(ui.button(format!("{step}%"))).then_some(step));
        steps.into_iter().flatten().next()
    });
    step.inner.map(command)
}

fn switch(ui: &mut Ui, switches: Switches) -> Option<DevCommand> {
    divider(ui);
    let mut wanted = switches;
    for (on, name) in [
        (&mut wanted.safe, "Меня не ранят"),
        (&mut wanted.still, "Заморозить врага"),
    ] {
        ui.checkbox(on, name).surrender_focus();
    }
    (wanted != switches).then_some(DevCommand::Switches(wanted))
}

fn thing(ui: &mut Ui, content: &Content, panel: &mut Panel) -> Option<DevCommand> {
    let items = &content.items;
    let chosen = panel.item.as_ref().and_then(|id| items.get_key_value(id));
    let (item, def) = chosen.or_else(|| items.first_key_value())?;
    divider(ui);
    choose(ui, "item", &def.name, |ui| {
        for (id, def) in items {
            if clicked(ui.selectable_label(id == item, &def.name)) {
                panel.item = Some(id.clone());
            }
        }
    });
    let take = clicked(ui.button("Взять"));
    ui.colored_label(DIM, "Вещи остаются у персонажа");
    take.then(|| DevCommand::Give(item.clone()))
}

/// Without a line above it: one more, and the panel would not fit into the column.
fn experience(ui: &mut Ui, panel: &mut Panel) -> Option<DevCommand> {
    let give = ui.horizontal(|ui| {
        let field = TextEdit::singleline(&mut panel.xp).hint_text("Сколько");
        ui.add(field.desired_width(48.0));
        clicked(ui.button("Дать опыт"))
    });
    let xp = panel.xp.trim().parse().ok().filter(|_| give.inner);
    xp.map(DevCommand::Xp)
}

fn way(ui: &mut Ui, shown: &Shown, panel: &mut Panel) -> Option<DevCommand> {
    divider(ui);
    ui.label("Перенестись");
    let portal = shown.map.and_then(|map| map.portal);
    let goes = ui.horizontal(|ui| {
        let by_click = Button::new("По щелчку").selected(panel.placing);
        if clicked(ui.add(by_click)) {
            panel.placing = !panel.placing;
        }
        clicked(ui.add_enabled(portal.is_some(), Button::new("К порталу")))
    });
    let (place, _) = portal.filter(|_| goes.inner)?;
    Some(DevCommand::Move(place))
}

fn choose(ui: &mut Ui, id: &str, chosen: &str, list: impl FnOnce(&mut Ui)) {
    let list_box = ComboBox::from_id_salt(id).selected_text(chosen).truncate();
    let list_box = list_box.width(ui.available_width());
    list_box.show_ui(ui, list).response.surrender_focus();
}

/// The focus would stay, and then the key of the volley would press it again.
fn clicked(button: Response) -> bool {
    button.surrender_focus();
    button.clicked()
}
