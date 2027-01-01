mod things;

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::LazyLock;

use client::{BulletView, EnemyView, HALF, Screen, Sight, nearest_bag};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Shape, TextureId};
use glam::{UVec2, Vec2, uvec2, vec2};
use image::{ImageFormat, Rgba, RgbaImage, imageops};
use protocol::DeathReport;
use render::{BACKGROUND_ID, BackgroundChange, Bars, viewport};
use sim::EntityId;
use sim::arena::ArenaPhase;
use sim::character::{Character, CharacterSummary, Item};
use sim::defs::{
    ClassId, EnemyDefId, ItemDef, ItemDefId, ItemKind, Page as SpritePage, STRIP, Sprite,
};
use sim::world::WorldKind;
use winit::keyboard::KeyCode;

use super::settings::{Choosing, Page, Place};
use super::skin::{ALL_ICONS, BACKGROUNDS, LARGEST_ICON, PIECES, Skin, TEA, cut, shrink, shrunk};
use super::*;
use crate::fit::{Fit, REST, Steady};
use crate::settings::{Binding, Command, MouseKey, Turning, Volume};

/// As on the screen of the owner's Mac.
const SCALE_FACTOR: f64 = 2.0;
/// Everything within so many points of the player is left free: 7.5 tiles.
const FIGHT: f32 = 180.0;

fn bundle() -> Bundle {
    // It takes long to load.
    static BUNDLE: LazyLock<Bundle> = LazyLock::new(|| {
        let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../data");
        content::load(data.as_ref()).unwrap()
    });
    BUNDLE.clone()
}

/// Shows the same thing pass after pass, like the frames of a window.
struct Stage {
    ctx: egui::Context,
    window: UVec2,
    steady: RefCell<Steady>,
    bundle: Bundle,
    settings: Settings,
    trouble: Option<String>,
    unsaved: Option<&'static str>,
    open: Option<Open>,
    view: ViewState,
    /// What it has in the world.
    character: Character,
    you: EntityId,
    hands: RefCell<Hands>,
    /// In seconds, for the hands.
    now: f64,
    pace: Option<Pace>,
    report: Option<String>,
    auto: bool,
    background: Backdrop,
}

/// The background that the renderer has, and how large it is.
#[derive(Debug, Default)]
struct Backdrop(RefCell<Option<([usize; 2], String)>>);

impl Backdrop {
    /// What the renderer does after a pass.
    fn follow(&self, ctx: &egui::Context) {
        match Skin::of(ctx).background_change() {
            None => {}
            Some(BackgroundChange::Gone) => *self.0.borrow_mut() = None,
            Some(BackgroundChange::New { name, size, rows }) => {
                let [width, height] = size.to_array().map(|side| side as usize);
                let rows: Vec<_> = rows.map(|row| row.len()).collect();
                assert_eq!(rows, vec![width; height], "{name}");
                *self.0.borrow_mut() = Some(([width, height], name));
            }
        }
    }

    fn shown(&self) -> Option<([usize; 2], String)> {
        self.0.borrow().clone()
    }
}

/// What one pass has painted.
struct Painted {
    /// Every rectangle that is not empty.
    rects: Vec<Rect>,
    texts: Vec<(String, Rect)>,
    /// Of every text in `texts`.
    colours: Vec<Color32>,
    quads: Vec<Quad>,
    asked: Option<ClientMsg>,
    change: Option<Change>,
    press: Option<Press>,
    columns: [f32; 2],
    cursor: egui::CursorIcon,
    /// The size of the picture that is the cursor.
    cursor_size: Option<[u16; 2]>,
}

/// A part of a texture, and where it is drawn, both in pixels.
#[derive(Debug, Clone, PartialEq)]
struct Quad {
    texture: String,
    from: Rect,
    to: Rect,
}

impl Stage {
    fn new(view: ViewState) -> Self {
        let ctx = egui::Context::default();
        set_style(&ctx);
        let bundle = bundle();
        let (class, def) = bundle.content.classes.first_key_value().unwrap();
        Self {
            ctx,
            window: uvec2(1280, 720),
            steady: RefCell::default(),
            character: Character::new(class.clone(), def, || 1),
            you: EntityId(1),
            hands: RefCell::default(),
            now: 0.0,
            bundle,
            settings: Settings::default(),
            trouble: None,
            unsaved: None,
            open: None,
            view,
            pace: None,
            report: None,
            auto: false,
            background: Backdrop::default(),
        }
    }

    fn field(&self) -> Rect {
        field(viewport(self.window))
    }

    fn pass(&self, events: Vec<Event>) -> Painted {
        let mut input = RawInput {
            // How large it is follows from the window.
            screen_rect: Some(Rect::ZERO),
            max_texture_side: Some(8192),
            events,
            ..Default::default()
        };
        let fit = Fit::new(self.window, self.window);
        let mut steady = self.steady.borrow_mut();
        let scale = steady.prepare(&self.ctx, &mut input, fit, SCALE_FACTOR);
        let map = match self.view.world {
            WorldKind::Town => "town",
            WorldKind::Arena => "arena",
            WorldKind::Attic => "attic",
        };
        let things = Things {
            you: self.you,
            character: &self.character,
            bag: nearest_bag(&self.view),
            content: &self.bundle.content,
        };
        let things = (self.view.screen == Screen::World).then_some(things);
        self.hands.borrow_mut().go_on(self.now, things, &self.view);
        let shown = Shown {
            view: &self.view,
            bundle: Some(&self.bundle),
            map: self.bundle.maps.get(map),
            things,
            hands: &self.hands.borrow(),
            settings: &self.settings,
            trouble: self.trouble.as_deref(),
            unsaved: self.unsaved,
            open: self.open,
            pace: self.pace,
            report: self.report.as_deref(),
            auto: self.auto,
        };
        let (mut asked, mut change, mut press, mut columns) = (None, None, None, [0.0; 2]);
        // It may be laid out twice.
        let output = self.ctx.run_ui(input, |ui| {
            let answer = show(ui, self.field(), &shown);
            columns = answer.columns;
            if let Some(request) = answer.request {
                assert_eq!(asked.replace(request), None, "asked twice");
            }
            if let Some(answer) = answer.change {
                assert_eq!(change.replace(answer), None, "changed twice");
            }
            if let Some(answer) = answer.press {
                assert_eq!(press.replace(answer), None, "pressed twice");
            }
        });
        self.background.follow(&self.ctx);
        let mut painted = Painted {
            rects: Vec::new(),
            texts: Vec::new(),
            colours: Vec::new(),
            quads: Vec::new(),
            asked,
            change,
            press,
            columns,
            cursor: output.platform_output.cursor_icon,
            cursor_size: output
                .platform_output
                .cursor_image
                .as_ref()
                .map(|image| image.size),
        };
        for clipped in &output.shapes {
            collect(&clipped.shape, clipped.clip_rect, &mut painted);
            self.quads(&clipped.shape, scale, &mut painted.quads);
        }
        output.drop_without_applying_deltas();
        painted
    }

    /// Those of all meshes in `shape`, drawn with `scale` pixels per point.
    fn quads(&self, shape: &Shape, scale: f32, quads: &mut Vec<Quad>) {
        let mesh = match shape {
            Shape::Vec(shapes) => {
                return shapes
                    .iter()
                    .for_each(|shape| self.quads(shape, scale, quads));
            }
            Shape::Mesh(mesh) => mesh,
            _ => return,
        };
        let texture = if mesh.texture_id == BACKGROUND_ID {
            self.background.shown()
        } else {
            let textures = self.ctx.tex_manager();
            let textures = textures.read();
            let texture = textures.meta(mesh.texture_id);
            texture.map(|texture| (texture.resolution, texture.name.clone()))
        };
        let (size, name) = texture.expect("a texture that is gone");
        let [width, height] = size.map(|side| side as f32);
        for corners in mesh.vertices.chunks(4) {
            let (min, max) = (corners[0], corners[3]);
            let pixel = |uv: Pos2| Pos2::new(uv.x * width, uv.y * height);
            quads.push(Quad {
                texture: name.clone(),
                from: Rect::from_min_max(pixel(min.uv), pixel(max.uv)),
                to: Rect::from_min_max(min.pos * scale, max.pos * scale),
            });
        }
    }

    /// How many textures there are, without the one for text.
    fn textures(&self) -> usize {
        let textures = self.ctx.tex_manager();
        let textures = textures.read();
        let own = textures
            .allocated()
            .filter(|(id, _)| **id != TextureId::default());
        own.count()
    }

    /// All textures of egui, and how large each is.
    fn made(&self) -> Vec<(TextureId, [usize; 2])> {
        let textures = self.ctx.tex_manager();
        let textures = textures.read();
        let all = textures.allocated();
        let mut all: Vec<_> = all.map(|(id, meta)| (*id, meta.resolution)).collect();
        all.sort_unstable();
        all
    }

    /// Everything is made for the present size of the window by then.
    fn settled(&self) -> Painted {
        for _ in 0..REST {
            self.pass(Vec::new());
        }
        self.pass(Vec::new())
    }

    fn click(&self, text: &str) -> Option<ClientMsg> {
        let clicked = self.click_at(self.settled().find(text).center());
        assert_eq!(clicked.change, None);
        clicked.asked
    }

    /// The same for what the game itself has to do.
    fn change(&self, text: &str) -> Option<Change> {
        let clicked = self.click_at(self.settled().find(text).center());
        assert_eq!(clicked.asked, None);
        clicked.change
    }

    /// So long that the next click is not a double one.
    fn wait(&self) {
        for _ in 0..40 {
            self.pass(Vec::new());
        }
    }

    fn click_at(&self, pos: Pos2) -> Painted {
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.pass(vec![Event::PointerMoved(pos)]);
        let pressed = self.pass(vec![button(true)]);
        assert_eq!((pressed.asked, pressed.change), (None, None));
        self.pass(vec![button(false)])
    }

    /// With the mouse on the last picture of that name.
    fn point_at(&self, picture: &str) -> Painted {
        let place = self.settled().picture(picture) / viewport(self.window).scale;
        self.pass(vec![Event::PointerMoved(place.center())]);
        self.settled()
    }

    /// Whether a click there would be for the interface.
    fn covers(&self, pos: Pos2) -> bool {
        let viewport = viewport(self.window);
        let point = pos - field(viewport).center();
        covers(&self.ctx, viewport, vec2(point.x, point.y))
    }

    fn enter(&self) -> Option<ClientMsg> {
        self.settled();
        let asked = self.pass(vec![key(Key::Enter, true)]).asked;
        assert_eq!(self.pass(vec![key(Key::Enter, false)]).asked, None);
        asked
    }
}

