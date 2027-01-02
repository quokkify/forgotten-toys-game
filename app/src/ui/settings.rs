//! Where the player chooses the keys, the hints, the bars under the figure, how far to see, how the view
//! turns, what the map does and how loud it all is.

use client::{Screen, Sight, ViewState};
use egui::emath::GuiRounding;
use egui::{
    Align, Align2, Color32, Layout, PointerButton, Rect, Response, Sense, Ui, UiBuilder, vec2,
};
use render::Bars;
use sim::world::WorldKind;

use super::keys::name_of;
use super::widgets::{button, choice, divider, key, panel_at, row};
use super::{ACCENT, DIM, Shown, WARNING, title};
use crate::settings::{Binding, Command, LOUDEST, MapView, MapZoom, MouseKey, Turning, Volume};

/// The settings while they are open.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Open {
    /// They close when the player is not there any more.
    pub place: Place,
    pub page: Page,
    pub choosing: Option<Choosing>,
}

/// Where they can be opened. In a fight they cover bullets, so only a key does it there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Place {
    List,
    Town,
    /// On the rug or in the attic.
    Field,
}

/// What does not fit on one panel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Page {
    Keys,
    View,
    Sound,
}

/// The next key that is pressed is for this command.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Choosing {
    pub command: Command,
    /// The last one could not be taken.
    pub refused: bool,
}

/// What the player has done with the mouse.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Change {
    Open,
    Close,
    Page(Page),
    Choose(Command),
    /// The choice of a key, and nothing else.
    Cancel,
    Bind(Command, Binding),
    ResetKeys,
    /// The list of the keys in the town.
    Hints(bool),
    /// The same on the rug.
    HintsInFight(bool),
    Bars(Bars),
    Sight(Sight),
    Turning(Turning),
    Map(MapView),
    MapZoom(MapZoom),
    Volume(Volume),
}

impl Place {
    pub fn of(view: &ViewState) -> Option<Self> {
        match (&view.screen, view.world) {
            (Screen::Characters(_), _) => Some(Self::List),
            (Screen::World, WorldKind::Town) => Some(Self::Town),
            (Screen::World, WorldKind::Arena | WorldKind::Attic) => Some(Self::Field),
            _ => None,
        }
    }
}

/// In points. It fits into the field of the town, beside the panel.
pub(super) const WIDTH: f32 = 372.0;
/// Of a command.
const LINE: f32 = 16.0;
/// Of a line with buttons.
const BUTTONS: f32 = 20.0;
/// Of what changes from page to page. All take as much as the longest one, so the buttons above and
/// below stay where they are.
const PAGE: f32 = 216.0;
/// Between the two columns of commands.
const GAP: f32 = 10.0;
/// Between two things to choose about the view.
const BETWEEN: f32 = 8.0;
/// Within the line of a command, on both sides.
const MARGIN: f32 = 5.0;
/// Behind the command under the mouse, and behind the one that waits for a key.
const HOVER: Color32 = Color32::from_rgba_premultiplied(0x18, 0x14, 0x0d, 0x20);
const WAITING: Color32 = Color32::from_rgba_premultiplied(0x4e, 0x3e, 0x24, 0x60);
const LEFT_BUTTON: Binding = Binding::Mouse(MouseKey::Left);

/// The two columns: what the figure does, and all the rest.
const COMMANDS: [&[(Command, &str)]; 2] = [
    &[
        (Command::Up, "Вверх"),
        (Command::Down, "Вниз"),
        (Command::Left, "Влево"),
        (Command::Right, "Вправо"),
        (Command::Shoot, "Стрелять"),
        (Command::AutoFire, "Авто-атака"),
        (Command::Ability, "Залп"),
        (Command::Heal, "Лечиться"),
        (Command::MapCloser, "Карта ближе"),
    ],
    &[
        (Command::Portal, "Войти в дверцу"),
        (Command::Escape, "Домой"),
        (Command::TurnLeft, "Повернуть вид влево"),
        (Command::TurnRight, "Повернуть вид вправо"),
        (Command::ResetView, "Вид прямо"),
        (Command::Sight, "Обзор"),
        (Command::Hints, "Подсказки"),
        (Command::Debug, "Отладка"),
        (Command::MapFarther, "Карта дальше"),
        (Command::Settings, "Настройки"),
    ],
];

