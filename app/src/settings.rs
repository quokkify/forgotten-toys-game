//! What every player chooses for themselves: the keys, how the view turns and where in it the figure
//! stands, whether the keys are listed on the field, the bars under the figure, what the map does and how close it looks, and
//! how loud it all is.
//! The player changes it in the game, or in the file, or in what the browser keeps under the same
//! name.

use std::collections::BTreeMap;

use anyhow::ensure;
use client::Sight;
use render::Bars;
use ron::ser::PrettyConfig;
use serde::{Deserialize, Deserializer, Serialize};
use winit::event::MouseButton;
use winit::keyboard::KeyCode;

use Binding::{Key, Mouse};

/// Everything there is a key for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Command {
    Up,
    Down,
    Left,
    Right,
    Ability,
    Heal,
    Portal,
    Escape,
    Menu,
    TurnLeft,
    TurnRight,
    ResetView,
    Debug,
    Shoot,
    /// Hides the list of the keys where the player is, or shows it there.
    Hints,
    /// Puts the player in the middle of the field, or below it again.
    Sight,
    /// Shoots on its own until it is pressed again.
    AutoFire,
    MapCloser,
    MapFarther,
    /// Opens the settings, and closes them.
    Settings,
}

/// What the player presses. In the file, either is a single word, like `KeyW` or `MouseLeft`. So a
/// file from the time when there were only keys looks the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Binding {
    /// By its place on the keyboard.
    Key(KeyCode),
    Mouse(MouseKey),
}

/// The buttons of a mouse, with the names and numbers that players know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum MouseKey {
    #[serde(rename = "MouseLeft")]
    Left,
    #[serde(rename = "MouseRight")]
    Right,
    #[serde(rename = "MouseMiddle")]
    Middle,
    #[serde(rename = "Mouse4")]
    Back,
    #[serde(rename = "Mouse5")]
    Forward,
}

impl From<KeyCode> for Binding {
    fn from(key: KeyCode) -> Self {
        Key(key)
    }
}

impl Binding {
    /// `None` for a button without a name.
    pub fn of_mouse(button: MouseButton) -> Option<Self> {
        let button = match button {
            MouseButton::Left => MouseKey::Left,
            MouseButton::Right => MouseKey::Right,
            MouseButton::Middle => MouseKey::Middle,
            MouseButton::Back => MouseKey::Back,
            MouseButton::Forward => MouseKey::Forward,
            MouseButton::Other(_) => return None,
        };
        Some(Mouse(button))
    }

    /// Whether it cannot be chosen: the way out of the settings, and what the system or the
    /// browser has its own use for.
    pub fn is_reserved(self) -> bool {
        use KeyCode::*;
        matches!(
            self,
            Key(Escape
                | SuperLeft
                | SuperRight
                | Meta
                | Hyper
                | Turbo
                | Fn
                | FnLock
                | CapsLock
                | PrintScreen
                | Power
                | Sleep
                | WakeUp
                | Suspend
                | Resume
                | Abort
                | Eject
                | AudioVolumeDown
                | AudioVolumeMute
                | AudioVolumeUp
                | MediaPlayPause
                | MediaSelect
                | MediaStop
                | MediaTrackNext
                | MediaTrackPrevious
                | BrowserBack
                | BrowserFavorites
                | BrowserForward
                | BrowserHome
                | BrowserRefresh
                | BrowserSearch
                | BrowserStop
                | LaunchApp1
                | LaunchApp2
                | LaunchMail)
        )
    }
}

const KEYS: [(Command, Binding); 20] = [
    (Command::Up, Key(KeyCode::KeyW)),
    (Command::Down, Key(KeyCode::KeyS)),
    (Command::Left, Key(KeyCode::KeyA)),
    (Command::Right, Key(KeyCode::KeyD)),
    (Command::Ability, Key(KeyCode::Space)),
    (Command::Heal, Key(KeyCode::KeyF)),
    (Command::Portal, Key(KeyCode::KeyX)),
    (Command::Escape, Key(KeyCode::KeyR)),
    (Command::Menu, Key(KeyCode::Escape)),
    (Command::TurnLeft, Key(KeyCode::KeyQ)),
    (Command::TurnRight, Key(KeyCode::KeyE)),
    (Command::ResetView, Key(KeyCode::KeyZ)),
    (Command::Debug, Key(KeyCode::F3)),
    (Command::Shoot, Mouse(MouseKey::Left)),
    (Command::Hints, Key(KeyCode::KeyH)),
    (Command::Sight, Key(KeyCode::KeyC)),
    (Command::AutoFire, Key(KeyCode::KeyI)),
    (Command::MapCloser, Key(KeyCode::Equal)),
    (Command::MapFarther, Key(KeyCode::Minus)),
    (Command::Settings, Key(KeyCode::KeyO)),
];
/// These are younger than some files. Whoever has given their usual key to another command keeps it
/// there.
const NEW: [Command; 7] = [
    Command::Shoot,
    Command::Hints,
    Command::Sight,
    Command::AutoFire,
    Command::MapCloser,
    Command::MapFarther,
    Command::Settings,
];
const ROTATE_DEG_PER_S: f32 = 140.0;
/// Whoever chooses no profile plays as this one. A page always does, so both play the same
/// characters.
pub const USUAL_PROFILE: &str = "player";

/// What the keys that turn the view do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Turning {
    /// By 45° each time. Nobody gets dizzy of that.
    #[default]
    Steps,
    /// For as long as they are held.
    Smooth,
    /// Nothing: the view stays straight.
    Off,
}

/// What the map on the panel does when the view turns.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MapView {
    /// It turns with it, so what is ahead on the field is ahead on the map.
    #[default]
    Turns,
    /// It stays as it is.
    Still,
    /// There is none.
    Hidden,
}

/// How close the map on the panel looks, from farther to closer. `ui::map` knows which of these a
/// map has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum MapZoom {
    /// Twice as many tiles from side to side.
    Far,
    #[default]
    Usual,
    Near,
    Nearest,
}

