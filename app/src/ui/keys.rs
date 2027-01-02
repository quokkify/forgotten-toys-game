//! The keys as they are written and painted on the screen.

use egui::{Ui, Vec2, vec2};
use sim::world::WorldKind;
use winit::keyboard::KeyCode;

use super::Shown;
use super::widgets::{key_sized, picture, piece_sized};
use crate::settings::{Binding, Command, MouseKey};

/// Of a whole key.
const SMALL: f32 = 0.8;
/// What the two ways between the places are called wherever their keys are told.
pub(super) const HOME: &str = "домой";
/// The key of the doors leads wherever the nearest one does, so a list of the keys names no place.
pub(super) const THROUGH_A_DOOR: &str = "в дверцу";
/// How far a small key reaches over a line of text, above and below.
pub(super) const OVER: Vec2 = vec2(0.0, 1.5);

/// What the way through a door to `world` is called beside its key.
pub(super) fn way_to(world: WorldKind) -> &'static str {
    match world {
        WorldKind::Town => HOME,
        WorldKind::Arena => "на ковёр",
        WorldKind::Attic => "на чердак",
    }
}

/// What to press for `command`, as a picture.
pub(super) fn key_of(ui: &mut Ui, shown: &Shown, command: Command) {
    sized_key_of(ui, shown, command, 1.0);
}

/// The same for a line of text that has no room for a whole key.
pub(super) fn small_key_of(ui: &mut Ui, shown: &Shown, command: Command) {
    sized_key_of(ui, shown, command, SMALL);
}

fn sized_key_of(ui: &mut Ui, shown: &Shown, command: Command, zoom: f32) {
    match shown.settings.keys.get(&command) {
        Some(Binding::Mouse(MouseKey::Left)) => {
            let button = piece_sized(ui, "mouse_left", zoom);
            picture(ui, &button);
        }
        _ => key_sized(ui, &name_of(shown, command), zoom),
    }
}

pub(super) fn name_of(shown: &Shown, command: Command) -> String {
    let binding = shown.settings.keys.get(&command);
    binding.map_or("–".to_owned(), |binding| name(*binding))
}

/// As it is written on the key, but short enough for its picture.
pub(super) fn name(binding: Binding) -> String {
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
        SuperLeft => "Л. Super",
        SuperRight => "П. Super",
        ContextMenu => "Меню",
        NonConvert => "NonConv",
        PrintScreen => "PrtSc",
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
        NumpadBackspace => "Num Bksp",
        NumpadClear => "Num C",
        NumpadClearEntry => "Num CE",
        NumpadComma => "Num ,",
        NumpadDecimal => "Num .",
        NumpadDivide => "Num /",
        NumpadEnter => "Num Ввод",
        NumpadEqual => "Num =",
        NumpadHash => "Num #",
        NumpadMemoryAdd => "Num M+",
        NumpadMemoryClear => "Num MC",
        NumpadMemoryRecall => "Num MR",
        NumpadMemoryStore => "Num MS",
        NumpadMemorySubtract => "Num M-",
        NumpadMultiply => "Num *",
        NumpadParenLeft => "Num (",
        NumpadParenRight => "Num )",
        // That of a telephone.
        NumpadStar => "Num Star",
        NumpadSubtract => "Num -",
        AudioVolumeDown => "Vol -",
        AudioVolumeMute => "Mute",
        AudioVolumeUp => "Vol +",
        BrowserBack => "Web ←",
        BrowserFavorites => "Web Fav",
        BrowserForward => "Web →",
        BrowserHome => "Web",
        BrowserRefresh => "Refresh",
        BrowserSearch => "Search",
        BrowserStop => "Web Stop",
        LaunchApp1 => "App 1",
        LaunchApp2 => "App 2",
        LaunchMail => "Mail",
        MediaPlayPause => "Play",
        MediaSelect => "Media",
        MediaStop => "Stop",
        MediaTrackNext => "Next",
        MediaTrackPrevious => "Prev",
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