/// egui finds out by itself whether it is a repeat.
fn key(key: Key, pressed: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

fn collect(shape: &Shape, clip: Rect, painted: &mut Painted) {
    if let Shape::Vec(shapes) = shape {
        for shape in shapes {
            collect(shape, clip, painted);
        }
        return;
    }
    let rect = shape.visual_bounding_rect().intersect(clip);
    if rect.is_positive() {
        painted.rects.push(rect);
        if let Shape::Text(text) = shape {
            painted.texts.push((text.galley.text().to_owned(), rect));
            let sections = &text.galley.job.sections;
            painted.colours.push(sections[0].format.color);
        }
    }
}

impl Painted {
    /// What the cards and buttons look like, from top to bottom.
    fn looks(&self) -> Vec<&str> {
        let names = self.quads.iter().map(|quad| &*quad.texture);
        let mut names: Vec<&str> = names
            .filter(|name| name.starts_with("button") || name.starts_with("card"))
            .collect();
        names.dedup();
        names
    }

    fn text(&self) -> String {
        let texts: Vec<&str> = self.texts.iter().map(|(text, _)| &**text).collect();
        texts.join("\n")
    }

    /// Where the last picture of that name is, in pixels.
    fn picture(&self, name: &str) -> Rect {
        let quad = self.quads.iter().rfind(|quad| quad.texture == name);
        quad.unwrap_or_else(|| panic!("no picture of {name}")).to
    }

    fn colour(&self, wanted: &str) -> Color32 {
        self.find(wanted);
        let mut texts = self.texts.iter();
        self.colours[texts.position(|(text, _)| text == wanted).unwrap()]
    }

    fn find(&self, wanted: &str) -> Rect {
        let found = self.texts.iter().find(|(text, _)| text == wanted);
        found
            .unwrap_or_else(|| panic!("no {wanted:?} in\n{}", self.text()))
            .1
    }
}

#[track_caller]
fn assert_says(painted: &Painted, wanted: &[&str]) {
    let text = painted.text();
    for wanted in wanted {
        assert!(text.contains(wanted), "no {wanted:?} in\n{text}");
    }
}

fn world(kind: WorldKind, pos: Vec2) -> ViewState {
    let mut view = ViewState {
        screen: Screen::World,
        world: kind,
        ..ViewState::default()
    };
    view.me.class = ClassId("soldier".to_owned());
    view.me.pos = pos;
    (view.me.hp, view.me.max_hp) = (130.2, 200.0);
    (view.me.mp, view.me.max_mp) = (80.9, 100.0);
    view.me.heals = 2;
    view
}

fn soldier(id: i64, rounds_cleared: u32) -> CharacterSummary {
    let def = &bundle().content.classes[&ClassId("soldier".to_owned())];
    CharacterSummary {
        id,
        class: ClassId("soldier".to_owned()),
        base: def.base,
        gear: Default::default(),
        rounds_cleared,
    }
}

fn characters(list: Vec<CharacterSummary>) -> Stage {
    Stage::new(ViewState {
        screen: Screen::Characters(list),
        ..ViewState::default()
    })
}

// --- Beside the fight ------------------------------------------------------------------------------

/// Everything the columns can hold at once.
fn full(kind: WorldKind) -> Stage {
    let mut view = world(kind, vec2(20.0, 15.0));
    if kind == WorldKind::Arena {
        let fights = phases().into_iter().map(|(view, _)| view);
        let fight = fights.max_by_key(|view| view.enemies.len());
        view = fight.expect("there are phases");
    }
    view.loot = vec![things::heap(view.me.pos)];
    view.bad_link = true;
    view.notice = Some(protocol::Notice::SaveFailed.text().to_owned());
    view.rtt_ms = 1234.5;
    view.slack = -120;
    view.bullets = vec![
        BulletView {
            sprite: String::new(),
            pos: Vec2::ZERO,
            hostile: true,
            mine: false,
        };
        2345
    ];
    let mut stage = Stage::new(view);
    stage.auto = true;
    stage.character = things::rich();
    stage.pace = Some(Pace {
        per_second: 119.7,
        mean: 1.25,
        worst: 1016.4,
    });
    stage.report = Some(
        "Замер: 60.0 с, 7182 кадров, 119.7 в секунду.\n\
         Пропущено кадров: 10.5 %.\n\
         Между кадрами: 99 % до 116.7 мс, самое долгое 1016.4 мс.\n\
         Работа над кадром: 99 % до 116.4 мс, самая долгая 1016.4 мс."
            .to_owned(),
    );
    stage
}

#[test]
fn panels_stay_out_of_the_fight() {
    for window in [
        uvec2(640, 360),
        uvec2(1280, 720),
        uvec2(1500, 900),
        uvec2(1512, 945),
        uvec2(1920, 1080),
        uvec2(1024, 768),
        uvec2(2560, 1376),
        uvec2(2560, 1440),
        uvec2(3440, 1440),
        // With bars.
        uvec2(3840, 1080),
        uvec2(1000, 1400),
    ] {
        // With the list of the keys, with a thing under the mouse, and with the report.
        for (kind, pointed, report) in [WorldKind::Town, WorldKind::Arena, WorldKind::Attic]
            .into_iter()
            .flat_map(|kind| {
                [
                    (kind, false, false),
                    (kind, true, false),
                    (kind, false, true),
                ]
            })
        {
            let mut stage = full(kind);
            stage.window = window;
            stage.report = stage.report.filter(|_| report);
            let field = stage.field();
            let mut painted = stage.settled();
            for thing in ["musket_t4", "pot_wis", "ring_t3", "armor_t4"] {
                assert!(painted.quads.iter().any(|quad| quad.texture == thing));
            }
            if pointed {
                painted = stage.point_at("musket_t4");
                painted.find("Гвардейский мушкет");
            }
            assert!(painted.rects.len() > 20, "the panels are missing");
            // They stand in the upper corners, to the last pixel.
            let origin = viewport(window).origin.as_vec2();
            let frames = painted.quads.iter().filter(|quad| quad.texture == "panel");
            let frames = frames.fold(Rect::NOTHING, |all, quad| all.union(quad.to));
            let corners = [
                (frames.left(), origin.x),
                (frames.top(), origin.y),
                (frames.right(), window.x as f32 - origin.x),
            ];
            for (side, expected) in corners {
                assert!((side - expected).abs() < 0.01, "{frames} in {window}");
            }
            // What is below the window is not among the rectangles.
            let height = painted.columns[0];
            assert!(height <= 360.0, "{height} in {window}");
            for rect in painted.rects {
                for sight in [Sight::Ahead, Sight::Centered] {
                    let place = sight.place();
                    let player = field.center() + egui::vec2(place.x, place.y);
                    let distance = rect.distance_to_pos(player);
                    assert!(distance >= FIGHT, "{rect} in {window} is {distance} away");
                }
                let left = rect.right() <= field.left() + 130.5;
                let right = rect.left() >= field.right() - 130.5;
                assert!(left || right, "{rect} in {window} is not in a column");
                assert!(field.expand(0.5).contains_rect(rect), "{rect} in {window}");
            }
        }
    }
}

#[test]
fn long_names_of_keys_stay_in_the_column() {
    let mut stage = full(WorldKind::Town);
    stage.report = None;
    for (command, key) in [
        (Command::Up, KeyCode::ArrowUp),
        (Command::Left, KeyCode::ArrowLeft),
        (Command::Down, KeyCode::ArrowDown),
        (Command::Right, KeyCode::ArrowRight),
        (Command::TurnLeft, KeyCode::BracketLeft),
        (Command::TurnRight, KeyCode::BracketRight),
        (Command::Ability, KeyCode::ControlRight),
        (Command::TakeAll, KeyCode::NumpadBackspace),
    ] {
        stage.settings.keys.insert(command, key.into());
    }
    let painted = stage.settled();
    for arrow in ["↑", "←", "↓", "→"] {
        painted.find(arrow);
    }
    let font = egui::FontId::new(7.5, bold());
    assert!(stage.ctx.fonts_mut(|fonts| fonts.has_glyphs(&font, "↑←↓→")));
    let field = stage.field();
    for rect in painted.rects {
        let left = rect.right() <= field.left() + 130.5;
        let right = rect.left() >= field.right() - 130.5;
        assert!(left || right, "{rect} is not in a column");
        assert!(field.expand(0.5).contains_rect(rect), "{rect}");
    }
}

/// Regression guard: a name that did not fit beside the tea was drawn over it.
#[test]
fn a_long_key_leaves_the_tea_in_sight() {
    for key in [
        KeyCode::KeyF,
        KeyCode::Space,
        KeyCode::ControlRight,
        KeyCode::NumpadMultiply,
        KeyCode::MediaTrackPrevious,
    ] {
        let mut stage = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
        stage.view.me.heals = 12;
        stage.settings.keys.insert(Command::Heal, key.into());
        let painted = stage.settled();
        let scale = viewport(stage.window).scale;
        let count = painted.find("Чай × 12") * scale;
        let mut quads = painted.quads.iter();
        let cup = quads.find(|quad| quad.texture == "heal").unwrap().to;
        let beside: Vec<_> = painted
            .quads
            .iter()
            .filter(|quad| quad.texture == "key" && quad.to.x_range().max < 130.0 * scale)
            .filter(|quad| quad.to.y_range().contains(cup.center().y))
            .collect();
        assert!(!beside.is_empty(), "{key:?} is missing");
        for quad in beside {
            assert!(quad.to.left() >= count.right(), "{key:?} covers the tea");
        }
        assert!(cup.right() <= count.left());
    }
    // The list of the keys has the whole name.
    let mut stage = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    let keys = &mut stage.settings.keys;
    keys.insert(Command::Heal, KeyCode::NumpadBackspace.into());
    let painted = stage.settled();
    let names = painted.texts.iter();
    let names = names.filter(|(text, _)| text == "NumpadBackspace");
    let widths: Vec<f32> = names.map(|(_, rect)| rect.width()).collect();
    let font = egui::FontId::new(7.5, bold());
    let whole = stage.ctx.fonts_mut(|fonts| {
        let name = "NumpadBackspace".to_owned();
        fonts.layout_no_wrap(name, font, TEXT).size().x
    });
    let [cut, full] = widths[..] else {
        panic!("{widths:?}")
    };
    assert!((full - whole).abs() < 2.0, "{full} of {whole}");
    assert!(cut < full - 2.0, "{cut} of {whole}");
}

#[test]
fn the_left_column_tells_of_the_character_and_the_place() {
    let town = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0))).settled();
    let hint = "Чтобы войти в дверцу, подойдите к ней и нажмите X";
    assert_says(
        &town,
        &[
            "Солдатик",
            "131/200",
            "80/100",
            "Чай × 2",
            "Кукольный дом",
            hint,
        ],
    );
    town.find("F");
    let by_portal = Stage::new(world(WorldKind::Town, vec2(23.9, 11.75))).settled();
    assert_says(&by_portal, &["выйти на ковёр"]);
    by_portal.find("X");
    assert!(!by_portal.text().contains("подойдите"));
    let by_attic = Stage::new(world(WorldKind::Town, vec2(20.25, 11.25))).settled();
    assert_says(&by_attic, &["подняться на чердак"]);
    by_attic.find("X");
    assert!(!by_attic.text().contains("выйти на ковёр"));
    let arena = Stage::new(world(WorldKind::Arena, vec2(20.0, 20.0))).settled();
    assert_says(&arena, &["Ковёр", "вернуться домой"]);
    arena.find("R");
    // Of a boss and its round there is nothing to tell.
    let attic = Stage::new(world(WorldKind::Attic, vec2(20.0, 20.0))).settled();
    assert_says(&attic, &["Чердак", "вернуться домой"]);
    attic.find("R");
    for other in ["Ковёр", "Круг", "Босс"] {
        assert!(!attic.text().contains(other), "{other}");
    }
}

/// Regression guard: only the doors of the town told of their key.
#[test]
fn the_doors_of_the_attic_tell_of_their_key_too() {
    let mut stage = without_hints(WorldKind::Attic);
    let doors = stage.bundle.maps["attic"].portals.clone();
    assert!(!doors.is_empty());
    for door in doors {
        stage.view.me.pos = door.centre;
        let at_the_door = stage.settled();
        assert_says(&at_the_door, &["Чердак", "вернуться домой"]);
        at_the_door.find("X");
        // A step away from it there is only the key that works anywhere.
        stage.view.me.pos = door.centre + vec2(0.0, door.radius + 0.1);
        let beside = stage.settled();
        beside.find("R");
        assert!(!beside.texts.iter().any(|(text, _)| text == "X"));
    }
}

/// Regression guard: where there are several doors, the key was said to lead to the rug.
#[test]
fn the_key_of_the_doors_is_told_for_all_of_them() {
    let keys = right(&Stage::new(world(WorldKind::Town, vec2(20.0, 15.0))));
    let row = keys.iter().position(|text| text == "в дверцу");
    assert_eq!(row.map(|row| keys[row - 1].as_str()), Some("X"), "{keys:?}");
}