/// In percent. Nothing is louder than `LOUDEST`, whatever the file says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Volume {
    /// Of everything.
    pub all: u8,
    /// Of what is heard for a moment.
    pub effects: u8,
    /// Of what goes on for as long as the player is in a place.
    pub music: u8,
}

pub const LOUDEST: u8 = 100;

impl Default for Volume {
    fn default() -> Self {
        Self {
            all: LOUDEST,
            effects: LOUDEST,
            music: LOUDEST,
        }
    }
}

impl Volume {
    /// What the samples of an effect are multiplied by.
    pub fn of_effects(self) -> f32 {
        self.of(self.effects)
    }

    /// The same for the music.
    pub fn of_music(self) -> f32 {
        self.of(self.music)
    }

    fn of(self, kind: u8) -> f32 {
        // Half of it should also seem half as loud, and for the ear the square comes closer to that.
        let share = |percent: u8| (f32::from(percent.min(LOUDEST)) / f32::from(LOUDEST)).powi(2);
        share(self.all) * share(kind)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(deserialize_with = "without_gone")]
    pub keys: BTreeMap<Command, Binding>,
    pub turning: Turning,
    /// If it turns smoothly.
    pub rotate_deg_per_s: f32,
    /// Whether the list of the keys is shown in the town.
    pub hints: bool,
    /// The same on the rug, where it stands over the fight.
    pub hints_in_fight: bool,
    pub bars: Bars,
    pub sight: Sight,
    pub map: MapView,
    pub map_zoom: MapZoom,
    pub volume: Volume,
}

/// A command that only older games have had. Their files still name it, and are not broken for that.
const GONE: &str = "TakeAll";

fn without_gone<'de, D: Deserializer<'de>>(
    keys: D,
) -> Result<BTreeMap<Command, Binding>, D::Error> {
    use serde::de::Error;

    #[derive(PartialEq, Eq, PartialOrd, Ord, Deserialize)]
    #[serde(untagged)]
    enum Name {
        Known(Command),
        Other(String),
    }
    let keys = BTreeMap::<Name, Binding>::deserialize(keys)?.into_iter();
    let known = keys.filter_map(|(name, key)| match name {
        Name::Known(command) => Some(Ok((command, key))),
        Name::Other(name) if name == GONE => None,
        Name::Other(name) => Some(Err(Error::custom(format!("there is no command {name}")))),
    });
    known.collect()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            keys: KEYS.into(),
            turning: Turning::default(),
            rotate_deg_per_s: ROTATE_DEG_PER_S,
            hints: true,
            hints_in_fight: false,
            bars: Bars::default(),
            sight: Sight::default(),
            map: MapView::default(),
            map_zoom: MapZoom::default(),
            volume: Volume::default(),
        }
    }
}

impl Settings {
    /// Gives `command` this key. A command that has it already gets the old one of `command`, so
    /// none is ever left without.
    pub fn bind(&mut self, command: Command, binding: Binding) {
        let old = self.keys.insert(command, binding);
        let mut others = self.keys.iter_mut().filter(|(other, _)| **other != command);
        if let Some(old) = old
            && let Some((_, key)) = others.find(|(_, key)| **key == binding)
        {
            *key = old;
        }
    }

    pub fn reset_keys(&mut self) {
        self.keys = KEYS.into();
    }
}

/// Every profile has a file of its own, or two windows with different players would overwrite each
/// other's changes. The usual disk of a Mac does not tell capitals from small letters, so there is a
/// `+` before each capital: no profile has one in its name.
fn file_of(profile: &str) -> String {
    if profile == USUAL_PROFILE {
        return "settings.ron".to_owned();
    }
    let mut name = String::new();
    for letter in profile.chars() {
        if !letter.to_lowercase().eq([letter]) {
            name.push('+');
        }
        name.push(letter);
    }
    format!("settings-{name}.ron")
}

#[cfg(not(target_arch = "wasm32"))]
mod file {
    use std::path::Path;
    use std::{fs, io};

    use super::{Settings, USUAL_PROFILE, file_of, parse, spare_name, text};

    impl Settings {
        /// Reads the file of `profile` in `dir`. What it lacks gets its default. One that is broken
        /// or cannot be read is put aside and, like a missing one, replaced with the defaults. The
        /// second value is what the player has to be told, in Russian.
        pub fn load(dir: &Path, profile: &str) -> (Self, Option<String>) {
            let file = file_of(profile);
            if let Err(told) = take_over(dir, profile, &file) {
                // Nothing is written, so the next start tries again.
                return (Self::default(), Some(told));
            }
            let path = dir.join(&file);
            let what = match fs::read(&path) {
                Ok(bytes) => match parse(&file, &bytes) {
                    Ok(read) => return read,
                    Err(error) => {
                        log::warn!("{} is broken: {error:#}", path.display());
                        Some("сломан")
                    }
                },
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => {
                    log::warn!("cannot read {}: {error}", path.display());
                    Some("не читается")
                }
            };
            let mut trouble = None;
            if let Some(what) = what {
                let told = format!("Файл настроек {file} {what}, взяты обычные настройки.");
                match put_aside(dir, &file) {
                    Ok(name) => trouble = Some(format!("{told} Он сохранён как {name}.")),
                    Err(error) => {
                        log::warn!("cannot rename {}: {error}", path.display());
                        return (Self::default(), Some(told));
                    }
                }
            }
            let settings = Self::default();
            if let Err(error) = settings.save(dir, profile) {
                log::warn!("cannot write {}: {error:#}", path.display());
            }
            (settings, trouble)
        }

        /// The old file stays whole until the new one is there.
        pub fn save(&self, dir: &Path, profile: &str) -> anyhow::Result<()> {
            let file = file_of(profile);
            fs::create_dir_all(dir)?;
            let new = dir.join(format!("{file}.new"));
            fs::write(&new, text(self)?)?;
            fs::rename(new, dir.join(file))?;
            Ok(())
        }
    }