/// In the middle of `area`.
pub(super) fn show(ui: &Ui, area: Rect, shown: &Shown, open: &Open) -> Option<Change> {
    let (side, middle) = (Align2::CENTER_CENTER, area.center());
    let change = panel_at(ui, "settings", side, middle, WIDTH, |ui| {
        content(ui, shown, open)
    });
    let clicked = ui.input(|input| input.pointer.button_clicked(PointerButton::Primary));
    change.or((clicked && open.choosing.is_some()).then_some(Change::Cancel))
}

fn content(ui: &mut Ui, shown: &Shown, open: &Open) -> Option<Change> {
    let mut change = None;
    row(ui, BUTTONS, |ui| {
        ui.label(title("Настройки"));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let pages = [
                ("Звук", Page::Sound),
                ("Вид", Page::View),
                ("Кнопки", Page::Keys),
            ];
            for (text, page) in pages {
                if clicked(choice(ui, text, open.page == page)) {
                    change = Some(Change::Page(page));
                }
            }
        });
    });
    divider(ui);
    let page = ui.scope(|ui| {
        ui.set_min_height(PAGE);
        match open.page {
            Page::Keys => keys(ui, shown, open),
            Page::View => view(ui, shown),
            Page::Sound => sound(ui, shown.settings.volume),
        }
    });
    change = change.or(page.inner);
    if let Some(unsaved) = shown.unsaved {
        ui.vertical_centered(|ui| ui.colored_label(WARNING, unsaved));
    }
    divider(ui);
    let done = ui.vertical_centered(|ui| button(ui, "Готово")).inner;
    if clicked(done) {
        change = Some(Change::Close);
    }
    change
}

fn keys(ui: &mut Ui, shown: &Shown, open: &Open) -> Option<Change> {
    let mut change = None;
    ui.vertical_centered(|ui| {
        let (colour, help) = match open.choosing {
            None => (DIM, "Чтобы сменить клавишу, щёлкните по строке"),
            Some(Choosing { refused: false, .. }) => {
                (ACCENT, "Нажмите клавишу или кнопку мыши. Esc – отмена")
            }
            Some(_) => {
                let help = "Эта клавиша не подходит, нажмите другую. Esc – отмена";
                (WARNING, help)
            }
        };
        ui.colored_label(colour, help);
    });
    for number in 0..COMMANDS.map(<[_]>::len).into_iter().fold(0, usize::max) {
        let (_, rect) = ui.allocate_space(vec2(ui.available_width(), LINE));
        let width = (rect.width() - GAP) / 2.0;
        let sides = [
            rect.with_max_x(rect.left() + width),
            rect.with_min_x(rect.right() - width),
        ];
        for (column, rect) in COMMANDS.into_iter().zip(sides) {
            let Some(&(command, what)) = column.get(number) else {
                continue;
            };
            let choosing = open.choosing.filter(|choosing| choosing.command == command);
            change = change.or(command_at(ui, rect, shown, command, what, choosing));
        }
    }
    row(ui, BUTTONS, |ui| {
        key(ui, &name_of(shown, Command::Menu));
        // In the file, it may have one that another command can take.
        let menu = shown.settings.keys.get(&Command::Menu);
        let what = match menu.is_some_and(|key| key.is_reserved()) {
            true => "к персонажам, не меняется",
            false => "к персонажам",
        };
        ui.colored_label(DIM, what);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if clicked(button(ui, "Вернуть обычные")) {
                change = Some(Change::ResetKeys);
            }
        });
    });
    change
}