/// How the arena looks in every phase, with the texts that belong to it.
fn phases() -> Vec<(ViewState, Vec<&'static str>)> {
    let boss = |hp| EnemyView {
        kind: EnemyDefId("windup_mouse".to_owned()),
        pos: vec2(20.0, 15.0),
        pose: String::new(),
        hp,
        boss: true,
        warning: None,
        reaches: false,
    };
    let countdown = |round| ArenaPhase::Countdown {
        round,
        boss_at: vec2(20.0, 15.0),
        until: 1000,
    };
    let fight = |round| ArenaPhase::Fight {
        round,
        boss: EntityId(900),
    };
    let loot = |round| ArenaPhase::Loot { round, until: 1000 };
    let cases = [
        (
            countdown(1),
            0,
            None,
            vec!["Круг 1, заход 1", "Заводная мышь", "Появится через 4 с"],
        ),
        // The boss is there a little sooner than the news of the fight.
        (
            countdown(1),
            0,
            Some(1.0),
            vec!["Круг 1, заход 1", "Заводная мышь", "100%"],
        ),
        (
            fight(1),
            1,
            Some(0.4152),
            vec!["Круг 1, заход 2", "Заводная мышь", "42%"],
        ),
        (
            loot(1),
            11,
            None,
            vec!["Круг 1, заход 12", "Круг пройден", "Следующий через 4 с"],
        ),
        (
            loot(3),
            11,
            None,
            vec!["Круг 3, заход 12", "Круг пройден", "Новый заход через 4 с"],
        ),
        // For a moment after the content has changed, a round may be one that it does not have.
        (
            countdown(200),
            0,
            None,
            vec!["Круг 200, заход 1", "Босс", "Появится через 4 с"],
        ),
        (loot(200), 0, None, vec!["Новый заход через 4 с"]),
        (loot(0), 0, None, vec!["Следующий через 4 с"]),
    ];
    let shown = cases.map(|(phase, lap, hp, texts)| {
        let mut view = world(WorldKind::Arena, vec2(20.0, 20.0));
        view.tick = 1000.0 - 3.5 * 60.0;
        view.phase = phase;
        view.lap = lap;
        view.enemies = hp.map(boss).into_iter().collect();
        (view, texts)
    });
    shown.into()
}

#[test]
fn the_left_column_tells_how_the_fight_stands() {
    for (view, texts) in phases() {
        let phase = view.phase;
        let fighting = !view.enemies.is_empty();
        let painted = Stage::new(view).settled();
        assert_says(&painted, &texts);
        assert_says(&painted, &["вернуться домой"]);
        let bar = painted.quads.iter().any(|quad| quad.texture == "bar_boss");
        assert_eq!(bar, fighting, "{phase:?}");
        let counts = painted.text().contains("через");
        assert_eq!(counts, !fighting, "{phase:?}");
    }
}

/// The things of the player stand on the left, so the enemies have to come out on the right. There
/// are none in the town, where the list of the keys is longer.
#[test]
fn the_right_column_reaches_down_to_the_middle_on_the_rug_at_most() {
    for (view, _) in phases() {
        let phase = view.phase;
        let stage = Stage::new(view);
        let middle = stage.field().center();
        let rects = stage.settled().rects;
        let right: Vec<_> = rects.iter().filter(|r| r.left() > middle.x).collect();
        assert!(!right.is_empty());
        for rect in right {
            assert!(rect.bottom() <= middle.y, "{rect} in {phase:?}");
        }
    }
}

#[test]
fn from_the_town_there_is_a_way_back_to_the_characters() {
    let town = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    let painted = town.settled();
    // In the list of the keys, too.
    painted.find("Esc");
    painted.find("к персонажам");
    assert_eq!(town.click("К персонажам"), Some(ClientMsg::ToMenu));

    // On the rug, the way home comes first.
    let rug = Stage::new(world(WorldKind::Arena, vec2(20.0, 20.0))).settled();
    assert!(!rug.text().to_lowercase().contains("к персонажам"));
    assert!(!rug.text().contains("Esc"));
}

/// egui presses the button with the focus on Space, which is the volley.
#[test]
fn no_key_for_the_menus_presses_a_button_beside_the_field() {
    let stage = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    stage.settled();
    for pressed in [Key::Tab, Key::Space, Key::Tab, Key::Enter] {
        for down in [true, false] {
            let asked = stage.pass(vec![key(pressed, down)]).asked;
            assert_eq!(asked, None, "{pressed:?}");
        }
    }
}

/// It stands where the list of the keys is, for the left column is full of things.
#[test]
fn the_right_column_shows_a_report_and_the_key_that_closes_it() {
    let calm = Stage::new(world(WorldKind::Arena, vec2(20.0, 20.0))).settled();
    assert!(!calm.text().contains("убрать"));

    let mut stage = full(WorldKind::Arena);
    stage.settings.hints = false;
    stage.settled().find("убрать");
    stage.settings.hints = true;
    let painted = stage.settled();
    assert!(!painted.text().contains("ходить"));
    let report = painted.find(stage.report.as_deref().unwrap());
    let close = painted.find("убрать");
    let right = stage.field().right() - 130.5;
    assert!(report.left() >= right && close.left() >= right);
    let beside = |rect: &Rect| (rect.center().y - close.center().y).abs() < 2.0;
    let mut texts = painted.texts.iter();
    assert!(texts.any(|(text, rect)| text == "F3" && rect.right() < close.left() && beside(rect)));
}

#[test]
fn the_bars_are_as_full_as_the_player_is_well() {
    let widths = |hp: f32, mp: f32| {
        let mut view = world(WorldKind::Town, vec2(20.0, 15.0));
        (view.me.hp, view.me.mp) = (hp, mp);
        let painted = Stage::new(view).settled();
        let width = |name| {
            let quad = painted.quads.iter().find(|quad| quad.texture == name);
            quad.map_or(0.0, |quad| quad.to.width())
        };
        [width("bar_hp"), width("bar_mp")]
    };
    let full = widths(200.0, 100.0)[0];
    assert!(full > 100.0, "{full}");
    assert_eq!(widths(200.0, 100.0), [full, full]);
    assert_eq!(widths(100.0, 25.0), [full / 2.0, (full / 4.0).round()]);
    // Whoever is alive has a pixel left.
    assert_eq!(widths(0.1, 0.0), [1.0, 0.0]);
}

#[test]
fn the_right_column_tells_of_the_keys_and_of_trouble() {
    let mut stage = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    stage
        .settings
        .keys
        .insert(Command::Heal, KeyCode::Digit4.into());
    let calm = stage.settled();
    for key in ["W", "A", "S", "D", "Пробел", "Q", "E", "F3", "4"] {
        calm.find(key);
    }
    assert!(!calm.text().contains("Плохая связь"));
    assert!(!calm.text().contains("Кадров в секунду"));

    let mut trouble = full(WorldKind::Town);
    trouble.report = None;
    let trouble = trouble.settled();
    trouble.find("ходить");
    let notice = protocol::Notice::SaveFailed.text();
    assert_says(&trouble, &["Плохая связь", notice]);
    assert_says(
        &trouble,
        &[
            "Кадров в секунду: 120",
            "Кадр: 1.2 мс, худший 1016.4",
            "Задержка: 1234 мс",
            "Запас нажатий: -120",
            "Пуль: 2345",
        ],
    );
}

#[test]
fn the_cursor_is_a_crosshair_only_over_the_field() {
    let stage = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    let name = stage.settled().find("Солдатик").center();
    let at = |pos| {
        stage.pass(vec![Event::PointerMoved(pos)]);
        stage.pass(Vec::new()).cursor
    };
    assert_eq!(at(stage.field().center()), egui::CursorIcon::Crosshair);
    assert_eq!(at(name), egui::CursorIcon::Default);
    // The settings over the town are a menu, too.
    let open = settings(Place::Town, None);
    open.pass(vec![Event::PointerMoved(open.field().center())]);
    assert_eq!(open.settled().cursor, egui::CursorIcon::Default);
    let menu = characters(Vec::new());
    menu.pass(vec![Event::PointerMoved(menu.field().center())]);
    assert_eq!(menu.settled().cursor, egui::CursorIcon::Default);
}

#[test]
fn the_cursor_is_painted_and_grows_with_the_field() {
    let mut stage = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    for window in [uvec2(1280, 720), uvec2(1920, 1080), uvec2(1280, 720)] {
        stage.window = window;
        stage.settled();
        let mut scale = viewport(window).scale;
        // On a Mac, a pixel of a cursor is a point of the system.
        if cfg!(target_os = "macos") {
            scale /= SCALE_FACTOR as f32;
        }
        let size = |points: f32| Some([(points * scale).round() as u16; 2]);
        // Until the window rests, the cursor keeps its size.
        stage.settled();
        stage.pass(vec![Event::PointerMoved(stage.field().center())]);
        assert_eq!(stage.pass(Vec::new()).cursor_size, size(24.0));
        let name = stage.settled().find("Солдатик").center();
        stage.pass(vec![Event::PointerMoved(name)]);
        assert_eq!(stage.pass(Vec::new()).cursor_size, size(16.0));
    }
}

#[test]
fn a_click_on_a_panel_is_not_a_shot() {
    let stage = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    let name = stage.settled().find("Солдатик").center();
    let shoots_at = |pos| !stage.covers(pos);
    assert!(shoots_at(stage.field().center()));
    assert!(!shoots_at(name));
    assert!(!shoots_at(
        stage.field().right_top() + egui::vec2(-20.0, 20.0)
    ));
    // Below the panels there is the field again.
    assert!(shoots_at(
        stage.field().left_bottom() + egui::vec2(20.0, -5.0)
    ));

    // Regression guard: while any button was held, egui had no use for the mouse, and a click with
    // another one was for the game.
    let held = Event::PointerButton {
        pos: stage.field().center(),
        button: PointerButton::Secondary,
        pressed: true,
        modifiers: Modifiers::NONE,
    };
    stage.pass(vec![Event::PointerMoved(stage.field().center()), held]);
    stage.pass(vec![Event::PointerMoved(name)]);
    assert!(!shoots_at(name));
}

/// Regression guard: `egui_winit` keeps the mouse in points as they were when it moved. After a
/// change of the window, a click missed its button, and one on a column was a shot.
#[test]
fn a_click_hits_what_is_under_a_mouse_that_has_not_moved_since_the_window_changed() {
    for (from, to) in [
        (uvec2(1280, 720), uvec2(2560, 1376)),
        (uvec2(2560, 1376), uvec2(1024, 768)),
    ] {
        // Both while the edge of the window is being dragged and after that.
        for frames in [1, REST / 2, 2 * REST] {
            let kept = |stage: &mut Stage, text: &str| {
                stage.window = to;
                let pixel = stage.settled().find(text).center() * viewport(to).scale;
                stage.window = from;
                stage.settled();
                let kept = pixel / viewport(from).scale;
                stage.pass(vec![Event::PointerMoved(kept)]);
                stage.window = to;
                for _ in 0..frames {
                    stage.pass(Vec::new());
                }
                kept
            };
            let what = format!("{frames} frames after {from} became {to}");
            let mut stage = characters(vec![soldier(5, 0)]);
            let pos = kept(&mut stage, "Играть");
            let button = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            stage.pass(vec![button(true)]);
            let asked = stage.pass(vec![button(false)]).asked;
            assert_eq!(asked, Some(ClientMsg::Play { id: 5 }), "{what}");

            let mut stage = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
            let pos = kept(&mut stage, "Солдатик");
            // As the canvas does it, from the pixel where the mouse is.
            let pos = pos * viewport(from).scale / viewport(to).scale;
            assert!(stage.covers(pos), "{what}");
        }
    }
}