    /// Before the `+` marks, the name of the file was that of the profile as it is. Such a file
    /// gets the name `file`, if there is none of that name yet. If it cannot be looked for or renamed,
    /// returns what the player has to be told.
    fn take_over(dir: &Path, profile: &str, file: &str) -> Result<(), String> {
        let old = format!("settings-{profile}.ron");
        let new = dir.join(file);
        if profile == USUAL_PROFILE || old == file || !matches!(new.try_exists(), Ok(false)) {
            return Ok(());
        }
        // Asking for the old name is not enough: the usual disk of a Mac also gives a file whose
        // name differs in capitals, and that one is of another profile.
        let names = fs::read_dir(dir).and_then(|entries| {
            let names = entries.map(|entry| Ok(entry?.file_name()));
            names.collect::<io::Result<Vec<_>>>()
        });
        let done = match names {
            Ok(names) if names.iter().any(|name| name == old.as_str()) => {
                fs::rename(dir.join(&old), &new)
            }
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            Ok(_) | Err(_) => Ok(()),
        };
        done.map_err(|error| {
            log::warn!("cannot take over {}: {error}", dir.join(&old).display());
            format!("Не удалось перенести настройки из {old}, взяты обычные.")
        })
    }

    /// Renames the file without overwriting another broken one. Returns its new name.
    fn put_aside(dir: &Path, file: &str) -> io::Result<String> {
        let name = spare_name(file, |name| dir.join(name).try_exists())?;
        fs::rename(dir.join(file), dir.join(&name))?;
        Ok(name)
    }
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) use page::Drawer;

#[cfg(any(test, target_arch = "wasm32"))]
mod page {
    use super::{Settings, file_of, parse, spare_name, text};

    fn put_aside(drawer: &impl Drawer, file: &str, broken: &str) -> anyhow::Result<String> {
        let name = spare_name(file, |name| drawer.get(name).map(|kept| kept.is_some()))?;
        drawer.put(&name, broken)?;
        Ok(name)
    }

    /// What a browser keeps for a page. The player may forbid it, so everything can fail.
    pub(crate) trait Drawer {
        fn get(&self, name: &str) -> anyhow::Result<Option<String>>;
        fn put(&self, name: &str, text: &str) -> anyhow::Result<()>;
    }

    impl Settings {
        /// As `load`, but from what the browser keeps.
        pub(crate) fn load_from(drawer: &impl Drawer, profile: &str) -> (Self, Option<String>) {
            let file = file_of(profile);
            let mut trouble = None;
            match drawer.get(&file) {
                Ok(Some(kept)) => match parse(&file, kept.as_bytes()) {
                    Ok(read) => return read,
                    Err(error) => {
                        log::warn!("the settings are broken: {error:#}");
                        let told = "Настройки в браузере сломаны, взяты обычные.";
                        match put_aside(drawer, &file, &kept) {
                            Ok(name) => {
                                trouble = Some(format!("{told} Прежние сохранены как {name}."));
                            }
                            Err(error) => {
                                log::warn!("cannot keep the broken settings: {error:#}");
                                return (Self::default(), Some(told.to_owned()));
                            }
                        }
                    }
                },
                Ok(None) => {}
                Err(error) => {
                    log::warn!("cannot read the settings: {error:#}");
                    let told = "Браузер не даёт прочитать настройки, взяты обычные.";
                    return (Self::default(), Some(told.to_owned()));
                }
            }
            let settings = Self::default();
            if let Err(error) = settings.save_to(drawer, profile) {
                log::warn!("cannot keep the settings: {error:#}");
            }
            (settings, trouble)
        }

        /// As `save`, but to what the browser keeps.
        pub(crate) fn save_to(&self, drawer: &impl Drawer, profile: &str) -> anyhow::Result<()> {
            drawer.put(&file_of(profile), &text(self)?)
        }
    }
}

fn text(settings: &Settings) -> anyhow::Result<String> {
    Ok(ron::ser::to_string_pretty(settings, PrettyConfig::default())? + "\n")
}

/// Where to put broken settings without overwriting other broken ones.
fn spare_name<E>(file: &str, taken: impl Fn(&str) -> Result<bool, E>) -> Result<String, E> {
    let mut name = format!("{file}.bad");
    let mut count = 1;
    while taken(&name)? {
        count += 1;
        name = format!("{file}.bad{count}");
    }
    Ok(name)
}

/// Gives commands that share a key their usual ones. Returns what the player has to be told.
fn untangle(file: &str, keys: &mut BTreeMap<Command, Binding>) -> Option<String> {
    let usual = BTreeMap::from(KEYS);
    let mut told = Vec::new();
    // One of the usual keys may be taken as well, and then it goes on with that one. It ends,
    // because all usual keys differ.
    while let Some((key, commands)) = clash(keys) {
        let names: Vec<_> = commands
            .iter()
            .map(|command| format!("{command:?}"))
            .collect();
        // As the player finds it in the file.
        let key = ron::to_string(&key).unwrap_or_default();
        told.push(format!("{key} – {}", names.join(", ")));
        for command in commands {
            keys.insert(command, usual[&command]);
        }
    }
    (!told.is_empty()).then(|| {
        let told = told.join("; ");
        format!("В {file} одна клавиша стоит у нескольких действий: {told}. Для них взяты обычные клавиши.")
    })
}

fn clash(keys: &BTreeMap<Command, Binding>) -> Option<(Binding, Vec<Command>)> {
    keys.values().find_map(|key| {
        let commands = keys.iter().filter(|(_, other)| *other == key);
        let commands: Vec<_> = commands.map(|(command, _)| *command).collect();
        (commands.len() > 1).then_some((*key, commands))
    })
}

/// Returns what the player has to be told as well.
fn parse(file: &str, bytes: &[u8]) -> anyhow::Result<(Settings, Option<String>)> {
    let mut settings: Settings = ron::de::from_bytes(bytes)?;
    ensure!(
        settings.rotate_deg_per_s.is_finite(),
        "rotate_deg_per_s is not a number"
    );
    let keys = &mut settings.keys;
    for (command, key) in KEYS {
        if !NEW.contains(&command) {
            keys.entry(command).or_insert(key);
        }
    }
    let trouble = untangle(file, keys);
    for command in NEW {
        if !keys.contains_key(&command) {
            keys.insert(command, free_key(command, keys));
        }
    }
    Ok((settings, trouble))
}

