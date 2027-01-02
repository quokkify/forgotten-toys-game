//! The screens before the world.

use client::Screen;
use egui::text::LayoutJob;
use egui::{
    Align, Align2, Event, FontId, Id, Key, Layout, Rect, TextFormat, TextStyle, Ui, pos2, vec2,
};
use protocol::{ClientMsg, MAX_CHARACTERS};
use sim::character::CharacterSummary;

use super::settings::Change;
use super::skin::Skin;
use super::widgets::{background, button, button_with_id, card, draw_at, panel_at, picture};
use super::widgets::{height_of, piece, size_of};
use super::{Answer, MENU_WIDTH, Shown, TEXT, TITLE, WARNING, class_name, ornate, title};

const PANEL: &str = "menu";
/// Between the board with the name of the game and the panel.
const GAP: f32 = 5.0;
const FIGURE: f32 = 32.0;
const FIGURE_GAP: f32 = 7.0;
/// Of the name on a card.
const NAME_FONT: f32 = 11.5;
const HOW_TO_START: &str = match cfg!(target_arch = "wasm32") {
    true => "Запустить его можно командой ./play web",
    false => "Запустить его можно командой ./play",
};
const HOW_TO_UPDATE: &str = match cfg!(target_arch = "wasm32") {
    true => "Обновите страницу. Если не поможет: ./play stop, а потом снова ./play web",
    false => "Закройте игру, выполните ./play stop, а потом снова ./play",
};
const BOARD_FONT: f32 = 16.0;
/// How far down the board the text is. The arch is higher than the ends of the text.
const BOARD_MIDDLE: f32 = 0.58;

pub(super) fn show(ui: &Ui, screen: Rect, shown: &Shown) -> Answer {
    let back = match shown.view.screen {
        Screen::Characters(_) | Screen::WrongVersion => "bg_menu",
        _ => "bg_offline",
    };
    background(ui, back);
    let mut middle = screen.center();
    if let Screen::Characters(_) = shown.view.screen {
        middle.y += board(ui, screen);
    }
    panel_at(ui, PANEL, Align2::CENTER_CENTER, middle, MENU_WIDTH, |ui| {
        ui.vertical_centered(|ui| content(ui, shown)).inner
    })
}

/// The name of the game above the panel, if there is room for it. Returns how far the panel has to
/// go down for that.
fn board(ui: &Ui, screen: Rect) -> f32 {
    let board = piece(ui, "title_board");
    let size = size_of(ui, &board);
    let all = size.y + GAP + height_of(ui, PANEL);
    if all > screen.height() {
        return 0.0;
    }
    let top = screen.center().y - all / 2.0;
    let place = Rect::from_center_size(pos2(screen.center().x, top + size.y / 2.0), size);
    draw_at(ui, &board, Align2::CENTER_CENTER, place);
    let middle = pos2(place.center().x, place.top() + size.y * BOARD_MIDDLE);
    let font = FontId::new(BOARD_FONT, ornate());
    let name = "Забытые игрушки";
    ui.painter()
        .text(middle, Align2::CENTER_CENTER, name, font, TITLE);
    (size.y + GAP) / 2.0
}

fn content(ui: &mut Ui, shown: &Shown) -> Answer {
    let mut answer = Answer::default();
    match &shown.view.screen {
        Screen::Characters(list) => answer = characters(ui, list, shown),
        Screen::ServerDown => {
            ui.label(title("Сервер остановлен"));
            ui.label("Игра подключится сама, как только он снова заработает.");
            ui.label(HOW_TO_START);
        }
        Screen::WrongVersion => {
            ui.label(title("Версии не совпали"));
            ui.label("Игра и сервер собраны из разных версий.");
            ui.label(HOW_TO_UPDATE);
        }
        Screen::Loading { percent, .. } => {
            ui.label(title(format!("Загрузка: {percent} %")));
        }
        _ => {
            ui.label(title("Подключение…"));
        }
    }
    let troubles = [shown.view.notice.as_deref(), shown.trouble, shown.unsaved];
    for trouble in troubles.into_iter().flatten() {
        ui.add_space(3.0);
        ui.colored_label(WARNING, trouble);
    }
    answer
}