/// The arrow to the boss has to know what they cover.
#[test]
fn the_columns_tell_how_high_they_are() {
    for stage in [
        full(WorldKind::Town),
        full(WorldKind::Arena),
        Stage::new(world(WorldKind::Arena, vec2(20.0, 20.0))),
        without_hints(WorldKind::Town),
        without_hints(WorldKind::Arena),
    ] {
        let painted = stage.settled();
        let middle = stage.field().center().x;
        let scale = viewport(stage.window).scale;
        for (side, height) in [-1.0, 1.0].into_iter().zip(painted.columns) {
            let frames = painted.quads.iter().filter(|quad| quad.texture == "panel");
            let frames = frames.filter(|quad| (quad.to.center().x / scale - middle) * side > 0.0);
            let frame = frames.fold(Rect::NOTHING, |all, quad| all.union(quad.to));
            let there = if frame.is_positive() {
                frame.height()
            } else {
                0.0
            };
            let off = there / scale - height;
            assert!(off.abs() <= 1.0 / scale, "{height}, but {frame}");
        }
    }
    assert_eq!(characters(Vec::new()).settled().columns, [0.0; 2]);
}

/// The bot judges whether a fight is fair. So the columns cover as much for it as for a player.
#[test]
fn the_bot_knows_how_high_the_columns_are_in_a_fight() {
    let in_fight = |view: &ViewState| matches!(view.phase, ArenaPhase::Fight { .. });
    let mut views = phases().into_iter().map(|(view, _)| view);
    let fight = views.find(in_fight).unwrap();
    let mut stage = Stage::new(fight);
    stage.auto = true;
    let columns = stage.settled().columns;
    for (side, height) in [-1.0, 1.0].into_iter().zip(columns) {
        let sees = |y: f32| bot::on_screen(vec2(side * (HALF.x - 1.0), y - HALF.y), 0.0);
        let covered = (0..360).take_while(|y| !sees(*y as f32)).count() as f32;
        // To within the thickness of a frame.
        assert!((covered - height).abs() <= 4.0, "{covered}, but {height}");
    }
}

// --- Settings --------------------------------------------------------------------------------------

fn without_hints(kind: WorldKind) -> Stage {
    let mut stage = Stage::new(world(kind, vec2(20.0, 20.0)));
    stage.settings.hints = false;
    stage
}

/// The settings are open there.
fn settings(place: Place, choosing: Option<Command>) -> Stage {
    let mut stage = match place {
        Place::List => characters(vec![soldier(1, 0)]),
        Place::Town => Stage::new(world(WorldKind::Town, vec2(20.0, 15.0))),
    };
    let choosing = choosing.map(|command| Choosing {
        command,
        refused: false,
    });
    stage.open = Some(Open {
        place,
        page: Page::Keys,
        choosing,
    });
    stage
}

fn settings_at(place: Place, page: Page) -> Stage {
    let mut stage = settings(place, None);
    stage.open = stage.open.map(|open| Open { page, ..open });
    stage
}

/// What is said in the right column, from top to bottom.
fn right(stage: &Stage) -> Vec<String> {
    right_of(stage, stage.settled())
}

fn right_of(stage: &Stage, painted: Painted) -> Vec<String> {
    let edge = stage.field().right() - 130.5;
    let texts = painted.texts.into_iter();
    let right = texts.filter(|(_, rect)| rect.left() >= edge);
    right.map(|(text, _)| text).collect()
}

#[test]
fn hidden_hints_leave_one_line_in_the_town() {
    let mut town = without_hints(WorldKind::Town);
    assert_eq!(right(&town), ["H", "подсказки"]);
    let key = KeyCode::F1.into();
    town.settings.keys.insert(Command::Hints, key);
    assert_eq!(right(&town), ["F1", "подсказки"]);

    // On the rug there is nothing at all, and the place is free.
    let rug = without_hints(WorldKind::Arena);
    assert_eq!(right(&rug), [""; 0]);
    let painted = rug.settled();
    let half = rug.field().center().x;
    for rect in &painted.rects {
        assert!(rect.right() < half, "{rect} is on the right");
    }
    assert!(painted.columns[0] > 50.0);
    assert_eq!(painted.columns[1], 0.0);
    let corner = rug.field().right_top() + egui::vec2(-20.0, 20.0);
    assert!(!rug.covers(corner));
    assert_eq!(rug.click_at(corner).cursor, egui::CursorIcon::Crosshair);

    // Trouble is always told of, and so are the debug numbers.
    let notice = protocol::Notice::PortalTooFar.text();
    let unsaved = "Не удалось сохранить настройки";
    for mut stage in [town, rug] {
        let before = right(&stage);
        let and = |more: &str| [&before[..], &[more.to_owned()]].concat();
        stage.view.notice = Some(notice.to_owned());
        assert_eq!(right(&stage), and(notice));
        stage.view.notice = None;
        stage.unsaved = Some(unsaved);
        assert_eq!(right(&stage), and(unsaved));
        stage.unsaved = None;
        stage.view.bad_link = true;
        assert_eq!(right(&stage), and("Плохая связь"));
        stage.view.bad_link = false;
        stage.pace = full(WorldKind::Town).pace;
        assert_eq!(right(&stage).len(), before.len() + 5);
        // A line stands only between two things.
        let quads = stage.settled().quads;
        let edge = (stage.field().right() - 130.5) * viewport(stage.window).scale;
        let line = |quad: &&Quad| quad.texture == "divider" && quad.to.left() >= edge;
        let lines = quads.iter().filter(line).count() / 3;
        assert_eq!(lines, usize::from(!before.is_empty()));
    }
    // With the hints, the key that hides them is told in the town.
    let shown = right(&Stage::new(world(WorldKind::Town, vec2(20.0, 15.0))));
    assert!(shown.ends_with(&["H".to_owned(), "подсказки".to_owned()]));
}

/// On the rug, the list reaches the middle of the screen without it.
#[test]
fn the_key_to_the_sight_is_told_in_the_town() {
    let told = |kind| {
        let painted = Stage::new(world(kind, vec2(20.0, 15.0))).settled();
        let texts = painted.texts.iter();
        let words = ["C", "обзор"];
        texts
            .filter(|(text, _)| words.contains(&text.as_str()))
            .count()
    };
    assert_eq!(told(WorldKind::Town), 2);
    assert_eq!(told(WorldKind::Arena), 0);
}

/// Regression guard: a row of its own for it made the left column higher than the bot and the fight
/// reckon with.
#[test]
fn auto_fire_is_told_while_it_is_on() {
    for kind in [WorldKind::Town, WorldKind::Arena] {
        let mut stage = Stage::new(world(kind, vec2(20.0, 15.0)));
        let off = stage.settled();
        assert!(!off.texts.iter().any(|(text, _)| text == "авто"));
        stage.auto = true;
        let on = stage.settled();
        // Beside the name, in the left column.
        let name = on.find("Солдатик");
        let mark = on.find("авто");
        assert!(mark.left() > name.right() && mark.center().y > name.top());
        assert!(mark.center().y < name.bottom() && mark.right() < 131.0);
        assert_eq!(on.columns, off.columns, "{kind:?}");
    }
    // Its key is in the list.
    let town = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    let keys = right(&town);
    let row = keys.iter().position(|text| text == "стрелять, авто");
    assert_eq!(row.map(|row| keys[row - 1].as_str()), Some("I"), "{keys:?}");
}

/// Whoever does not turn the view is told of its keys only where they are chosen.
#[test]
fn keys_that_turn_the_view_are_told_only_if_they_do() {
    let words = ["Q", "E", "Z", "поворот вида", "вид прямо"];
    let told = |mut stage: Stage, turning| {
        stage.settings.turning = turning;
        let painted = stage.settled();
        let texts = painted.texts.iter();
        texts
            .filter(|(text, _)| words.contains(&text.as_str()))
            .count()
    };
    for kind in [WorldKind::Town, WorldKind::Arena] {
        let stage = || Stage::new(world(kind, vec2(20.0, 15.0)));
        assert_eq!(told(stage(), Turning::Steps), 5);
        assert_eq!(told(stage(), Turning::Smooth), 5);
        assert_eq!(told(stage(), Turning::Off), 0);
    }
    assert_eq!(told(settings(Place::List, None), Turning::Off), 3);
}

/// Neither the lists nor a sentence may name a key that does nothing any more.
#[test]
fn every_text_names_the_keys_that_are_chosen() {
    let numbers = [
        KeyCode::F11,
        KeyCode::Digit0,
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
        KeyCode::F6,
        KeyCode::F7,
        KeyCode::F8,
        KeyCode::F9,
        KeyCode::F10,
        KeyCode::F5,
    ];
    let usual = Settings::default().keys;
    let old = [
        "W",
        "A",
        "S",
        "D",
        "Пробел",
        "F",
        "X",
        "R",
        "Esc",
        "Q",
        "E",
        "Z",
        "F3",
        "ЛКМ",
        "H",
        "C",
        "G",
    ];
    let mut stages = screens();
    stages.push(without_hints(WorldKind::Town));
    stages.push(without_hints(WorldKind::Arena));
    let by_portal = world(WorldKind::Town, vec2(23.9, 11.75));
    stages.push(Stage::new(by_portal));
    for mut stage in stages {
        for (command, number) in usual.keys().zip(numbers) {
            stage.settings.keys.insert(*command, number.into());
        }
        let painted = stage.settled();
        for (text, _) in &painted.texts {
            for word in text.split([' ', ',', '.', '\n']) {
                // It is the way out of the settings, whatever the keys are.
                if word == "Esc" && text.contains("Esc – отмена") {
                    continue;
                }
                assert!(!old.contains(&word), "{word} in {text:?}");
            }
        }
        let left_button = painted.quads.iter().any(|q| q.texture == "mouse_left");
        assert!(!left_button, "the left button does nothing");
    }

    let mut town = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    let right_button = Binding::Mouse(MouseKey::Right);
    town.settings.bind(Command::Portal, right_button);
    assert_says(&town.settled(), &["подойдите к ней и нажмите ПКМ"]);
}

#[test]
fn keys_have_short_names() {
    let mut stage = settings(Place::List, None);
    let mouse = Binding::Mouse;
    for (binding, name) in [
        (KeyCode::KeyJ.into(), "J"),
        (KeyCode::Digit5.into(), "5"),
        (KeyCode::Space.into(), "Пробел"),
        (KeyCode::Enter.into(), "Ввод"),
        (KeyCode::ArrowLeft.into(), "←"),
        (KeyCode::BracketLeft.into(), "["),
        (KeyCode::IntlBackslash.into(), "§"),
        (KeyCode::Semicolon.into(), ";"),
        (KeyCode::ShiftLeft.into(), "Л. Shift"),
        (KeyCode::ControlRight.into(), "П. Ctrl"),
        (KeyCode::Numpad7.into(), "Num 7"),
        (KeyCode::NumpadEnter.into(), "Num Ввод"),
        (KeyCode::F12.into(), "F12"),
        (mouse(MouseKey::Left), "ЛКМ"),
        (mouse(MouseKey::Right), "ПКМ"),
        (mouse(MouseKey::Middle), "СКМ"),
        (mouse(MouseKey::Back), "Мышь 4"),
        (mouse(MouseKey::Forward), "Мышь 5"),
    ] {
        stage.settings.reset_keys();
        stage.settings.bind(Command::Heal, binding);
        // On the piece of its row.
        let painted = stage.settled();
        let row = painted.find("Лечиться").center().y;
        let mut names = painted.texts.iter();
        let beside = |rect: &Rect| (rect.center().y - row).abs() < 3.0;
        let found = names.any(|(text, rect)| text == name && beside(rect));
        assert!(found, "no {name} in {}", painted.text());
    }
}