/// The usual key of `command`, which has none yet. If another one has it, the usual key of that
/// one, and so on. It ends, because no two have the same key.
fn free_key(command: Command, keys: &BTreeMap<Command, Binding>) -> Binding {
    let usual = BTreeMap::from(KEYS);
    let mut key = usual[&command];
    while let Some((owner, _)) = keys.iter().find(|(_, taken)| **taken == key) {
        key = usual[owner];
    }
    key
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;
    use std::fs;

    use anyhow::Context;
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn broken_settings_fall_back() {
        for garbage in [
            &b"rubbish"[..],
            b"(rotate_deg_per_s: \"fast\")",
            b"(rotate_deg_per_s: NaN)",
            b"(keys: {Up: NoSuchKey})",
            b"\xff\xfe",
            b"",
        ] {
            let dir = tempdir().unwrap();
            let path = dir.path().join("settings.ron");
            fs::write(&path, garbage).unwrap();
            let (settings, trouble) = Settings::load(dir.path(), USUAL_PROFILE);
            assert_eq!(settings, Settings::default());
            let trouble = trouble.expect("the player is not told");
            assert!(trouble.contains("сломан"), "{trouble}");
            assert!(trouble.contains("settings.ron.bad"), "{trouble}");
            let kept = fs::read(dir.path().join("settings.ron.bad")).unwrap();
            assert_eq!(kept, garbage);
            // And there is a sound file to start from again.
            assert!(path.exists());
            assert_eq!(
                Settings::load(dir.path(), USUAL_PROFILE),
                (Settings::default(), None)
            );
        }
    }

    #[test]
    fn every_broken_file_is_kept() {
        let dir = tempdir().unwrap();
        for (garbage, name) in [
            ("first", "settings.ron.bad"),
            ("second", "settings.ron.bad2"),
            ("third", "settings.ron.bad3"),
        ] {
            fs::write(dir.path().join("settings.ron"), garbage).unwrap();
            let (_, trouble) = Settings::load(dir.path(), USUAL_PROFILE);
            let trouble = trouble.expect("the player is not told");
            assert!(trouble.ends_with(&format!("{name}.")), "{trouble}");
        }
        for (garbage, name) in [
            ("first", "settings.ron.bad"),
            ("second", "settings.ron.bad2"),
            ("third", "settings.ron.bad3"),
        ] {
            let kept = fs::read_to_string(dir.path().join(name)).unwrap();
            assert_eq!(kept, garbage);
        }
    }

    /// With `Heal` and `Portal` on one key, a sip of tea would put the character on the rug.
    #[test]
    fn commands_on_one_key_get_their_usual_keys() {
        let load = |text: &str| {
            let dir = tempdir().unwrap();
            fs::write(dir.path().join("settings.ron"), text).unwrap();
            let (settings, trouble) = Settings::load(dir.path(), USUAL_PROFILE);
            // It is for the player to mend.
            let kept = fs::read_to_string(dir.path().join("settings.ron")).unwrap();
            assert_eq!(kept, text);
            (settings.keys, trouble.expect("the player is not told"))
        };
        let usual = Settings::default().keys;
        let (keys, trouble) = load("(keys: {Heal: KeyX, Up: ArrowUp})");
        let mut expected = usual.clone();
        expected.insert(Command::Up, Key(KeyCode::ArrowUp));
        assert_eq!(keys, expected);
        assert!(trouble.contains("KeyX – Heal, Portal"), "{trouble}");

        // The usual key of `Heal` is taken as well.
        let (keys, trouble) = load("(keys: {Heal: KeyV, Portal: KeyV, Debug: KeyF})");
        assert_eq!(keys, usual);
        assert!(trouble.contains("KeyV – Heal, Portal"), "{trouble}");
        assert!(trouble.contains("KeyF – Heal, Debug"), "{trouble}");
    }

    #[test]
    fn the_first_start_writes_a_file_to_edit() {
        let dir = tempdir().unwrap();
        let nested = dir.path().join("a").join("b");
        assert_eq!(
            Settings::load(&nested, USUAL_PROFILE),
            (Settings::default(), None)
        );
        let path = nested.join("settings.ron");
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("Heal: KeyF"), "{text}");

        fs::write(&path, text.replace("Heal: KeyF", "Heal: KeyV")).unwrap();
        let mut expected = Settings::default();
        expected.keys.insert(Command::Heal, Key(KeyCode::KeyV));
        assert_eq!(Settings::load(&nested, USUAL_PROFILE), (expected, None));
        assert!(!nested.join("settings.ron.bad").exists());
    }

    #[test]
    fn what_an_older_file_lacks_gets_its_default() {
        let load = |text: &str| {
            let dir = tempdir().unwrap();
            let path = dir.path().join("settings.ron");
            fs::write(&path, text).unwrap();
            let (settings, trouble) = Settings::load(dir.path(), USUAL_PROFILE);
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
            assert_eq!(trouble, None);
            settings
        };
        let rebound = load("(keys: {Up: ArrowUp})");
        let mut expected = Settings::default();
        expected.keys.insert(Command::Up, Key(KeyCode::ArrowUp));
        assert_eq!(rebound, expected);

        let faster = load("(rotate_deg_per_s: 200)");
        assert_eq!(faster.rotate_deg_per_s, 200.0);
        assert_eq!(faster.keys, Settings::default().keys);
        assert_eq!(load("()"), Settings::default());
    }

    /// Whoever has hidden the list had it out of the fight, too.
    #[test]
    fn an_old_file_keeps_the_keys_hidden() {
        for (text, expected) in [
            ("(hints: false)", (false, false)),
            ("(hints: true)", (true, false)),
            ("()", (true, false)),
            ("(hints: false, hints_in_fight: true)", (false, true)),
        ] {
            let (settings, trouble) =
                Settings::load_from(&kept(&[("settings.ron", text)]), USUAL_PROFILE);
            assert_eq!(trouble, None);
            let read = (settings.hints, settings.hints_in_fight);
            assert_eq!(read, expected, "{text}");
        }
    }

    /// An older game had `TakeAll`, which emptied a bag. Its files still name it.
    #[test]
    fn a_command_that_is_gone_leaves_its_key_to_the_others() {
        let load =
            |text: &str| Settings::load_from(&kept(&[("settings.ron", text)]), USUAL_PROFILE);
        let (mut settings, trouble) = load(
            "(keys: {Up: ArrowUp, TakeAll: KeyG, Shoot: Mouse4}, rotate_deg_per_s: 200, \
             hints: false, bars: Health, volume: (all: 75, effects: 5))",
        );
        assert_eq!(trouble, None);
        let mut expected = Settings {
            rotate_deg_per_s: 200.0,
            hints: false,
            bars: Bars::Health,
            volume: Volume {
                all: 75,
                effects: 5,
                // There was none yet.
                music: LOUDEST,
            },
            ..Settings::default()
        };
        expected.keys.insert(Command::Up, Key(KeyCode::ArrowUp));
        expected.keys.insert(Command::Shoot, Mouse(MouseKey::Back));
        assert_eq!(settings, expected);

        // Nobody else gets another key for it.
        settings.bind(Command::Heal, Key(KeyCode::KeyG));
        expected.keys.insert(Command::Heal, Key(KeyCode::KeyG));
        assert_eq!(settings, expected);
        assert!(!text(&settings).unwrap().contains("TakeAll"));
        // Nor does it matter which one it had.
        for text in [
            "(keys: {Heal: KeyG, TakeAll: KeyG})",
            "(keys: {TakeAll: KeyF, Heal: KeyG})",
        ] {
            let (settings, trouble) = load(text);
            assert_eq!(trouble, None, "{text}");
            let mut expected = Settings::default();
            expected.keys.insert(Command::Heal, Key(KeyCode::KeyG));
            assert_eq!(settings, expected, "{text}");
        }
        // Another word is still a mistake, and the log tells which one.
        let wrong = "(keys: {Up: ArrowUp, TakeNone: KeyG})";
        assert!(load(wrong).1.is_some());
        let error = parse("settings.ron", wrong.as_bytes()).unwrap_err();
        let error = format!("{error:#}");
        assert!(error.contains("no command TakeNone"), "{error}");
    }

    /// `None` if the player has forbidden the page to keep anything.
    pub(crate) struct Kept(Option<RefCell<BTreeMap<String, String>>>);

    impl Drawer for Kept {
        fn get(&self, name: &str) -> anyhow::Result<Option<String>> {
            let kept = self.0.as_ref().context("forbidden")?;
            Ok(kept.borrow().get(name).cloned())
        }

        fn put(&self, name: &str, text: &str) -> anyhow::Result<()> {
            let kept = self.0.as_ref().context("forbidden")?;
            kept.borrow_mut().insert(name.to_owned(), text.to_owned());
            Ok(())
        }
    }

    pub(crate) const FORBIDDEN: Kept = Kept(None);

    pub(crate) fn kept(items: &[(&str, &str)]) -> Kept {
        let items = items
            .iter()
            .map(|(name, text)| (name.to_string(), text.to_string()));
        Kept(Some(RefCell::new(items.collect())))
    }

    #[test]
    fn a_browser_keeps_the_settings_for_the_page() {
        let drawer = kept(&[]);
        assert_eq!(
            Settings::load_from(&drawer, USUAL_PROFILE),
            (Settings::default(), None)
        );
        // It is there to be edited.
        let text = drawer
            .get("settings.ron")
            .unwrap()
            .expect("nothing is kept");
        assert!(text.contains("Heal: KeyF"), "{text}");
        let edited = text.replace("Heal: KeyF", "Heal: KeyV");
        drawer.put("settings.ron", &edited).unwrap();
        let mut expected = Settings::default();
        expected.keys.insert(Command::Heal, Key(KeyCode::KeyV));
        assert_eq!(
            Settings::load_from(&drawer, USUAL_PROFILE),
            (expected, None)
        );
        assert_eq!(drawer.get("settings.ron").unwrap(), Some(edited));

        let drawer = kept(&[("settings.ron", "(keys: {Heal: KeyX})")]);
        let (settings, trouble) = Settings::load_from(&drawer, USUAL_PROFILE);
        assert_eq!(settings, Settings::default());
        let trouble = trouble.expect("the player is not told");
        assert!(trouble.contains("KeyX – Heal, Portal"), "{trouble}");
    }

    #[test]
    fn broken_settings_in_a_browser_fall_back() {
        let drawer = kept(&[("settings.ron", "rubbish"), ("settings.ron.bad", "older")]);
        let (settings, trouble) = Settings::load_from(&drawer, USUAL_PROFILE);
        assert_eq!(settings, Settings::default());
        let trouble = trouble.expect("the player is not told");
        assert!(trouble.contains("settings.ron.bad2"), "{trouble}");
        let get = |name| drawer.get(name).unwrap().unwrap();
        assert_eq!(get("settings.ron.bad"), "older");
        assert_eq!(get("settings.ron.bad2"), "rubbish");
        assert_eq!(
            Settings::load_from(&drawer, USUAL_PROFILE),
            (Settings::default(), None)
        );

        let (settings, trouble) = Settings::load_from(&FORBIDDEN, USUAL_PROFILE);
        assert_eq!(settings, Settings::default());
        let trouble = trouble.expect("the player is not told");
        assert!(trouble.contains("не даёт"), "{trouble}");
    }

    const BUTTONS: [MouseButton; 5] = [
        MouseButton::Left,
        MouseButton::Right,
        MouseButton::Middle,
        MouseButton::Back,
        MouseButton::Forward,
    ];

    #[test]
    fn a_key_in_use_changes_places() {
        let mut settings = Settings::default();
        let before = settings.clone();
        settings.bind(Command::Heal, Key(KeyCode::KeyX));
        let mut expected = before.clone();
        expected.keys.insert(Command::Heal, Key(KeyCode::KeyX));
        expected.keys.insert(Command::Portal, Key(KeyCode::KeyF));
        assert_eq!(settings, expected);
        // A key that nobody has just takes the place of the old one.
        settings.bind(Command::Heal, Key(KeyCode::KeyV));
        expected.keys.insert(Command::Heal, Key(KeyCode::KeyV));
        assert_eq!(settings, expected);
        // Its own one changes nothing.
        settings.bind(Command::Heal, Key(KeyCode::KeyV));
        assert_eq!(settings, expected);

        // Whatever changes places with whatever, every command has a key of its own.
        let commands = KEYS.map(|(command, _)| command);
        let buttons = BUTTONS.map(|button| Binding::of_mouse(button).unwrap());
        let free = [KeyCode::KeyV, KeyCode::ArrowUp, KeyCode::ShiftLeft].map(Key);
        let keys: Vec<Binding> = KEYS.iter().map(|(_, key)| *key).collect();
        let keys = [&keys[..], &buttons, &free].concat();
        for step in 0..2000 {
            let (command, key) = (
                commands[step * 7 % commands.len()],
                keys[step * step % keys.len()],
            );
            settings.bind(command, key);
            assert_eq!(settings.keys[&command], key);
            assert_eq!(settings.keys.len(), commands.len());
            assert_eq!(clash(&settings.keys), None, "step {step}");
        }

        settings.hints = false;
        settings.reset_keys();
        // Only the keys.
        let expected = Settings {
            hints: false,
            ..before
        };
        assert_eq!(settings, expected);
    }

    /// Every key and button is a word of its own, so a file from before there were buttons, and one
    /// that a player has written by hand, are read as they are.
    #[test]
    fn old_settings_are_read() {
        let load = |text: &str| {
            let dir = tempdir().unwrap();
            let path = dir.path().join("settings.ron");
            fs::write(&path, text).unwrap();
            let read = Settings::load(dir.path(), USUAL_PROFILE);
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
            assert_eq!(
                Settings::load_from(&kept(&[("settings.ron", text)]), USUAL_PROFILE),
                read
            );
            read
        };
        let old = "(
    keys: {
        Up: ArrowUp,
        Down: KeyS,
        Left: KeyA,
        Right: KeyD,
        Ability: Space,
        Heal: KeyF,
        Portal: KeyX,
        Escape: KeyR,
        Menu: Escape,
        TurnLeft: KeyQ,
        TurnRight: KeyE,
        ResetView: KeyZ,
        Debug: F3,
    },
    rotate_deg_per_s: 200.0,
)
";
        let mut expected = Settings {
            rotate_deg_per_s: 200.0,
            ..Settings::default()
        };
        expected.keys.insert(Command::Up, Key(KeyCode::ArrowUp));
        assert_eq!(load(old), (expected.clone(), None));
        assert_eq!(expected.keys[&Command::Shoot], Mouse(MouseKey::Left));
        assert_eq!(expected.keys[&Command::Hints], Key(KeyCode::KeyH));
        assert!(expected.hints);
        assert_eq!(expected.bars, Bars::HealthAndMana);
        assert_eq!(expected.keys[&Command::Sight], Key(KeyCode::KeyC));
        assert_eq!(expected.keys[&Command::AutoFire], Key(KeyCode::KeyI));
        assert_eq!(expected.sight, Sight::Ahead);
        assert_eq!(expected.turning, Turning::Steps);
        assert_eq!(expected.map, MapView::Turns);
        assert_eq!(expected.map_zoom, MapZoom::Usual);
        assert_eq!(expected.keys[&Command::MapCloser], Key(KeyCode::Equal));
        assert_eq!(expected.keys[&Command::MapFarther], Key(KeyCode::Minus));
        assert_eq!(expected.keys[&Command::Settings], Key(KeyCode::KeyO));

        // Whoever has the key of the new command keeps it, and it gets the usual one of theirs.
        let (settings, trouble) = load(&old.replace("Heal: KeyF", "Heal: KeyH"));
        assert_eq!(trouble, None);
        assert_eq!(settings.keys[&Command::Heal], Key(KeyCode::KeyH));
        assert_eq!(settings.keys[&Command::Hints], Key(KeyCode::KeyF));
        // Every command that has come later is a new one.
        for (command, key) in [
            (Command::Sight, KeyCode::KeyC),
            (Command::AutoFire, KeyCode::KeyI),
        ] {
            let (settings, trouble) = load(&old.replace("Heal: KeyF", &format!("Heal: {key:?}")));
            assert_eq!(trouble, None);
            assert_eq!(settings.keys[&Command::Heal], Key(key));
            assert_eq!(settings.keys[&command], Key(KeyCode::KeyF));
        }
        // That may be taken as well.
        let twice = old.replace("Heal: KeyF", "Heal: KeyH");
        let (settings, trouble) = load(&twice.replace("Portal: KeyX", "Portal: KeyF"));
        assert_eq!(trouble, None);
        assert_eq!(settings.keys[&Command::Heal], Key(KeyCode::KeyH));
        assert_eq!(settings.keys[&Command::Portal], Key(KeyCode::KeyF));
        assert_eq!(settings.keys[&Command::Hints], Key(KeyCode::KeyX));
        // The same goes for commands on one key, which get their usual ones first.
        let clash_of_two = old.replace("Heal: KeyF", "Heal: KeyV");
        let (settings, trouble) = load(&clash_of_two.replace("Portal: KeyX", "Portal: KeyV"));
        assert!(trouble.is_some());
        assert_eq!(settings.keys, expected.keys);

        // Whoever has given both the same key gets the usual ones, as ever.
        let (settings, trouble) = load("(keys: {Heal: KeyH, Hints: KeyH, Shoot: MouseRight})");
        let mut usual = Settings::default();
        usual.keys.insert(Command::Shoot, Mouse(MouseKey::Right));
        assert_eq!(settings, usual);
        assert!(trouble.unwrap().contains("KeyH – Heal, Hints"));
        let (settings, trouble) = load("(keys: {Heal: Mouse4, Debug: Mouse4})");
        assert_eq!(settings, Settings::default());
        assert!(trouble.unwrap().contains("Mouse4 – Heal, Debug"));
    }

    #[test]
    fn a_saved_file_is_read_as_it_was() {
        let dir = tempdir().unwrap();
        let mut settings = Settings {
            hints: false,
            hints_in_fight: true,
            bars: Bars::Health,
            sight: Sight::Centered,
            turning: Turning::Off,
            map: MapView::Still,
            map_zoom: MapZoom::Nearest,
            volume: Volume {
                all: 75,
                effects: 0,
                music: 25,
            },
            ..Settings::default()
        };
        let keys = KEYS.map(|(command, _)| command).into_iter();
        for (command, button) in keys.rev().zip(BUTTONS) {
            settings.bind(command, Binding::of_mouse(button).unwrap());
            settings.save(dir.path(), USUAL_PROFILE).unwrap();
            assert_eq!(
                Settings::load(dir.path(), USUAL_PROFILE),
                (settings.clone(), None)
            );
        }
        settings.reset_keys();
        settings.save(dir.path(), USUAL_PROFILE).unwrap();
        let text = fs::read_to_string(dir.path().join("settings.ron")).unwrap();
        for line in [
            "Up: KeyW,",
            "Shoot: MouseLeft,",
            "Hints: KeyH,",
            "Sight: KeyC,",
            "hints: false,",
            "hints_in_fight: true,",
            "bars: Health,",
            "sight: Centered,",
            "turning: Off,",
            "map: Still,",
            "map_zoom: Nearest,",
            "all: 75,",
            "effects: 0,",
            "music: 25,",
        ] {
            assert!(text.contains(line), "no {line} in {text}");
        }
        // Nothing else is left behind.
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_failed_write_leaves_the_old_file_whole() {
        let dir = tempdir().unwrap();
        let old = Settings {
            hints: false,
            ..Settings::default()
        };
        old.save(dir.path(), USUAL_PROFILE).unwrap();
        // The folder is in order, but nothing can be written to a file of this name.
        let new = dir.path().join("settings.ron.new");
        fs::create_dir(&new).unwrap();
        let save = || Settings::default().save(dir.path(), USUAL_PROFILE);
        assert!(save().is_err());
        assert_eq!(Settings::load(dir.path(), USUAL_PROFILE), (old, None));

        fs::remove_dir(new).unwrap();
        save().unwrap();
        let now = (Settings::default(), None);
        assert_eq!(Settings::load(dir.path(), USUAL_PROFILE), now);
    }

    /// Regression guard: the first change in the game overwrote it.
    #[test]
    fn an_unreadable_file_is_put_aside() {
        let dir = tempdir().unwrap();
        // Of all that cannot be read as a file, this is so for every user of the system.
        fs::create_dir(dir.path().join("settings.ron")).unwrap();
        fs::write(dir.path().join("settings.ron").join("inside"), "kept").unwrap();
        let (settings, trouble) = Settings::load(dir.path(), USUAL_PROFILE);
        assert_eq!(settings, Settings::default());
        let trouble = trouble.expect("the player is not told");
        assert!(trouble.contains("не читается"), "{trouble}");
        assert!(trouble.ends_with("settings.ron.bad."), "{trouble}");
        let kept = dir.path().join("settings.ron.bad").join("inside");
        assert_eq!(fs::read_to_string(kept).unwrap(), "kept");
        // And there is a sound file to start from again.
        let now = (Settings::default(), None);
        assert_eq!(Settings::load(dir.path(), USUAL_PROFILE), now);
    }

    /// Regression guard: two windows with different players wrote to one file, and each undid what
    /// the other had changed.
    #[test]
    fn every_profile_has_settings_of_its_own() {
        let dir = tempdir().unwrap();
        let drawer = kept(&[]);
        let save = |settings: &Settings, profile| {
            settings.save(dir.path(), profile).unwrap();
            settings.save_to(&drawer, profile).unwrap();
        };
        let load = |profile| {
            let read = Settings::load(dir.path(), profile);
            assert_eq!(Settings::load_from(&drawer, profile), read);
            read
        };
        let usual = Settings {
            hints: false,
            ..Settings::default()
        };
        save(&usual, USUAL_PROFILE);
        // A new one begins with the usual settings.
        assert_eq!(load("друг"), (Settings::default(), None));
        let of_friend = Settings {
            bars: Bars::Health,
            ..Settings::default()
        };
        save(&of_friend, "друг");
        assert_eq!(load(USUAL_PROFILE), (usual.clone(), None));
        assert_eq!(load("друг"), (of_friend, None));
        // The usual one goes on with the file that it has always had.
        let entries = fs::read_dir(dir.path()).unwrap();
        let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        let mut names: Vec<String> = names.collect();
        names.sort_unstable();
        assert_eq!(names, ["settings-друг.ron", "settings.ron"]);

        // Whose file is broken is told by its name, and the other one is as it was.
        fs::write(dir.path().join("settings-друг.ron"), "rubbish").unwrap();
        let (_, trouble) = Settings::load(dir.path(), "друг");
        let trouble = trouble.expect("the player is not told");
        assert!(trouble.contains("settings-друг.ron сломан"), "{trouble}");
        assert!(trouble.contains("settings-друг.ron.bad"), "{trouble}");
        assert!(dir.path().join("settings-друг.ron.bad").exists());
        assert_eq!(load(USUAL_PROFILE), (usual, None));
    }

    /// Regression guard: the usual disk of a Mac takes `Друг` and `друг` for the same name.
    #[test]
    fn profiles_that_differ_in_capitals_have_files_of_their_own() {
        let names = [
            "друг", "Друг", "ДРУГ", "дРУГ", "Player", "PLAYER", "a-B_1", "A-b_1",
        ];
        let mut files = names.map(|name| file_of(name).to_lowercase());
        files.sort_unstable();
        assert!(files.windows(2).all(|two| two[0] != two[1]), "{files:?}");
        assert!(!files.contains(&file_of(USUAL_PROFILE)));

        let dir = tempdir().unwrap();
        for (speed, name) in (100..).zip(names) {
            let settings = Settings {
                rotate_deg_per_s: speed as f32,
                ..Settings::default()
            };
            settings.save(dir.path(), name).unwrap();
        }
        for (speed, name) in (100..).zip(names) {
            let (settings, trouble) = Settings::load(dir.path(), name);
            assert_eq!((settings.rotate_deg_per_s, trouble), (speed as f32, None));
        }
        // Whoever has a file already goes on with it.
        assert_eq!(file_of("player"), "settings.ron");
        assert_eq!(file_of("друг-2"), "settings-друг-2.ron");
    }

    /// Before the `+` marks, the name of the file was that of the profile as it is.
    #[test]
    fn a_file_with_the_old_name_is_taken_over_once() {
        let dir = tempdir().unwrap();
        let old = Settings {
            bars: Bars::Health,
            ..Settings::default()
        };
        let old_path = dir.path().join("settings-Друг.ron");
        fs::write(&old_path, text(&old).unwrap()).unwrap();
        assert_eq!(Settings::load(dir.path(), "Друг"), (old.clone(), None));
        assert_eq!(names_in(dir.path()), [file_of("Друг")]);

        // Once: whatever appears there later is not looked at.
        let later = Settings {
            hints: false,
            ..Settings::default()
        };
        fs::write(&old_path, text(&later).unwrap()).unwrap();
        assert_eq!(Settings::load(dir.path(), "Друг"), (old, None));
        assert_eq!(
            fs::read_to_string(&old_path).unwrap(),
            text(&later).unwrap()
        );
    }

    #[test]
    fn a_broken_file_with_the_old_name_is_put_aside_like_any_other() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("settings-Друг.ron"), "rubbish").unwrap();
        let (settings, trouble) = Settings::load(dir.path(), "Друг");
        assert_eq!(settings, Settings::default());
        assert!(trouble.is_some_and(|told| told.contains("сломан")));
        let kept = dir.path().join(format!("{}.bad", file_of("Друг")));
        assert_eq!(fs::read_to_string(kept).unwrap(), "rubbish");
    }

    /// Regression guard: nobody was told, and the defaults that were written instead kept the old file
    /// from being taken over later.
    #[cfg(unix)]
    #[test]
    fn whose_old_file_cannot_be_taken_over_is_told_so() {
        let dir = tempdir().unwrap();
        let old = Settings {
            bars: Bars::Health,
            ..Settings::default()
        };
        // Of all that cannot be renamed, this is so for every user of the system: a folder does not
        // take the place of a link, not even of one that leads nowhere.
        let old_path = dir.path().join("settings-Друг.ron");
        fs::create_dir(&old_path).unwrap();
        let new_path = dir.path().join(file_of("Друг"));
        std::os::unix::fs::symlink("nowhere", &new_path).unwrap();
        let (settings, trouble) = Settings::load(dir.path(), "Друг");
        assert_eq!(settings, Settings::default());
        let trouble = trouble.expect("the player is not told");
        assert!(trouble.contains("settings-Друг.ron"), "{trouble}");
        assert!(trouble.contains("обычные"), "{trouble}");
        assert!(old_path.exists());

        // As soon as nothing is in the way, the next start takes it over.
        fs::remove_dir(&old_path).unwrap();
        fs::write(&old_path, text(&old).unwrap()).unwrap();
        assert!(!new_path.exists());
        assert_eq!(Settings::load(dir.path(), "Друг"), (old, None));
    }

    /// Regression guard: nobody was told, and the defaults were written under the new name.
    #[cfg(unix)]
    #[test]
    fn whose_old_file_cannot_be_looked_for_is_told_so() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir().unwrap();
        let old = Settings {
            bars: Bars::Health,
            ..Settings::default()
        };
        fs::write(dir.path().join("settings-Друг.ron"), text(&old).unwrap()).unwrap();
        let allow = |mode| {
            let mode = fs::Permissions::from_mode(mode);
            fs::set_permissions(dir.path(), mode).unwrap();
        };
        // Files may be opened and written, but not listed. That does not stop the administrator of
        // the system, so this is no test for them.
        allow(0o300);
        let (settings, trouble) = Settings::load(dir.path(), "Друг");
        allow(0o700);
        assert_eq!(settings, Settings::default());
        let trouble = trouble.expect("the player is not told");
        assert!(trouble.contains("settings-Друг.ron"), "{trouble}");
        assert!(trouble.contains("обычные"), "{trouble}");
        assert_eq!(names_in(dir.path()), ["settings-Друг.ron"]);

        // The next start takes it over.
        assert_eq!(Settings::load(dir.path(), "Друг"), (old, None));
    }

    /// The usual disk of a Mac finds `settings-друг.ron` under the old name of `Друг` as well.
    #[test]
    fn the_file_of_a_profile_in_small_letters_is_not_taken_over() {
        let dir = tempdir().unwrap();
        let other = Settings {
            bars: Bars::Health,
            ..Settings::default()
        };
        other.save(dir.path(), "друг").unwrap();
        assert_eq!(
            Settings::load(dir.path(), "Друг"),
            (Settings::default(), None)
        );
        assert_eq!(Settings::load(dir.path(), "друг"), (other, None));
    }

    fn names_in(dir: &std::path::Path) -> Vec<String> {
        let entries = fs::read_dir(dir).unwrap();
        let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        let mut names: Vec<String> = names.collect();
        names.sort_unstable();
        names
    }

    #[test]
    fn keys_of_the_system_are_not_for_the_game() {
        for key in [
            KeyCode::Escape,
            KeyCode::SuperLeft,
            KeyCode::SuperRight,
            KeyCode::CapsLock,
            KeyCode::Fn,
            KeyCode::AudioVolumeUp,
            KeyCode::MediaPlayPause,
            KeyCode::BrowserBack,
            KeyCode::Power,
        ] {
            assert!(Key(key).is_reserved(), "{key:?}");
        }
        for (command, binding) in KEYS {
            assert_eq!(binding.is_reserved(), command == Command::Menu);
        }
        for key in [KeyCode::ControlLeft, KeyCode::ShiftRight, KeyCode::Tab] {
            assert!(!Key(key).is_reserved(), "{key:?}");
        }
        for button in BUTTONS {
            assert!(!Binding::of_mouse(button).unwrap().is_reserved());
        }
        assert_eq!(Binding::of_mouse(MouseButton::Other(9)), None);
    }
}