/// The figure, the name and how far the character has got.
fn tell_of(ui: &mut Ui, character: &CharacterSummary, shown: &Shown) {
    let figure = shown.bundle.and_then(|bundle| {
        let class = bundle.content.classes.get(&character.class)?;
        Skin::of(ui.ctx()).sprite(ui.ctx(), bundle, &class.sprite, vec2(FIGURE, FIGURE))
    });
    if let Some(figure) = figure {
        picture(ui, &figure);
        ui.add_space(FIGURE_GAP - ui.spacing().item_spacing.x);
    }
    let name = class_name(shown.bundle, &character.class);
    let font = FontId::new(NAME_FONT, ornate());
    let mut text = LayoutJob::single_section(name.to_owned(), TextFormat::simple(font, TITLE));
    let body = TextStyle::Body.resolve(ui.style());
    let level = format!("  Ур. {}", character.level);
    text.append(&level, 0.0, TextFormat::simple(body.clone(), TEXT));
    if character.rounds_cleared > 0 {
        let rounds = format!("\nПройдено кругов: {}", character.rounds_cleared);
        text.append(&rounds, 0.0, TextFormat::simple(body, TEXT));
    }
    ui.label(text);
}

/// Of a key that presses the button with the focus.
fn is_repeat(event: &Event) -> bool {
    matches!(
        event,
        Event::Key {
            key: Key::Enter | Key::Space,
            repeat: true,
            ..
        }
    )
}

fn characters(ui: &mut Ui, list: &[CharacterSummary], shown: &Shown) -> Answer {
    // Enter and Space press the button with the focus, and that is the first one until the player
    // picks another.
    let focused = ui.memory(|memory| memory.focused());
    let mut first = focused.is_none();
    let waiting = shown.view.waiting;
    let mut choice = |ui: &mut Ui, id: Id, text: &str| {
        let button = |ui: &mut Ui| button_with_id(ui, id, text);
        let button = ui.add_enabled_ui(!waiting, button).inner;
        if std::mem::take(&mut first) {
            button.request_focus();
        }
        button
    };
    // A key that is held was pressed for something that was there before.
    let held = ui.input(|input| input.events.iter().any(is_repeat));
    let mut request = None;
    ui.label(title("Персонажи"));
    for character in list {
        let id = ui.make_persistent_id(("play", character.id));
        let selected = ui.memory(|memory| memory.has_focus(id));
        card(ui, selected, |ui| {
            tell_of(ui, character, shown);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if choice(ui, id, "Играть").clicked() && !held {
                    request = Some(ClientMsg::Play { id: character.id });
                }
            });
        });
    }
    if list.is_empty() {
        ui.label("Пока никого нет.");
    }
    if (list.len() as u32) < MAX_CHARACTERS
        && let Some(bundle) = shown.bundle
    {
        ui.add_space(3.0);
        // Nobody can be deleted, so neither quick clicks nor a key that is held must make several.
        // From the third click on, each of them counts as a triple one.
        for (class, def) in &bundle.content.classes {
            // It is another button for every length of the list. So it does not keep the focus when
            // there is a new character, who gets it instead.
            let id = ui.make_persistent_id(("new", class, list.len()));
            let new = choice(ui, id, &format!("Новый {}", def.name));
            let quick = new.double_clicked() || new.triple_clicked();
            if new.clicked() && !quick && !held {
                let class = class.clone();
                request = Some(ClientMsg::Create { class });
            }
        }
    }
    ui.add_space(3.0);
    let settings = button(ui, "Настройки").clicked();
    if let Some(id) = focused.filter(|_| waiting) {
        // egui takes it from a button that cannot be pressed. With Tab, another one may have it now.
        ui.memory_mut(|memory| {
            if memory.focused().is_none() {
                memory.request_focus(id);
            }
        });
    }
    Answer {
        request,
        change: settings.then_some(Change::Open),
        ..Answer::default()
    }
}