fn view(ui: &mut Ui, shown: &Shown) -> Option<Change> {
    let settings = shown.settings;
    let hints = [("Показать", true), ("Скрыть", false)];
    let bars = [
        ("Здоровье и мана", Bars::HealthAndMana),
        ("Только здоровье", Bars::Health),
        ("Не показывать", Bars::Hidden),
    ];
    let sights = [
        ("Дальше вперёд", Sight::Ahead),
        ("По центру", Sight::Centered),
    ];
    let turnings = [
        ("Шагами", Turning::Steps),
        ("Плавно", Turning::Smooth),
        ("Не вращать", Turning::Off),
    ];
    let maps = [
        ("Вращается", MapView::Turns),
        ("Стоит", MapView::Still),
        ("Скрыть", MapView::Hidden),
    ];
    let hints = one_of(ui, "Список клавиш", hints, settings.hints);
    let bars = one_of(ui, "Полоски под своей фигуркой", bars, settings.bars);
    let sight = one_of(ui, "Обзор", sights, settings.sight);
    let turning = one_of(ui, "Поворот вида", turnings, settings.turning);
    let map = one_of(ui, "Карта", maps, settings.map);
    let change = hints.map(Change::Hints).or(bars.map(Change::Bars));
    let change = change.or(sight.map(Change::Sight));
    let change = change.or(turning.map(Change::Turning));
    change.or(map.map(Change::Map))
}

fn sound(ui: &mut Ui, now: Volume) -> Option<Change> {
    let steps = [
        ("Выкл", 0),
        ("25", 25),
        ("50", 50),
        ("75", 75),
        ("100", LOUDEST),
    ];
    let all = one_of(ui, "Общая громкость", steps, now.all);
    let effects = one_of(ui, "Эффекты", steps, now.effects);
    let music = one_of(ui, "Музыка", steps, now.music);
    let all = all.map(|all| Volume { all, ..now });
    let effects = effects.map(|effects| Volume { effects, ..now });
    let music = music.map(|music| Volume { music, ..now });
    all.or(effects).or(music).map(Change::Volume)
}

/// A button for each of `values`, below `what` they are about. Returns the one that is clicked.
fn one_of<T: PartialEq, const N: usize>(
    ui: &mut Ui,
    what: &str,
    values: [(&str, T); N],
    now: T,
) -> Option<T> {
    // Two of them may have the same buttons.
    ui.push_id(what, |ui| {
        ui.label(what);
        let mut chosen = None;
        row(ui, BUTTONS, |ui| {
            for (text, value) in values {
                if clicked(choice(ui, text, value == now)) {
                    chosen = Some(value);
                }
            }
        });
        ui.add_space(BETWEEN);
        chosen
    })
    .inner
}

/// Only with the mouse: every key may be one to choose.
fn clicked(button: Response) -> bool {
    button.surrender_focus();
    button.clicked_by(PointerButton::Primary)
}

/// A command and its key. `choosing` if it waits for another one. The left button works the settings,
/// so it is chosen only by a click right here.
fn command_at(
    ui: &mut Ui,
    rect: Rect,
    shown: &Shown,
    command: Command,
    what: &str,
    choosing: Option<Choosing>,
) -> Option<Change> {
    let line = ui.interact(rect, ui.make_persistent_id(command), Sense::click());
    let back = match choosing {
        Some(_) => WAITING,
        None if line.hovered() => HOVER,
        None => Color32::TRANSPARENT,
    };
    let place = rect.round_to_pixels(ui.pixels_per_point());
    ui.painter().rect_filled(place, 3.0, back);
    let builder = UiBuilder::new()
        .max_rect(rect.shrink2(vec2(MARGIN, 0.0)))
        .layout(Layout::left_to_right(Align::Center));
    let mut inside = ui.new_child(builder);
    inside.label(what);
    let right = Layout::right_to_left(Align::Center);
    inside.with_layout(right, |ui| match choosing {
        None => key(ui, &name_of(shown, command)),
        Some(Choosing { refused: false, .. }) => {
            ui.colored_label(ACCENT, "Нажмите…");
        }
        Some(_) => {
            ui.colored_label(WARNING, "Не подходит");
        }
    });
    // Whoever clicks twice has only opened the choice.
    let quick = line.double_clicked() || line.triple_clicked();
    clicked(line).then_some(match choosing {
        Some(_) if !quick => Change::Bind(command, LEFT_BUTTON),
        _ => Change::Choose(command),
    })
}