const PLACES: [Place; 2] = [Place::List, Place::Town];

#[test]
fn every_command_but_the_way_to_the_characters_has_a_row() {
    let stage = settings(Place::List, None);
    let rows = [
        ("W", Command::Up),
        ("S", Command::Down),
        ("A", Command::Left),
        ("D", Command::Right),
        ("ЛКМ", Command::Shoot),
        ("I", Command::AutoFire),
        ("Пробел", Command::Ability),
        ("F", Command::Heal),
        ("X", Command::Portal),
        ("R", Command::Escape),
        ("Q", Command::TurnLeft),
        ("E", Command::TurnRight),
        ("Z", Command::ResetView),
        ("H", Command::Hints),
        ("C", Command::Sight),
        ("G", Command::TakeAll),
        ("F3", Command::Debug),
    ];
    for (key, command) in rows {
        assert_eq!(stage.change(key), Some(Change::Choose(command)), "{key}");
    }
    let mut all: Vec<Command> = rows.map(|(_, command)| command).into();
    all.push(Command::Menu);
    all.sort_unstable();
    let commands: Vec<Command> = Settings::default().keys.into_keys().collect();
    assert_eq!(all, commands);
}

/// Regression guard: in a file, `Menu` can have any key. Another command can take that one, so it
/// does change.
#[test]
fn only_a_key_that_never_changes_is_said_to() {
    let mut stage = settings(Place::List, None);
    let row = |stage: &Stage, key: &str| {
        let painted = stage.settled();
        let height = painted.find(key).center().y;
        let mut texts = painted.texts.into_iter();
        let what = texts.find(|(text, rect)| {
            let beside = (rect.center().y - height).abs() < 3.0;
            beside && text.starts_with("к персонажам")
        });
        what.expect("nothing about the characters").0
    };
    assert_eq!(row(&stage, "Esc"), "к персонажам, не меняется");
    let key = KeyCode::KeyM.into();
    stage.settings.keys.insert(Command::Menu, key);
    assert_eq!(row(&stage, "M"), "к персонажам");
    stage.settings.bind(Command::Heal, key);
    assert_eq!(row(&stage, "F"), "к персонажам");
}

#[test]
fn the_left_button_works_the_settings_and_can_be_chosen() {
    for place in PLACES {
        let calm = settings(place, None);
        let choosing = settings(place, Some(Command::Heal));
        for stage in [&calm, &choosing] {
            assert_eq!(stage.change("Готово"), Some(Change::Close));
            assert_eq!(stage.change("Вернуть обычные"), Some(Change::ResetKeys));
            assert_eq!(stage.change("Вид"), Some(Change::Page(Page::View)));
            assert_eq!(stage.change("Звук"), Some(Change::Page(Page::Sound)));
            let portal = Change::Choose(Command::Portal);
            assert_eq!(stage.change("Войти в дверцу"), Some(portal));
        }
        // On the row that waits, it is the button itself.
        let left = Change::Bind(Command::Heal, Binding::Mouse(MouseKey::Left));
        choosing.wait();
        assert_eq!(choosing.change("Лечиться"), Some(left));
    }
}

#[test]
fn every_choice_about_the_view_is_on_its_page() {
    for place in PLACES {
        let stage = settings_at(place, Page::View);
        for (text, change) in [
            ("Кнопки", Change::Page(Page::Keys)),
            ("Показать", Change::Hints(true)),
            ("Скрыть", Change::Hints(false)),
            ("Здоровье и мана", Change::Bars(Bars::HealthAndMana)),
            ("Только здоровье", Change::Bars(Bars::Health)),
            ("Не показывать", Change::Bars(Bars::Hidden)),
            ("Дальше вперёд", Change::Sight(Sight::Ahead)),
            ("По центру", Change::Sight(Sight::Centered)),
            ("Шагами", Change::Turning(Turning::Steps)),
            ("Плавно", Change::Turning(Turning::Smooth)),
            ("Не вращать", Change::Turning(Turning::Off)),
            ("Готово", Change::Close),
        ] {
            assert_eq!(stage.change(text), Some(change), "{text}");
        }
        assert!(!stage.settled().text().contains("Лечиться"));
        let keys = settings(place, None).settled();
        assert!(!keys.text().contains("Здоровье и мана"));
        assert!(!keys.text().contains("Подсказки справа"));
    }
}

#[test]
fn every_volume_has_its_own_buttons() {
    for place in PLACES {
        let mut stage = settings_at(place, Page::Sound);
        stage.settings.volume = Volume {
            all: 75,
            effects: 25,
        };
        let painted = stage.settled();
        for (what, text, all, effects) in [
            ("Общая громкость", "Выкл", 0, 25),
            ("Общая громкость", "50", 50, 25),
            ("Общая громкость", "100", 100, 25),
            ("Эффекты", "Выкл", 75, 0),
            ("Эффекты", "75", 75, 75),
            ("Эффекты", "100", 75, 100),
        ] {
            let label = painted.find(what).bottom();
            let mut buttons = painted.texts.iter();
            let button = buttons.find(|(t, rect)| t == text && rect.top() >= label);
            let button = button.expect("no such button").1.center();
            let change = stage.click_at(button).change;
            let expected = Change::Volume(Volume { all, effects });
            assert_eq!(change, Some(expected), "{what}: {text}");
        }
    }
}

/// Whoever goes from one page to the other and back does not have to look for the button.
#[test]
fn all_pages_are_equally_high() {
    for place in PLACES {
        for window in [uvec2(1280, 720), uvec2(2560, 1376), uvec2(1024, 768)] {
            let find = |mut stage: Stage| {
                stage.window = window;
                let painted = stage.settled();
                ["Кнопки", "Вид", "Звук", "Готово"].map(|text| painted.find(text))
            };
            let keys = find(settings(place, None));
            for page in [Page::View, Page::Sound] {
                assert_eq!(find(settings_at(place, page)), keys, "{page:?}, {window}");
            }
        }
    }
}

/// Regression guard: whoever clicked beside the row to be rid of the question had given away the
/// button that shoots.
#[test]
fn a_click_beside_the_row_cancels_the_choice() {
    for place in PLACES {
        let calm = settings(place, None);
        let choosing = settings(place, Some(Command::Heal));
        let outside = choosing.field().left_bottom() + egui::vec2(20.0, -5.0);
        // On the panel, where there is nothing to click.
        let on_panel = choosing.settled().find("Настройки").center();
        for free in [outside, on_panel] {
            // Also with a click that follows another one quickly.
            for click in 0..3 {
                let change = choosing.click_at(free).change;
                assert_eq!(change, Some(Change::Cancel), "click {click} at {free}");
            }
            choosing.wait();
            assert_eq!(calm.click_at(free).change, None);
            calm.wait();
        }
    }
}

/// The first click would open the choice, and the second one would take the left button away from
/// shooting, without a word.
#[test]
fn a_double_click_on_a_row_does_not_choose_the_left_button() {
    let mut stage = settings(Place::List, None);
    let row = stage.settled().find("Лечиться").center();
    let choose = Some(Change::Choose(Command::Heal));
    assert_eq!(stage.click_at(row).change, choose);
    stage.open = settings(Place::List, Some(Command::Heal)).open;
    for click in 2..=4 {
        // It still waits.
        assert_eq!(stage.click_at(row).change, choose, "click {click}");
    }
    stage.wait();
    let left = Change::Bind(Command::Heal, Binding::Mouse(MouseKey::Left));
    assert_eq!(stage.click_at(row).change, Some(left));
}

#[test]
fn whoever_chooses_a_key_is_told_how() {
    let stage = settings(Place::List, None);
    assert_says(&stage.settled(), &["щёлкните"]);
    let mut stage = settings(Place::List, Some(Command::Heal));
    let waiting = stage.settled();
    assert_says(&waiting, &["Esc – отмена"]);
    assert!(!waiting.text().contains("Не подходит"));
    let row = waiting.find("Лечиться").center().y;
    stage.open = stage.open.map(|open| Open {
        choosing: Some(Choosing {
            command: Command::Heal,
            refused: true,
        }),
        ..open
    });
    let refused = stage.settled().find("Не подходит").center().y;
    assert!((refused - row).abs() < 3.0, "not in the row");
}

/// Regression guard: with the settings open, Space and Enter are keys to choose. egui would press
/// the button with the focus.
#[test]
fn no_key_presses_anything_in_the_settings() {
    for place in PLACES {
        for choosing in [None, Some(Command::Heal)] {
            let stage = settings(place, choosing);
            stage.settled();
            for pressed in [Key::Tab, Key::Space, Key::Tab, Key::Enter] {
                for down in [true, false] {
                    let painted = stage.pass(vec![key(pressed, down)]);
                    assert_eq!((painted.asked, painted.change), (None, None));
                }
            }
        }
    }
}

/// As long as they are open, the town is only a picture.
#[test]
fn the_settings_leave_nothing_else_to_click() {
    let stage = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    assert_eq!(stage.change("Настройки"), Some(Change::Open));
    let list = characters(vec![soldier(1, 0)]);
    assert_eq!(list.change("Настройки"), Some(Change::Open));

    let stage = settings(Place::Town, None);
    let painted = stage.settled();
    // The columns are still there.
    painted.find("Кукольный дом");
    assert_eq!(stage.click("К персонажам"), None);
    let field = stage.field();
    let free = field.left_bottom() + egui::vec2(20.0, -5.0);
    for pos in [free, field.center(), painted.find("Солдатик").center()] {
        let cursor = stage.click_at(pos).cursor;
        assert_eq!(cursor, egui::CursorIcon::Default, "{pos}");
    }
    assert!(
        !settings(Place::List, None)
            .settled()
            .text()
            .contains("Играть")
    );
}

#[test]
fn the_settings_fit_between_the_columns() {
    for window in [
        uvec2(640, 360),
        uvec2(1280, 720),
        uvec2(1024, 768),
        uvec2(2560, 1376),
        uvec2(3840, 1080),
        uvec2(1000, 1400),
    ] {
        for (place, page) in PLACES
            .into_iter()
            .flat_map(|place| [Page::Keys, Page::View, Page::Sound].map(|page| (place, page)))
        {
            let mut stage = match page {
                Page::Keys => settings(place, Some(Command::Heal)),
                Page::View | Page::Sound => settings_at(place, page),
            };
            stage.window = window;
            stage.unsaved = Some("Не удалось сохранить настройки. После выхода вернутся прежние");
            for (command, key) in [
                (Command::Up, KeyCode::NumpadBackspace),
                (Command::Portal, KeyCode::NumpadEnter),
                (Command::TurnLeft, KeyCode::ControlLeft),
                (Command::Shoot, KeyCode::NumpadMemorySubtract),
            ] {
                stage.settings.bind(command, key.into());
            }
            let painted = stage.settled();
            assert_says(&painted, &["Не удалось сохранить настройки"]);
            let field = stage.field();
            let (left, right) = match place {
                Place::List => (field.left(), field.right()),
                Place::Town => (field.left() + 130.0, field.right() - 130.0),
            };
            let scale = viewport(window).scale;
            let panels = painted.quads.iter().filter(|quad| quad.texture == "panel");
            let panel = panels
                .map(|quad| quad.to / scale)
                .filter(|rect| rect.left() > left - 0.5 && rect.right() < right + 0.5)
                .fold(Rect::NOTHING, Rect::union);
            assert!(
                field.expand(0.5).contains_rect(panel),
                "{panel} in {window}"
            );
            assert!(panel.width() > 300.0, "{panel} in {window}");
            for (text, rect) in &painted.texts {
                let column = rect.right() < left + 0.5 || rect.left() > right - 0.5;
                let inside = panel.contains_rect(*rect);
                assert!(column || inside, "{text:?} at {rect} in {window}");
            }
            // Nothing is written over something else.
            for (number, (text, rect)) in painted.texts.iter().enumerate() {
                for (other, place) in &painted.texts[..number] {
                    let shared = rect.shrink(1.0).intersect(place.shrink(1.0));
                    assert!(!shared.is_positive(), "{text:?} over {other:?}, {window}");
                }
            }
        }
    }
}

// --- Menus -----------------------------------------------------------------------------------------

#[test]
fn a_character_is_picked_with_the_mouse() {
    let stage = characters(vec![soldier(5, 0)]);
    assert_eq!(stage.click("Играть"), Some(ClientMsg::Play { id: 5 }));
    let create = ClientMsg::Create {
        class: ClassId("soldier".to_owned()),
    };
    assert_eq!(stage.click("Новый Солдатик"), Some(create));
}

/// Regression guard: the menu was drawn for one frame where it belongs with its old height, and not
/// at all the first time.
#[test]
fn a_menu_is_in_its_place_at_once() {
    let report = DeathReport {
        killer: "Заводная мышь".to_owned(),
        rounds: 2,
        gear: Default::default(),
    };
    let mut stage = characters(vec![soldier(1, 0)]);
    let changes: [&dyn Fn(&mut ViewState); 8] = [
        &|_| {},
        &|view| view.screen = Screen::Characters(vec![soldier(1, 0), soldier(2, 0)]),
        &|view| view.notice = Some(protocol::Refusal::InUse.text().to_owned()),
        &|view| view.notice = None,
        &|view| view.screen = Screen::Dead(report.clone()),
        &|view| view.screen = Screen::ServerDown,
        &|view| view.screen = Screen::Characters(Vec::new()),
        &|view| *view = world(WorldKind::Town, vec2(20.0, 15.0)),
    ];
    for (number, change) in changes.iter().enumerate() {
        change(&mut stage.view);
        let first = stage.pass(Vec::new()).texts;
        assert_eq!(first, stage.settled().texts, "change {number}");
    }
}

#[test]
fn a_click_counts_in_a_frame_that_moves_the_menu() {
    let mut stage = characters(vec![soldier(5, 0)]);
    let pos = stage.settled().find("Играть").center();
    let button = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    stage.pass(vec![Event::PointerMoved(pos)]);
    stage.pass(vec![button(true)]);
    stage.view.notice = Some(protocol::Refusal::InUse.text().to_owned());
    let asked = stage.pass(vec![button(false)]).asked;
    assert_eq!(asked, Some(ClientMsg::Play { id: 5 }));
    assert_eq!(stage.pass(Vec::new()).asked, None);
}

#[test]
fn enter_takes_the_first_character_or_makes_one() {
    let stage = characters(vec![soldier(5, 0), soldier(6, 0)]);
    assert_eq!(stage.enter(), Some(ClientMsg::Play { id: 5 }));
    let create = ClientMsg::Create {
        class: ClassId("soldier".to_owned()),
    };
    assert_eq!(characters(Vec::new()).enter(), Some(create));
}

fn create() -> Option<ClientMsg> {
    let class = ClassId("soldier".to_owned());
    Some(ClientMsg::Create { class })
}

/// Regression guard: the button for a new character kept the focus when the list came, and `Enter`
/// made another one. Nobody can be deleted.
#[test]
fn enter_plays_the_new_character_instead_of_making_another() {
    let with_the_key = |stage: &Stage| stage.enter();
    let with_the_mouse = |stage: &Stage| stage.click("Новый Солдатик");
    for make in [
        &with_the_key as &dyn Fn(&Stage) -> Option<ClientMsg>,
        &with_the_mouse,
    ] {
        let mut stage = characters(Vec::new());
        assert_eq!(make(&stage), create());
        stage.view.screen = Screen::Characters(vec![soldier(1, 0)]);
        stage.pass(vec![Event::PointerGone]);
        let looks = ["card.selected", "button.hover", "button"];
        assert_eq!(stage.settled().looks(), looks);
        assert_eq!(stage.enter(), Some(ClientMsg::Play { id: 1 }));
    }

    // With the list still new, it plays or does nothing.
    for passes in 0..4 {
        let mut stage = characters(Vec::new());
        assert_eq!(stage.enter(), create());
        stage.view.screen = Screen::Characters(vec![soldier(1, 0)]);
        for _ in 0..passes {
            stage.pass(Vec::new());
        }
        let asked = stage.pass(vec![key(Key::Enter, true)]).asked;
        assert_ne!(asked, create(), "after {passes} passes");
    }

    // Whoever has one already goes to the button by hand.
    let mut stage = characters(vec![soldier(1, 0)]);
    stage.settled();
    stage.pass(vec![key(Key::Tab, true)]);
    assert_eq!(stage.enter(), create());
    stage.view.screen = Screen::Characters(vec![soldier(1, 0), soldier(2, 0)]);
    assert_eq!(stage.enter(), Some(ClientMsg::Play { id: 1 }));
}

#[test]
fn a_held_key_makes_one_character() {
    for held in [Key::Enter, Key::Space] {
        let mut stage = characters(Vec::new());
        stage.settled();
        let press = |stage: &Stage| stage.pass(vec![key(held, true)]).asked;
        assert_eq!(press(&stage), create());
        // The system repeats it before the server has answered, and goes on after that.
        for repeats in 1..=5 {
            assert_eq!(press(&stage), None, "{held:?}, repeat {repeats}");
        }
        for count in 1..=3 {
            let list = (1..=count).map(|id| soldier(id, 0)).collect();
            stage.view.screen = Screen::Characters(list);
            for repeats in 1..=5 {
                let asked = press(&stage);
                assert_ne!(asked, create(), "{held:?}, {count} there, repeat {repeats}");
            }
        }
        stage.pass(vec![key(held, false)]);
        assert_eq!(press(&stage), Some(ClientMsg::Play { id: 1 }));
    }
}

#[test]
fn quick_clicks_make_one_character() {
    let stage = characters(Vec::new());
    assert!(stage.click("Новый Солдатик").is_some());
    for click in 2..=5 {
        assert_eq!(stage.click("Новый Солдатик"), None, "click {click}");
    }
}

#[test]
fn while_the_server_has_to_answer_no_button_looks_like_one() {
    let mut stage = characters(vec![soldier(1, 0), soldier(2, 0)]);
    let buttons = |painted: &Painted| -> Vec<String> {
        let quads = painted.quads.iter().map(|quad| &quad.texture);
        let mut names: Vec<_> = quads.filter(|name| name.starts_with("button")).collect();
        // Each is drawn in pieces.
        names.dedup();
        names.into_iter().cloned().collect()
    };
    stage.settled();
    // On to the second character.
    stage.pass(vec![key(Key::Tab, true)]);
    let before = stage.settled();
    stage.view.waiting = true;
    let waiting = stage.settled();
    assert_eq!(buttons(&waiting), ["button.disabled", "button"]);
    assert_eq!(waiting.texts, before.texts, "something moves");
    for text in ["Играть", "Новый Солдатик"] {
        assert_eq!(stage.click(text), None);
    }
    stage.pass(vec![Event::PointerGone]);
    assert_eq!(stage.enter(), None);

    // If the server refuses, all is as it was.
    stage.view.waiting = false;
    assert_eq!(stage.settled().looks(), before.looks());
    assert_eq!(stage.enter(), Some(ClientMsg::Play { id: 2 }));

    // The settings are there all the time, for the mouse as for the keys.
    stage.view.waiting = true;
    assert_eq!(stage.change("Настройки"), Some(Change::Open));
    stage.pass(vec![Event::PointerGone]);
    stage.pass(vec![key(Key::Tab, true)]);
    stage.pass(vec![key(Key::Tab, false)]);
    stage.settled();
    let entered = stage.pass(vec![key(Key::Enter, true)]);
    assert_eq!(entered.change, Some(Change::Open));
}

#[test]
fn nobody_asks_for_the_list_twice() {
    for mut stage in [full(WorldKind::Town), dead()] {
        let before = stage.settled();
        stage.view.waiting = true;
        let waiting = stage.settled();
        assert!(waiting.looks().contains(&"button.disabled"));
        assert_eq!(waiting.texts, before.texts, "something moves");
        assert_eq!(stage.click("К персонажам"), None);
        stage.view.waiting = false;
        stage.wait();
        assert_eq!(stage.click("К персонажам"), Some(ClientMsg::ToMenu));
    }
}

#[test]
fn trouble_with_the_settings_is_shown_before_the_game() {
    let mut stage = characters(vec![soldier(1, 0)]);
    stage.trouble = Some("Файл настроек сломан.".to_owned());
    assert_says(&stage.settled(), &["Файл настроек сломан."]);
}

#[test]
fn the_list_has_room_for_four() {
    let some = characters(vec![soldier(1, 0), soldier(2, 3), soldier(3, 0)]).settled();
    some.find("Новый Солдатик");
    assert_says(&some, &["Пройдено кругов: 3"]);
    assert!(!some.text().contains("Пройдено кругов: 0"));

    let mut stage = characters((1..=4).map(|id| soldier(id, 9)).collect());
    stage.view.notice = Some(protocol::Refusal::InUse.text().to_owned());
    let full = stage.settled();
    assert!(!full.text().contains("Новый"));
    assert_says(&full, &["Персонаж уже в игре", "Забытые игрушки"]);
    for rect in full.rects {
        assert!(stage.field().contains_rect(rect), "{rect}");
    }

    // The name of the game is the first to go when there is too much to say.
    stage.trouble = Some("Файл настроек сломан. ".repeat(30));
    let crowded = stage.settled();
    assert!(!crowded.text().contains("Забытые игрушки"));
    for rect in crowded.rects {
        assert!(stage.field().contains_rect(rect), "{rect}");
    }
}

#[test]
fn trouble_with_the_server_is_explained() {
    let shows = |screen| {
        let view = ViewState {
            screen,
            ..ViewState::default()
        };
        Stage::new(view).settled()
    };
    assert_says(&shows(Screen::Connecting), &["Подключение"]);
    assert_says(
        &shows(Screen::ServerDown),
        &["Сервер остановлен", "подключится сама"],
    );
    assert_says(
        &shows(Screen::WrongVersion),
        &["Версии не совпали", "./play stop"],
    );
}

fn dead() -> Stage {
    let item = |def: &str| {
        Some(Item {
            uid: 1,
            def: ItemDefId(def.to_owned()),
        })
    };
    let report = DeathReport {
        killer: "Заводная мышь".to_owned(),
        rounds: 2,
        gear: [item("musket_t1"), None, None, item("lost_long_ago")],
    };
    Stage::new(ViewState {
        screen: Screen::Dead(report),
        ..ViewState::default()
    })
}

#[test]
fn the_dead_are_told_what_has_happened() {
    let stage = dead();
    let weapon = stage.bundle.content.items[&ItemDefId("musket_t1".to_owned())]
        .name
        .clone();
    assert_says(
        &stage.settled(),
        &["Заводная мышь", "Пройдено кругов: 2", &weapon],
    );
    assert_eq!(stage.click("К персонажам"), Some(ClientMsg::ToMenu));
}

#[test]
fn a_missing_sprite_is_not_a_panic() {
    let item = |def: &str| {
        Some(Item {
            uid: 1,
            def: ItemDefId(def.to_owned()),
        })
    };
    let gear = [
        item("musket_t1"),
        item("volley_t1"),
        None,
        item("lost_long_ago"),
    ];
    let mut stage = Stage::new(ViewState {
        screen: Screen::Dead(DeathReport {
            killer: "Заводная мышь".to_owned(),
            rounds: 2,
            gear,
        }),
        ..ViewState::default()
    });
    let slots = |painted: &Painted| -> Vec<String> {
        let names = painted.quads.iter().map(|quad| quad.texture.clone());
        let slots = names.skip_while(|name| name != "slot");
        slots
            .take_while(|name| !name.starts_with("button"))
            .collect()
    };
    let painted = stage.settled();
    let expected = [
        "slot",
        "musket",
        "tier_1",
        "slot",
        "volley",
        "tier_1",
        "slot",
        "slot_armor",
        "slot",
        "slot_ring",
    ];
    assert_eq!(slots(&painted), expected);
    assert_says(&painted, &["Игрушечный мушкет", "Залп", "Неизвестная вещь"]);

    // The item is known, but its picture is not there.
    stage.bundle.sprites.remove("musket");
    Skin::of(&stage.ctx).forget_sprites();
    let painted = stage.settled();
    assert_eq!(slots(&painted)[..2], ["slot", "slot_weapon"]);
    assert_says(&painted, &["Игрушечный мушкет"]);

    // Nothing of the content is known.
    let mut world = world(WorldKind::Town, vec2(20.0, 15.0));
    world.me.class = ClassId("lost_long_ago".to_owned());
    let mut stage = Stage::new(world);
    stage.bundle.sprites.clear();
    assert_says(&stage.settled(), &["lost_long_ago", "Чай × 2"]);
}

#[test]
fn an_icon_on_several_strips_is_whole() {
    let page = RgbaImage::from_fn(60, 2 * STRIP + 88, |x, y| {
        Rgba([x as u8, y as u8, (y >> 8) as u8, 255])
    });
    let strips = page.as_raw().chunks((page.width() * STRIP * 4) as usize);
    let strips = strips.map(|strip| {
        let rows = strip.len() as u32 / page.width() / 4;
        let strip = RgbaImage::from_raw(page.width(), rows, strip.to_vec()).unwrap();
        let mut file = Cursor::new(Vec::new());
        strip.write_to(&mut file, ImageFormat::WebP).unwrap();
        file.into_inner()
    });
    let strips = strips.collect();
    let mut bundle = bundle();
    bundle.pages = vec![SpritePage { map: None, strips }];
    let places = [
        // Side by side over one edge, and over both.
        ("musket", [0, 250, 24, 20]),
        ("volley", [30, 240, 24, 30]),
        ("heal", [24, 200, 6, 400]),
        // Up to an edge, from an edge on, and at the end of the page.
        ("toy_soldier", [0, 0, 24, 256]),
        ("pot_hp", [0, 512, 24, 10]),
        ("pot_mp", [36, 590, 24, 10]),
        // Neither of them is on the page.
        ("pot_atk", [0, 591, 24, 10]),
        ("pot_def", [37, 0, 24, 10]),
    ];
    let sprites = places.map(|(name, rect)| {
        let (page, density) = (0, 8);
        let sprite = Sprite {
            page,
            rect,
            density,
        };
        (name.to_owned(), sprite)
    });
    bundle.sprites = sprites.into();

    let icons = cut(&bundle);
    let (there, missing) = places.split_at(6);
    for &(name, rect) in there {
        let [x, y, width, height] = rect.map(u32::from);
        let expected = imageops::crop_imm(&page, x, y, width, height).to_image();
        assert!(icons[name] == expected, "{name}");
    }
    for (name, _) in missing {
        assert!(!icons.contains_key(*name), "{name}");
    }

    // Half an icon is none, and the others stay.
    bundle.pages[0].strips[2] = b"no picture".to_vec();
    let icons = cut(&bundle);
    let mut names: Vec<_> = icons.keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(names, ["musket", "toy_soldier", "volley"]);
}

#[test]
fn every_icon_of_the_game_is_there() {
    let bundle = bundle();
    let items = bundle.content.items.values().map(|item| &*item.sprite);
    let classes = bundle.content.classes.values().map(|class| &*class.sprite);
    let icons = cut(&bundle);
    let mut names = items.chain(classes).chain([TEA]);
    let missing = names.find(|name| !icons.contains_key(*name));
    assert_eq!(missing, None, "larger than `LARGEST_ICON`, or no room");
}

/// The content of a foreign server must not fill the memory with them.
#[test]
fn icons_that_are_too_large_are_left_out() {
    fn add(bundle: &mut Bundle, name: String, width: u32) {
        let sprite = Sprite {
            page: 0,
            rect: [0, 0, width, STRIP].map(|side| side as u16),
            density: 8,
        };
        let item = ItemDef {
            name: String::new(),
            sprite: name.clone(),
            kind: ItemKind::HealPotion,
        };
        bundle.sprites.insert(name.clone(), sprite);
        bundle.content.items.insert(ItemDefId(name), item);
    }
    let mut strip = Cursor::new(Vec::new());
    let picture = RgbaImage::new(2048, STRIP);
    picture.write_to(&mut strip, ImageFormat::WebP).unwrap();
    let mut bundle = bundle();
    bundle.pages[0].strips = vec![strip.into_inner()];
    bundle.sprites.clear();
    let widest = LARGEST_ICON / STRIP;
    add(&mut bundle, "large".to_owned(), widest);
    add(&mut bundle, "too large".to_owned(), widest + 1);
    let icons = cut(&bundle);
    assert!(icons.keys().eq(["large"]), "{:?}", icons.keys());

    // Each of them would do, but not all together.
    for number in 0..2 * ALL_ICONS / LARGEST_ICON {
        add(&mut bundle, number.to_string(), widest);
    }
    let icons = cut(&bundle);
    let area = icons.values().map(|icon| icon.width() * icon.height());
    assert_eq!(area.sum::<u32>(), ALL_ICONS);
}

// --- Pictures --------------------------------------------------------------------------------------

/// Every screen, each with as much on it as there can be.
fn screens() -> Vec<Stage> {
    let menu = |screen| {
        let view = ViewState {
            screen,
            ..ViewState::default()
        };
        Stage::new(view)
    };
    let item = |def: &str| {
        Some(Item {
            uid: 1,
            def: ItemDefId(def.to_owned()),
        })
    };
    let mut stages = vec![
        menu(Screen::Connecting),
        menu(Screen::ServerDown),
        menu(Screen::WrongVersion),
        menu(Screen::Characters(vec![soldier(1, 0), soldier(2, 3)])),
        menu(Screen::Dead(DeathReport {
            killer: "Заводная мышь".to_owned(),
            rounds: 2,
            gear: [item("musket_t1"), item("volley_t1"), None, None],
        })),
        full(WorldKind::Town),
        full(WorldKind::Arena),
    ];
    stages.push(Stage::new(world(WorldKind::Town, vec2(23.9, 11.75))));
    stages.push(settings(Place::List, None));
    stages.push(settings(Place::Town, Some(Command::Heal)));
    stages.push(settings_at(Place::Town, Page::View));
    stages
}

/// The names and points of docs/art-tasks/02-interface.md.
const TABLE: [(&str, [usize; 2]); 40] = [
    ("panel_fill", [64, 64]),
    ("panel", [48, 48]),
    ("divider", [64, 4]),
    ("card", [48, 36]),
    ("card.selected", [48, 36]),
    ("button", [64, 20]),
    ("button.hover", [64, 20]),
    ("button.pressed", [64, 20]),
    ("button.disabled", [64, 20]),
    ("bar", [64, 12]),
    ("bar_hp", [8, 6]),
    ("bar_mp", [8, 6]),
    ("bar_boss", [8, 6]),
    ("slot", [26, 26]),
    ("slot.hover", [26, 26]),
    ("slot_weapon", [24, 24]),
    ("slot_ability", [24, 24]),
    ("slot_armor", [24, 24]),
    ("slot_ring", [24, 24]),
    ("tier_1", [8, 8]),
    ("tier_2", [8, 8]),
    ("tier_3", [8, 8]),
    ("tier_4", [8, 8]),
    ("tier_unique", [8, 8]),
    ("stat_hp", [12, 12]),
    ("stat_mp", [12, 12]),
    ("stat_atk", [12, 12]),
    ("stat_def", [12, 12]),
    ("stat_spd", [12, 12]),
    ("stat_dex", [12, 12]),
    ("stat_vit", [12, 12]),
    ("stat_wis", [12, 12]),
    ("icon_home", [12, 12]),
    ("icon_rug", [12, 12]),
    ("icon_link", [12, 12]),
    ("key", [16, 16]),
    ("mouse_left", [16, 16]),
    ("crosshair", [24, 24]),
    ("pointer", [16, 16]),
    ("title_board", [240, 56]),
];

/// What is stretched, with the size of its corners in points. Without a height it has only ends.
const FRAMES: [(&str, [f32; 2]); 13] = [
    ("panel", [12.0, 12.0]),
    ("card", [10.0, 10.0]),
    ("card.selected", [10.0, 10.0]),
    ("button", [10.0, 0.0]),
    ("button.hover", [10.0, 0.0]),
    ("bar", [6.0, 0.0]),
    ("bar_hp", [0.0, 0.0]),
    ("bar_mp", [0.0, 0.0]),
    ("bar_boss", [0.0, 0.0]),
    ("key", [6.0, 0.0]),
    ("divider", [8.0, 0.0]),
    ("button.pressed", [10.0, 0.0]),
    ("button.disabled", [10.0, 0.0]),
];

#[test]
fn every_piece_is_there() {
    let names: Vec<&str> = PIECES.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, TABLE.map(|(name, _)| name));
    for ((name, points), (_, file)) in TABLE.iter().zip(PIECES) {
        let picture = image::load_from_memory(file).unwrap_or_else(|e| panic!("{name}: {e}"));
        let size = [picture.width() as usize, picture.height() as usize];
        assert_eq!(size, points.map(|side| side * 8), "{name}");
    }
    assert_eq!(BACKGROUNDS.len(), 3);
    for (name, png) in BACKGROUNDS {
        let picture = image::load_from_memory(png).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!((picture.width(), picture.height()), (2560, 1440), "{name}");
    }
}

/// The app is built with packed copies of the files of the artist.
#[test]
fn the_pieces_look_the_same_when_packed() {
    let art = concat!(env!("CARGO_MANIFEST_DIR"), "/../art/ui");
    for (name, packed) in PIECES {
        let format = image::guess_format(packed).unwrap();
        assert_eq!(format, image::ImageFormat::WebP, "{name}");
        let packed = image::load_from_memory(packed).unwrap().into_rgba8();
        let file = image::open(format!("{art}/{name}@8x.png")).unwrap();
        // The packed one of a piece that hides nothing may have no alpha, but the artist's has it.
        assert!(file.color().has_alpha(), "{name}");
        let file = file.into_rgba8();
        assert_eq!(packed.dimensions(), file.dimensions(), "{name}");
        let mut pixels = packed.pixels().zip(file.pixels());
        if file.width() * file.height() < 512 * 512 {
            assert!(pixels.all(|(packed, file)| packed == file), "{name}");
            continue;
        }
        // The large ones are wood and cloth, which lose a little of their colours, but nowhere much.
        let mut squares = HashMap::new();
        for ((x, y, file), packed) in file.enumerate_pixels().zip(packed.pixels()) {
            assert_eq!(packed[3], file[3], "{name} at {x}, {y}");
            let alpha = f64::from(file[3]) / 255.0;
            let lost = (0..3).map(|channel| f64::from(packed[channel].abs_diff(file[channel])));
            let (sum, weight) = squares.entry((x / 32, y / 32)).or_insert((0.0, 0.0));
            *sum += lost.sum::<f64>() / 3.0 * alpha;
            *weight += alpha;
        }
        for (square, (sum, weight)) in squares {
            let lost = sum / f64::max(weight, 40.0);
            assert!(lost < 5.0, "{name} differs by {lost} in {square:?}");
        }
    }
}

#[test]
fn clear_pixels_leave_no_colour_when_a_picture_shrinks() {
    let red_and_clear_green = vec![255, 0, 0, 255, 0, 255, 0, 0];
    let picture = image::RgbaImage::from_raw(2, 1, red_and_clear_green).unwrap();
    let small = shrink(&picture, [1, 1]);
    assert_eq!(small.pixels()[0].to_array(), [128, 0, 0, 128]);
}

/// egui has no smaller levels of a texture, so every one has to have the size it is drawn at.
#[test]
fn pieces_are_drawn_pixel_for_pixel() {
    let mut seen = std::collections::BTreeSet::new();
    for mut stage in screens() {
        for window in [
            uvec2(1280, 720),
            uvec2(1920, 1080),
            uvec2(2560, 1440),
            uvec2(3840, 2160),
            // Without a whole number of pixels per point.
            uvec2(1440, 810),
            uvec2(2560, 1376),
            uvec2(1512, 945),
            uvec2(1024, 768),
            // The field does not begin at a whole point.
            uvec2(1003, 1400),
        ] {
            stage.window = window;
            let scale = viewport(window).scale;
            for _ in 0..REST {
                stage.pass(Vec::new());
            }
            for Quad { texture, from, to } in stage.settled().quads {
                for side in [to.left(), to.top(), to.right(), to.bottom()] {
                    let off = (side - side.round()).abs();
                    assert!(
                        off < 0.01,
                        "{texture} at {to} with {scale} pixels per point"
                    );
                }
                // There is no larger background than that.
                if texture.starts_with("bg_") && stage.window.x > 2560 {
                    continue;
                }
                let what = format!("{texture} at {to} from {from}, {scale} pixels per point");
                let off = (from.size() - to.size()).abs();
                let Some((_, ends)) = FRAMES.iter().find(|(name, _)| *name == texture) else {
                    assert!(off.max_elem() < 0.01, "{what}");
                    seen.insert(texture);
                    continue;
                };
                // Between two ends it is stretched, but the ends themselves never are.
                let (_, points) = TABLE.iter().find(|(name, _)| *name == texture).unwrap();
                let middle = |axis: usize| {
                    let end = (ends[axis] * scale).round();
                    let last = (points[axis] as f32 * scale).round() - end;
                    from.min[axis] > end - 0.01 && from.max[axis] < last + 0.01
                };
                assert!(middle(0) || off.x < 0.01, "{what}");
                assert!((middle(1) && ends[1] > 0.0) || off.y < 0.01, "{what}");
                seen.insert(texture);
            }
        }
    }
    for name in [
        "panel",
        "panel_fill",
        "card",
        "button",
        "key",
        "bar",
        "bar_boss",
        "title_board",
        "toy_soldier",
        "musket",
        "heal",
        "bg_menu",
    ] {
        assert!(seen.contains(name), "{name} is on no screen");
    }
}

#[test]
fn frames_keep_their_corners() {
    let stage = Stage::new(ViewState::default());
    let corners = |size: egui::Vec2| {
        let mut input = RawInput::default();
        let window = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        window.native_pixels_per_point = Some(2.0);
        let output = stage.ctx.run_ui(input, |ui| {
            widgets::panel(ui, size.x, |ui| ui.set_height(size.y - 18.0));
        });
        let mut quads = Vec::new();
        for clipped in &output.shapes {
            stage.quads(&clipped.shape, 2.0, &mut quads);
        }
        output.drop_without_applying_deltas();
        quads.retain(|quad| quad.texture == "panel");
        assert_eq!(quads.len(), if size.y > 24.0 { 9 } else { 6 });
        let whole = quads
            .iter()
            .fold(Rect::NOTHING, |all, quad| all.union(quad.to));
        assert_eq!(whole.size(), size * 2.0);
        // Its position within the frame, too.
        [
            (0, whole.left_top()),
            (2, whole.right_top()),
            (6, whole.left_bottom()),
            (8, whole.right_bottom()),
        ]
        .map(|(index, corner)| {
            (
                quads[index].from,
                quads[index].to.translate(-corner.to_vec2()),
            )
        })
    };
    let small = corners(egui::vec2(60.0, 40.0));
    let large = corners(egui::vec2(300.0, 200.0));
    assert_eq!(small, large);
    for (from, to) in small {
        assert_eq!(
            (from.size(), to.size()),
            (egui::Vec2::splat(24.0), egui::Vec2::splat(24.0))
        );
    }
}

#[test]
fn textures_do_not_pile_up() {
    for mut stage in screens() {
        let mut counts = Vec::new();
        for change in 0..20 {
            stage.window = uvec2(640, 360) * (2 + change % 4) + change;
            stage.settled();
            counts.push(stage.textures());
        }
        // The first one may be larger: a button has the focus only after it was there once.
        assert!(counts[1] > 0);
        assert!(counts[1] <= counts[0], "{counts:?}");
        assert!(
            counts[1..].iter().all(|count| *count == counts[1]),
            "{counts:?}"
        );
    }
    // The large pictures of the menus are gone while the player plays.
    let mut stage = characters(vec![soldier(1, 0)]);
    stage.settled();
    assert!(stage.background.shown().is_some());
    stage.view = world(WorldKind::Town, vec2(20.0, 15.0));
    let quads = stage.settled().quads;
    assert!(quads.iter().all(|quad| !quad.texture.starts_with("bg_")));
    assert_eq!(stage.background.shown(), None);
    stage.view.screen = Screen::Characters(vec![soldier(1, 0)]);
    stage.settled();
    assert!(stage.background.shown().is_some());
}

/// No copy of it is made with an alpha that it does not have. That changes nothing.
#[test]
fn a_background_is_shrunk_like_any_other_picture() {
    let picture = image::RgbImage::from_fn(97, 53, |x, y| {
        image::Rgb([(x * 5) as u8, (y * 9) as u8, (x * y) as u8])
    });
    let with_alpha = image::DynamicImage::from(picture.clone()).into_rgba8();
    for size in [[97, 53], [40, 31], [96, 7], [1, 1]] {
        let rows: Vec<_> = shrunk(picture.clone(), size).collect();
        assert_eq!(rows.len(), size[1]);
        let expected = shrink(&with_alpha, size);
        assert_eq!(rows.concat(), expected.pixels(), "{size:?}");
    }
}

#[test]
fn a_background_fills_the_window_and_keeps_its_proportions() {
    for window in [
        uvec2(1280, 720),
        uvec2(1500, 900),
        uvec2(1512, 945),
        uvec2(1024, 768),
        uvec2(2560, 1376),
        uvec2(3440, 1440),
        // The bars beside the field, too.
        uvec2(3840, 1080),
        uvec2(1001, 1300),
        uvec2(5120, 2880),
    ] {
        let mut stage = Stage::new(ViewState::default());
        stage.window = window;
        let quads = stage.settled().quads;
        let quad = &quads[0];
        assert_eq!(quad.texture, "bg_offline");
        assert_eq!(quad.to.min, Pos2::ZERO);
        let corner: Pos2 = window.as_vec2().to_array().into();
        let off = quad.to.max.distance(corner);
        assert!(off < 0.01, "{} in {window}", quad.to);
        let stretch = quad.to.size() / quad.from.size();
        assert!(
            (stretch.x / stretch.y - 1.0).abs() < 0.002,
            "{window}: {stretch}"
        );
        // The middle stays in the middle.
        assert!(
            quad.from.min.x >= 0.0 && quad.from.min.y >= 0.0,
            "{window}: {}",
            quad.from
        );
    }
}

/// To make one takes longer than a frame, and while an edge of the window is being dragged, every
/// frame has another size.
#[test]
fn a_background_is_made_anew_only_when_the_window_rests() {
    let mut stage = Stage::new(ViewState::default());
    stage.settled();
    let before = stage.background.shown();
    assert_eq!(before, Some(([1280, 720], "bg_offline".to_owned())));
    for step in 1..=40 {
        stage.window = uvec2(1280 + 8 * step, 720 + 3 * step);
        let quad = &stage.pass(Vec::new()).quads[0];
        let corner: Pos2 = stage.window.as_vec2().to_array().into();
        assert!(quad.to.max.distance(corner) < 0.01, "step {step}");
        assert_eq!(stage.background.shown(), before, "step {step}");
    }
    // It goes on being drawn, and soon it is sharp again: first the scale comes to rest, then it.
    for _ in 0..2 * REST {
        stage.pass(Vec::new());
    }
    assert_eq!(
        stage.background.shown(),
        Some(([1600, 900], "bg_offline".to_owned()))
    );
}

/// Every frame has another scale then. Whatever is made for the scale is made once more at most: the
/// pieces, the pictures and the letters, which would fill a texture of a gigabyte.
#[test]
fn dragging_the_edge_of_the_window_is_cheap() {
    for mut stage in screens() {
        stage.settled();
        let (mut before, mut remade) = (stage.made(), 0);
        for step in 1..=30 {
            stage.window = uvec2(1280 + 40 * step, 720 + 21 * step);
            let painted = stage.pass(Vec::new());
            let now = stage.made();
            remade += u32::from(now != before);
            before = now;
            // And everything is as large as it has to be.
            let frames = painted.quads.iter().filter(|quad| quad.texture == "panel");
            let frames = frames.fold(Rect::NOTHING, |all, quad| all.union(quad.to));
            let points = frames.width() / viewport(stage.window).scale;
            let expected = match stage.view.screen {
                Screen::World => stage.field().width(),
                _ if stage.open.is_some() => super::settings::WIDTH,
                _ => MENU_WIDTH,
            };
            assert!((points - expected).abs() < 1.0, "{frames} in step {step}");
        }
        assert!(remade <= 2, "{remade} times in 30 frames");
        // Soon it is sharp again.
        stage.settled();
        assert_ne!(stage.made(), before);
    }
}

#[test]
fn a_background_that_is_still_on_its_way_is_left_out() {
    let ctx = egui::Context::default();
    let skin = Skin::of(&ctx);
    let background = Backdrop::default();
    let shown = || {
        let mut drawn = 0;
        let output = ctx.run_ui(RawInput::default(), |ui| widgets::background(ui, "bg_new"));
        for clipped in &output.shapes {
            drawn += usize::from(matches!(clipped.shape, Shape::Mesh(_)));
        }
        output.drop_without_applying_deltas();
        background.follow(&ctx);
        drawn
    };
    assert_eq!(skin.missing_background(), None);
    assert_eq!(shown(), 0);
    // To be fetched once.
    assert_eq!(skin.missing_background().as_deref(), Some("bg_new"));
    assert_eq!(shown(), 0);
    assert_eq!(skin.missing_background(), None);

    let mut file = std::io::Cursor::new(Vec::new());
    let picture = image::RgbImage::from_pixel(2560, 1440, image::Rgb([90, 60, 30]));
    picture
        .write_to(&mut file, image::ImageFormat::WebP)
        .unwrap();
    skin.add_background("bg_new", file.into_inner());
    assert_eq!(shown(), 1);
    assert!(background.shown().is_some());

    skin.forget_background();
    background.follow(&ctx);
    assert_eq!(background.shown(), None);
    skin.add_background("bg_new", b"rubbish".to_vec());
    assert_eq!(shown(), 0);
    assert_eq!(skin.missing_background(), None);
}

#[test]
fn the_button_with_the_focus_looks_as_under_the_cursor() {
    let stage = characters(vec![soldier(5, 0), soldier(6, 0)]);
    let first = ["card.selected", "button.hover", "card", "button"];
    assert_eq!(stage.settled().looks(), first);
    // The next one, with the keyboard.
    stage.pass(vec![key(Key::Tab, true)]);
    let second = ["card", "button", "card.selected", "button.hover", "button"];
    assert_eq!(stage.settled().looks(), second);
    assert_eq!(stage.enter(), Some(ClientMsg::Play { id: 6 }));
}
