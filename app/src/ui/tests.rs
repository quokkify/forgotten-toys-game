mod map;
mod things;

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::LazyLock;

use client::{BulletView, EnemyView, Screen, Sight, nearest_bag};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Shape, TextureId};
use glam::{UVec2, Vec2, uvec2, vec2};
use image::{ImageFormat, Rgba, RgbaImage, imageops};
use protocol::DeathReport;
use render::{BACKGROUND_ID, BackgroundChange, Bars, viewport};
use sim::EntityId;
use sim::TICK_RATE;
use sim::arena::ArenaPhase;
use sim::character::{Character, CharacterSummary, Item, effective_stats};
use sim::defs::{
    ClassId, EnemyDefId, ItemDef, ItemDefId, ItemKind, Page as SpritePage, STRIP, Sprite,
};
use sim::map::PORTAL_REACH;
use sim::world::WorldKind;
use winit::keyboard::KeyCode;

use super::keys::way_to;
use super::panel::DOORS;
use super::settings::{Choosing, Page, Place};
use super::skin::{ALL_ICONS, BACKGROUNDS, LARGEST_ICON, PIECES, Skin, TEA, cut, shrink, shrunk};
use super::*;
use crate::fit::{Fit, REST, Steady};
use crate::game::UNSAVED;
use crate::hands::{Dragged, Spot, Target, UNKNOWN};
use crate::settings::{Binding, Command, MapView, MouseKey, Turning, Volume};

/// As on the screen of the owner's Mac.
const SCALE_FACTOR: f64 = 2.0;

pub(super) fn bundle() -> Bundle {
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
    /// In seconds.
    now: f64,
    /// Of the camera, and where the player aims in the world.
    angle: f32,
    aim: f32,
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
    /// The texts that end in «…» for want of room. In `texts`, they are whole.
    cut: Vec<String>,
    quads: Vec<Quad>,
    /// How many of `rects` and of `texts` are painted before each of `quads`.
    before: Vec<[usize; 2]>,
    /// The names of the textures that are new or have changed, without the one for text.
    loaded: Vec<String>,
    asked: Option<ClientMsg>,
    change: Option<Change>,
    /// The first click on a thing, and how many there were.
    press: Option<Press>,
    presses: usize,
    drag: Option<(Dragged, Target)>,
    cursor: egui::CursorIcon,
    /// The size of the picture that is the cursor.
    cursor_size: Option<[u16; 2]>,
}

/// A part of a texture, and where it is drawn, both in pixels.
#[derive(Debug, Clone, PartialEq)]
struct Quad {
    texture: String,
    /// The size of the whole texture, in pixels.
    whole: egui::Vec2,
    from: Rect,
    to: Rect,
    /// Of the place, from left to right and from top to bottom in the texture. It may be turned.
    corners: [Pos2; 4],
    /// Nothing outside of it is drawn.
    clip: Rect,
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
            angle: 0.0,
            aim: 0.0,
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

    fn screen(&self) -> Rect {
        screen(viewport(self.window))
    }

    /// What stands beside the field.
    fn panel(&self) -> Rect {
        self.screen().with_min_x(self.field().right())
    }

    /// Where every picture of that name is on the panel, in points from its corner. What is stretched
    /// is drawn in several parts.
    fn on_panel(&self, painted: &Painted, name: &str) -> Vec<Rect> {
        let parts = match name {
            "panel" | "map_frame" => 9,
            "tube" | "bar" | "button" | "key" => 3,
            _ => 1,
        };
        let (panel, scale) = (self.panel(), viewport(self.window).scale);
        let quads = painted.quads.iter().filter(|quad| quad.texture == name);
        let places = quads.map(|quad| quad.to / scale);
        let places: Vec<Rect> = places
            .filter(|place| place.center().x > panel.left())
            .collect();
        let whole = places.chunks(parts).map(|parts| {
            parts
                .iter()
                .fold(Rect::NOTHING, |all, part| all.union(*part))
        });
        whole
            .map(|place| place.translate(-panel.min.to_vec2()))
            .collect()
    }

    /// Every frame that stands on the field, in points.
    fn on_field(&self, painted: &Painted) -> Vec<Rect> {
        let scale = viewport(self.window).scale;
        let parts = painted.quads.iter().filter(|quad| quad.texture == "panel");
        let parts: Vec<Rect> = parts.map(|quad| quad.to / scale).collect();
        let whole = |parts: &[Rect]| parts.iter().copied().fold(Rect::NOTHING, Rect::union);
        let frames = parts.chunks(9).map(whole);
        let edge = self.field().right() - 0.5;
        frames.filter(|frame| frame.left() < edge).collect()
    }

    /// What stands in the upper left corner. `NOTHING` if it is free.
    fn corner(&self, painted: &Painted) -> Rect {
        let edge = self.field().left() + 1.0;
        let mut frames = self.on_field(painted).into_iter();
        let corner = frames.find(|frame| frame.left() < edge);
        corner.unwrap_or(Rect::NOTHING)
    }

    /// What stands beside the panel, from top to bottom.
    fn cards(&self, painted: &Painted) -> Vec<Rect> {
        let edge = self.field().right() - 1.0;
        let mut cards = self.on_field(painted);
        cards.retain(|frame| frame.right() > edge);
        cards.sort_by(|a, b| a.top().total_cmp(&b.top()));
        cards
    }

    /// What the line of text on the panel says, from left to right.
    fn line(&self, painted: &Painted) -> Vec<String> {
        let corner = self.panel().min.to_vec2();
        let place = Rect::from_min_max(Pos2::new(31.0, 283.0), Pos2::new(141.0, 293.0));
        let place = place.translate(corner);
        let mut texts: Vec<_> = painted.texts.iter().collect();
        texts.retain(|(_, rect)| place.contains(rect.center()));
        texts.sort_by(|(_, a), (_, b)| a.left().total_cmp(&b.left()));
        texts.into_iter().map(|(text, _)| text.clone()).collect()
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
            ground: self.bundle.grounds.get(map),
            things,
            hands: &self.hands.borrow(),
            settings: &self.settings,
            trouble: self.trouble.as_deref(),
            unsaved: self.unsaved,
            open: self.open,
            pace: self.pace,
            report: self.report.as_deref(),
            auto: self.auto,
            developing: false,
            angle: self.angle,
            aim: self.aim,
            now: self.now,
        };
        let (mut asked, mut change, mut press, mut drag) = (None, None, None, None);
        let mut presses = 0;
        // It may be laid out twice.
        let output = self.ctx.run_ui(input, |ui| {
            let answer = show(ui, viewport(self.window), &shown);
            if let Some(request) = answer.request {
                assert_eq!(asked.replace(request), None, "asked twice");
            }
            if let Some(answer) = answer.change {
                assert_eq!(change.replace(answer), None, "changed twice");
            }
            if let Some(&first) = answer.presses.first() {
                assert_eq!(press.replace(first), None, "pressed twice");
                assert!(answer.presses.iter().all(|press| *press == first));
                presses = answer.presses.len();
            }
            if let Some(answer) = answer.drag {
                assert_eq!(drag.replace(answer), None, "dragged twice");
            }
        });
        self.background.follow(&self.ctx);
        let mut painted = Painted {
            rects: Vec::new(),
            texts: Vec::new(),
            colours: Vec::new(),
            cut: Vec::new(),
            quads: Vec::new(),
            before: Vec::new(),
            loaded: self.loaded(&output.textures_delta),
            asked,
            change,
            press,
            presses,
            drag,
            cursor: output.platform_output.cursor_icon,
            cursor_size: output
                .platform_output
                .cursor_image
                .as_ref()
                .map(|image| image.size),
        };
        for clipped in &output.shapes {
            collect(&clipped.shape, clipped.clip_rect, &mut painted);
            self.quads(&clipped.shape, clipped.clip_rect, scale, &mut painted.quads);
            let before = [painted.rects.len(), painted.texts.len()];
            painted.before.resize(painted.quads.len(), before);
        }
        output.drop_without_applying_deltas();
        painted
    }

    fn loaded(&self, delta: &egui::TexturesDelta) -> Vec<String> {
        let textures = self.ctx.tex_manager();
        let textures = textures.read();
        let own = delta.set.keys().filter(|id| **id != TextureId::default());
        // One that is gone again within the pass has no name any more.
        let names = own.map(|id| textures.meta(*id).map_or("", |meta| &*meta.name));
        names.map(str::to_owned).collect()
    }

    /// Those of all meshes in `shape`, drawn with `scale` pixels per point and not outside of `clip`.
    fn quads(&self, shape: &Shape, clip: Rect, scale: f32, quads: &mut Vec<Quad>) {
        let mesh = match shape {
            Shape::Vec(shapes) => {
                return shapes
                    .iter()
                    .for_each(|shape| self.quads(shape, clip, scale, quads));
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
                whole: egui::vec2(width, height),
                from: Rect::from_min_max(pixel(min.uv), pixel(max.uv)),
                to: Rect::from_min_max(min.pos * scale, max.pos * scale),
                corners: std::array::from_fn(|corner| corners[corner].pos * scale),
                clip: clip * scale,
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
            if text.galley.elided {
                painted.cut.push(text.galley.text().to_owned());
            }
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
        level: 1,
    }
}

fn characters(list: Vec<CharacterSummary>) -> Stage {
    Stage::new(ViewState {
        screen: Screen::Characters(list),
        ..ViewState::default()
    })
}

// --- The panel -------------------------------------------------------------------------------------

/// How large the window can be.
const WINDOWS: [UVec2; 11] = [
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
];

/// In the middle of a fight, with something in every place and without a bag.
fn fighting() -> Stage {
    let fights = phases().into_iter().map(|(view, _)| view);
    let mut stage = Stage::new(fights.max_by_key(|view| view.enemies.len()).unwrap());
    stage.character = things::rich();
    stage
}

/// The sizes of docs/art-tasks/10-right-panel.md, in points from the corner of the panel.
#[test]
fn everything_on_the_panel_is_in_its_place() {
    for window in [
        uvec2(1280, 720),
        uvec2(2560, 1440),
        uvec2(1280, 960),
        uvec2(3440, 1440),
    ] {
        let mut stage = fighting();
        stage.window = window;
        // Or the bar of experience has nothing to show.
        stage.character.level = stage.bundle.content.rules.levels.max;
        // All of it goes to the tubes.
        let more = stage.panel().height() - 360.0;
        assert_eq!(more, if window.y == 960 { 120.0 } else { 0.0 });
        let without_bag = stage.settled();
        stage.view.loot = vec![things::heap(stage.view.me.pos)];
        let with_bag = stage.settled();
        let same = [
            ("panel", 0, [0.0, 0.0, 150.0, 360.0 + more]),
            ("tube", 0, [5.0, 7.0, 12.0, 330.0 + more]),
            ("tube", 1, [17.0, 7.0, 9.0, 330.0 + more]),
            ("stat_hp", 0, [5.0, 341.0 + more, 12.0, 12.0]),
            ("stat_mp", 0, [15.5, 341.0 + more, 12.0, 12.0]),
            ("map_frame", 0, [27.0, 7.0, 118.0, 118.0]),
            ("bar", 0, [31.0, 136.0, 110.0, 12.0]),
            ("bar_xp", 0, [64.0, 182.0, 77.0, 6.0]),
            ("slot", 0, [31.0, 192.0, 26.0, 26.0]),
            ("slot", 3, [115.0, 192.0, 26.0, 26.0]),
            ("slot", 4, [31.0, 224.0, 26.0, 26.0]),
            ("slot", 11, [115.0, 252.0, 26.0, 26.0]),
        ];
        let stats = [
            ("stat_hp", 1, [41.0, 297.0, 12.0, 12.0]),
            ("stat_mp", 1, [92.0, 297.0, 12.0, 12.0]),
            ("stat_atk", 0, [41.0, 311.0, 12.0, 12.0]),
            ("stat_def", 0, [92.0, 311.0, 12.0, 12.0]),
            ("stat_spd", 0, [41.0, 325.0, 12.0, 12.0]),
            ("stat_dex", 0, [92.0, 325.0, 12.0, 12.0]),
            ("stat_vit", 0, [41.0, 339.0, 12.0, 12.0]),
            ("stat_wis", 0, [92.0, 339.0, 12.0, 12.0]),
        ];
        let bag = [
            ("slot", 12, [31.0, 297.0, 26.0, 26.0]),
            ("slot", 19, [115.0, 325.0, 26.0, 26.0]),
        ];
        for (painted, more) in [(&without_bag, &stats[..]), (&with_bag, &bag[..])] {
            for (name, number, [x, y, width, height]) in same.iter().chain(more) {
                let place = stage.on_panel(painted, name)[*number];
                let expected = [*x, *y, x + width, y + height];
                let sides = [place.left(), place.top(), place.right(), place.bottom()];
                let mut sides = sides.into_iter().zip(expected);
                let fits = sides.all(|(side, expected)| (side - expected).abs() <= 0.5);
                assert!(fits, "{name} {number}: {place}, {expected:?} in {window}");
            }
        }
        assert_eq!(stage.on_panel(&without_bag, "slot").len(), 12);
        assert_eq!(stage.on_panel(&with_bag, "slot").len(), 20);
        assert!(stage.on_panel(&with_bag, "stat_atk").is_empty());
    }
}

/// Every text is on the panel and whole, and none is written over another, nor over the sign of a
/// bad link.
#[track_caller]
fn assert_panel_is_tidy(stage: &Stage, painted: &Painted) {
    assert_eq!(painted.cut, [""; 0]);
    for sign in stage.on_panel(painted, "icon_link") {
        let sign = sign.translate(stage.panel().min.to_vec2());
        for (text, rect) in &painted.texts {
            assert!(!sign.intersects(*rect), "{text:?} over the sign");
        }
    }
    // Within the frame.
    let panel = stage.panel().shrink(4.0);
    let texts = painted.texts.iter();
    let texts: Vec<_> = texts
        .filter(|(_, rect)| rect.right() > stage.panel().left())
        .collect();
    assert!(
        texts.iter().any(|(text, _)| text == "Солдатик"),
        "{texts:?}"
    );
    for (number, (text, rect)) in texts.iter().enumerate() {
        assert!(panel.contains_rect(*rect), "{text:?} at {rect}");
        for (other, place) in &texts[..number] {
            let shared = rect.intersect(*place);
            assert!(!shared.is_positive(), "{text:?} over {other:?}");
        }
    }
}

#[test]
fn nothing_on_the_panel_overlaps() {
    let mut views: Vec<ViewState> = phases().into_iter().map(|(view, _)| view).collect();
    for boss in bundle().content.enemies.into_keys() {
        for mut view in [views[0].clone(), views[2].clone()] {
            view.enemies
                .iter_mut()
                .for_each(|enemy| enemy.kind = boss.clone());
            views.push(view);
        }
    }
    // By the door and far from it.
    for pos in [vec2(20.0, 15.0), vec2(23.9, 11.75)] {
        views.push(world(WorldKind::Town, pos));
    }
    for view in views {
        for (bag, bad_link) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut stage = Stage::new(view.clone());
            stage.character = things::rich();
            stage.auto = true;
            stage.view.bad_link = bad_link;
            if bag {
                let mut bag = things::heap(stage.view.me.pos);
                bag.until = Some(stage.view.tick as u32 + 60 * TICK_RATE);
                stage.view.loot = vec![bag];
            }
            for window in [uvec2(1280, 720), uvec2(1003, 1400)] {
                stage.window = window;
                assert_panel_is_tidy(&stage, &stage.settled());
            }
            // With the longest names of keys.
            for (command, key) in [
                (Command::Heal, KeyCode::MediaTrackPrevious),
                (Command::Portal, KeyCode::NumpadBackspace),
                (Command::Escape, KeyCode::NumpadBackspace),
            ] {
                stage.settings.keys.insert(command, key.into());
            }
            assert_panel_is_tidy(&stage, &stage.settled());
            // The most that the numbers and the level take.
            stage.character.level = stage.bundle.content.rules.levels.max;
            (stage.view.me.hp, stage.view.me.max_hp) = (999.0, 999.0);
            (stage.view.me.mp, stage.view.me.max_mp) = (999.0, 999.0);
            for (auto, window) in [
                (true, uvec2(1280, 720)),
                (true, uvec2(1003, 1400)),
                (false, uvec2(1280, 720)),
                (false, uvec2(1003, 1400)),
            ] {
                (stage.auto, stage.window) = (auto, window);
                let painted = stage.settled();
                assert_panel_is_tidy(&stage, &painted);
                assert_level_stands_apart(&stage, &painted, "Ур. 20");
            }
        }
    }
}

#[test]
fn a_long_name_leaves_the_tea_in_sight() {
    let mut stage = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    let usual = stage.settled();
    let tea = |painted: &Painted| {
        (
            painted.find("×2"),
            painted.picture("heal"),
            painted.find("F"),
        )
    };
    let (before, short) = (tea(&usual), usual.find("Солдатик"));
    // The first is written in smaller letters, the second is cut off as well.
    let mut height = short.height();
    for name in ["Барабанщик", "Солдатиков-барабанщиков!"] {
        let class = stage.character.class.clone();
        let class = stage.bundle.content.classes.get_mut(&class).unwrap();
        class.name = name.to_owned();
        let painted = stage.settled();
        assert_eq!(tea(&painted), before, "{name}");
        let long = painted.find(name);
        let cup = before.1 / viewport(stage.window).scale;
        assert!(long.right() < cup.left(), "{long} reaches the tea");
        assert!(long.right() > cup.left() - 8.0, "{long} leaves room");
        assert!((long.left() - short.left()).abs() < 1.0, "{long}");
        assert!(long.height() < height - 0.5, "{long} {short}");
        height = long.height();
        let cut = (name.chars().count() == 24).then(|| name.to_owned());
        assert_eq!(painted.cut, Vec::from_iter(cut));
    }
}

/// What the content of today can put on the panel, with more rounds than anybody has played.
#[test]
fn nothing_real_is_cut() {
    let content = bundle().content;
    let (arena, classes) = (&content.rules.arena, content.classes.keys());
    let until = |seconds: f32| 1000 + (seconds * TICK_RATE as f32) as u32;
    let mut phases = vec![ArenaPhase::Empty];
    for round in 1..=arena.rounds.len() as u8 {
        phases.extend([
            ArenaPhase::Countdown {
                round,
                boss_at: vec2(20.0, 15.0),
                until: until(arena.countdown),
            },
            ArenaPhase::Fight {
                round,
                boss: EntityId(900),
            },
            ArenaPhase::Loot {
                round,
                until: until(arena.loot_pause),
            },
        ]);
    }
    for class in classes {
        let mut town = world(WorldKind::Town, vec2(20.0, 15.0));
        town.me.class = class.clone();
        town.me.heals = content.rules.player.heal_max;
        let stage = Stage::new(town);
        assert_eq!(stage.settled().cut, [""; 0]);
        for (phase, lap) in phases
            .iter()
            .flat_map(|phase| [0, 1, 998].map(|lap| (*phase, lap)))
        {
            let mut stage = fighting();
            stage.view.me.class = class.clone();
            stage.view.me.heals = content.rules.player.heal_max;
            (stage.view.phase, stage.view.lap) = (phase, lap);
            stage.view.tick = 1000.0;
            match phase {
                ArenaPhase::Fight { round, .. } => {
                    stage.view.enemies[0].kind = arena.rounds[usize::from(round) - 1].clone();
                }
                _ => stage.view.enemies.clear(),
            }
            assert_eq!(stage.settled().cut, [""; 0], "{phase:?}, {lap}");
        }
    }
}

/// Every key that `winit` knows. `ron` names them all to whoever asks for one that is not there.
fn all_keys() -> Vec<Binding> {
    let error = ron::from_str::<KeyCode>("NoSuchKey").unwrap_err();
    let ron::Error::NoSuchEnumVariant { expected, .. } = error.code else {
        panic!("{error}");
    };
    let keys = expected.iter().map(|name| ron::from_str(name).unwrap());
    let mouse = [
        MouseKey::Right,
        MouseKey::Middle,
        MouseKey::Back,
        MouseKey::Forward,
    ];
    let mouse = mouse.map(Binding::Mouse);
    keys.map(Binding::Key).chain(mouse).collect()
}

/// Regression guard: «Мышь 4» and «Мышь 5» were both «Мышь…» beside the bag.
#[test]
fn every_key_can_be_told_from_every_other() {
    let keys = all_keys();
    let mut names: Vec<String> = keys.iter().map(|key| super::keys::name(*key)).collect();
    names.sort_unstable();
    let twice = names.windows(2).find(|two| two[0] == two[1]);
    assert_eq!(twice, None);
    // One of them at a time, as in a game: no two commands have the same key.
    let mut stages = [
        (fighting(), Command::Heal),
        (fighting(), Command::Escape),
        (
            Stage::new(world(WorldKind::Town, vec2(23.9, 11.75))),
            Command::Portal,
        ),
        (settings(Place::Town, None), Command::Ability),
    ];
    stages[0].0.view.me.heals = bundle().content.rules.player.heal_max;
    for (stage, command) in &mut stages {
        for key in &keys {
            stage.settings.keys = Settings::default().keys;
            stage.settings.keys.insert(*command, *key);
            let painted = stage.settled();
            painted.find(&super::keys::name(*key));
            assert_eq!(painted.cut, [""; 0], "{command:?}");
        }
    }
}

/// The frame of egui around it, too: the mouse is on the panel wherever this is.
#[test]
fn the_panel_is_as_large_as_its_place() {
    for (kind, bag) in [
        (WorldKind::Town, false),
        (WorldKind::Arena, false),
        (WorldKind::Arena, true),
    ] {
        let mut stage = full(kind);
        if !bag {
            stage.view.loot.clear();
        }
        stage.settled();
        let id = egui::Id::unique("panel");
        let area = stage.ctx.memory(|memory| memory.area_rect(id)).unwrap();
        assert_eq!(area, stage.panel(), "{kind:?}");
    }
}

#[test]
fn large_numbers_fit() {
    let mut stage = fighting();
    (stage.view.me.hp, stage.view.me.max_hp) = (1234.0, 1234.0);
    (stage.view.me.mp, stage.view.me.max_mp) = (999.0, 999.0);
    stage.auto = true;
    let painted = stage.settled();
    let row = ["1234/1234", "авто", "999/999"].map(|text| painted.find(text));
    let corner = stage.panel().left();
    assert!(row[0].left() >= corner + 30.0 && row[2].right() <= corner + 141.5);
    for two in row.windows(2) {
        assert!(two[0].right() + 1.0 < two[1].left(), "{row:?}");
        assert!((two[0].center().y - two[1].center().y).abs() < 2.0);
    }
    let colours = ["1234/1234", "999/999"].map(|text| painted.colour(text));
    let (health, mana) = (
        Color32::from_rgb(0x8f, 0xe3, 0x94),
        Color32::from_rgb(0x9c, 0xc8, 0xff),
    );
    assert_eq!(colours, [health, mana]);
}

#[test]
fn the_tubes_are_as_full_as_the_player_is_well() {
    for (window, more) in [(uvec2(1280, 720), 0.0), (uvec2(1280, 960), 120.0)] {
        let fills = |share: f32| {
            let mut view = world(WorldKind::Town, vec2(20.0, 15.0));
            (view.me.hp, view.me.mp) = (200.0 * share, 100.0 * share);
            let mut stage = Stage::new(view);
            stage.window = window;
            let painted = stage.settled();
            ["tube_hp", "tube_mp"].map(|name| {
                let quads = painted.quads.iter().filter(|quad| quad.texture == name);
                quads.map(|quad| quad.to).next()
            })
        };
        let whole = fills(1.0).map(Option::unwrap);
        // Without the wood above and below, which is thinner for the thinner one.
        let heights = [324.0, 325.5].map(|height| 2.0 * (height + more));
        for (number, (tube, height)) in whole.into_iter().zip(heights).enumerate() {
            assert!(
                (tube.height() - height).abs() <= 1.0,
                "{tube} is not {height}"
            );
            let half = fills(0.5)[number].unwrap();
            assert!((half.height() - tube.height() / 2.0).abs() <= 0.5, "{half}");
            // Whoever is alive has a pixel left.
            let drop = fills(0.001)[number].unwrap();
            assert_eq!(drop.height(), 1.0);
            for less in [half, drop] {
                assert_eq!(less.bottom(), tube.bottom(), "it grows from below");
                assert_eq!(less.x_range(), tube.x_range());
            }
            assert_eq!(fills(0.0)[number], None);
        }
    }
}

#[test]
fn the_bar_is_as_full_as_the_boss_is_well() {
    let fill = |share: f32| {
        let mut stage = fighting();
        stage.view.enemies[0].hp = share;
        let quads = stage.settled().quads.into_iter();
        let mut fills = quads.filter(|quad| quad.texture == "bar_boss");
        fills.next().map(|quad| quad.to)
    };
    let whole = fill(1.0).unwrap();
    // Without the wood at both ends.
    assert!((whole.width() - 2.0 * 104.0).abs() <= 1.0, "{whole}");
    let (half, last) = (fill(0.5).unwrap(), fill(0.001).unwrap());
    assert!((half.width() - whole.width() / 2.0).abs() <= 0.5, "{half}");
    // A boss that is still there has a pixel left.
    assert_eq!(last.width(), 1.0);
    for less in [half, last] {
        assert_eq!(less.left(), whole.left());
        assert_eq!(less.y_range(), whole.y_range());
    }
    assert_eq!(fill(0.0), None);
}

#[test]
fn in_the_town_the_buttons_take_the_place_of_the_boss() {
    let town = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    let painted = town.settled();
    assert!(town.on_panel(&painted, "bar").is_empty());
    let buttons = town.on_panel(&painted, "button");
    assert_eq!(buttons.len(), 2);
    let place = Rect::from_min_max(Pos2::new(31.0, 127.0), Pos2::new(141.0, 148.0));
    for button in buttons {
        assert!(place.expand(0.5).contains_rect(button), "{button}");
        assert!((button.size() - egui::vec2(54.0, 20.0)).abs().max_elem() <= 0.5);
    }
    assert_eq!(town.click("Персонажи"), Some(ClientMsg::ToMenu));
    assert_eq!(town.change("Настройки"), Some(Change::Open));

    let fight = fighting();
    let painted = fight.settled();
    assert!(fight.on_panel(&painted, "button").is_empty());
    painted.find("Заводная мышь");
    // Without a boss, nothing else comes to its place or moves.
    let mut empty = fighting();
    empty.view.enemies.clear();
    let without = empty.settled();
    assert!(empty.on_panel(&without, "bar").is_empty());
    for name in ["slot", "tube", "map_frame", "key"] {
        let places = [(&fight, &painted), (&empty, &without)];
        let [there, gone] = places.map(|(stage, painted)| stage.on_panel(painted, name));
        assert_eq!(there, gone, "{name}");
    }
}

/// So much of the field around the player is free of everything but the fight, in points.
const FIGHT: f32 = 180.0;

/// Everything that the player can be told in the world, also what only developers ask for.
fn messages() -> Vec<&'static str> {
    use protocol::{Notice, Refusal};
    use sim::inventory::InvReject::*;
    use sim::world::DevReject;
    let things = [BagFull, StatAtCap, WrongSlot, WrongPlace, Nothing, TooFar];
    let things = things.map(Notice::Inv);
    let others = [
        Notice::PortalTooFar,
        Notice::NoPortal,
        Notice::SaveFailed,
        Notice::TooFast,
    ];
    let developers = [
        DevReject::Unknown,
        DevReject::NoBoss,
        DevReject::BagFull,
        DevReject::Blocked,
        DevReject::Leaving,
    ];
    let developers = developers.map(Notice::Dev);
    let notices = things.into_iter().chain(others).chain(developers);
    let own = [
        Refusal::ArenaLocked.text(),
        UNKNOWN,
        UNSAVED,
        // As `client` writes it, with the most that there is.
        "Новый уровень: 20",
    ];
    notices.map(Notice::text).chain(own).collect()
}

/// As it is for everyone who has not asked for anything.
#[test]
fn a_fight_has_room_around_the_player() {
    for window in WINDOWS {
        let mut stage = fighting();
        stage.window = window;
        stage.auto = true;
        stage.view.bad_link = true;
        assert_room_to_fight(&stage, &stage.settled(), "nothing");
        for bag in [false, true] {
            if bag {
                stage.view.loot = vec![things::heap(stage.view.me.pos)];
            }
            for message in messages() {
                stage.view.notice = Some(message.to_owned());
                // egui writes a warning if something has another size in every single frame.
                stage.pass(Vec::new());
                let painted = stage.pass(Vec::new());
                painted.find(message);
                assert_room_to_fight(&stage, &painted, message);
            }
        }
    }
}

#[track_caller]
fn assert_room_to_fight(stage: &Stage, painted: &Painted, what: &str) {
    for rect in &painted.rects {
        for sight in [Sight::Ahead, Sight::Centered] {
            let place = sight.place();
            let player = stage.field().center() + egui::vec2(place.x, place.y);
            let distance = rect.distance_to_pos(player);
            let window = stage.window;
            assert!(
                distance >= FIGHT,
                "{rect} is {distance} away in {window}, {what}"
            );
        }
    }
}

/// Regression guard: whoever aimed to the right got the card of the stats over the fight.
#[test]
fn nothing_opens_over_the_fight_while_the_player_shoots() {
    for window in WINDOWS {
        let mut stage = fighting();
        stage.window = window;
        let painted = stage.settled();
        let scale = viewport(window).scale;
        let first = |name| {
            let quad = painted.quads.iter().find(|quad| quad.texture == name);
            quad.unwrap().to / scale
        };
        let tubes = [
            ("the health", first("tube_hp")),
            ("the mana", first("tube_mp")),
            ("the sign of the health", first("stat_hp")),
            ("the sign of the mana", first("stat_mp")),
        ];
        let others = [
            ("the name", painted.find("Солдатик")),
            ("a number", painted.find("131/200")),
            ("a stat", painted.picture("stat_dex") / scale),
            ("a thing", painted.picture("armor_t4") / scale),
        ];
        let trigger = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let aim = stage.field().center();
        for (what, place) in tubes.into_iter().chain(others) {
            stage.pass(vec![Event::PointerMoved(aim)]);
            stage.pass(vec![trigger(aim, true)]);
            stage.pass(vec![Event::PointerMoved(place.center())]);
            assert_room_to_fight(&stage, &stage.settled(), what);
            stage.pass(vec![trigger(place.center(), false)]);
        }
        // No button tells here that the player aims.
        stage.auto = true;
        for (what, place) in tubes {
            stage.pass(vec![Event::PointerMoved(place.center())]);
            assert_room_to_fight(&stage, &stage.settled(), what);
        }
    }
}

// --- Beside the fight ------------------------------------------------------------------------------

/// Everything that the corner and the panel can hold at once.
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

/// What is neither in the corner nor beside the panel or on it would cover the fight.
#[track_caller]
fn assert_field_is_free(stage: &Stage, painted: &Painted) {
    let (field, screen) = (stage.field(), stage.screen());
    for rect in &painted.rects {
        let corner = rect.right() <= field.left() + 130.5;
        let panel = rect.left() >= field.right() - 130.5;
        assert!(corner || panel, "{rect} in {}", stage.window);
        let inside = screen.expand(0.5).contains_rect(*rect);
        assert!(inside, "{rect} in {}", stage.window);
    }
}

#[test]
fn the_corner_and_the_panel_keep_to_their_places() {
    for window in WINDOWS {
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
            let mut painted = stage.settled();
            for thing in ["musket_t4", "pot_wis", "ring_t3", "armor_t4"] {
                assert!(painted.quads.iter().any(|quad| quad.texture == thing));
            }
            // The message is too long for the line.
            assert_eq!(stage.cards(&painted).len(), 1);
            if pointed {
                painted = stage.point_at("musket_t4");
                painted.find("Гвардейский мушкет");
                assert_eq!(stage.cards(&painted).len(), 2);
            }
            assert!(painted.rects.len() > 20, "the panel is missing");
            // To the last pixel.
            let Viewport { scale, origin, .. } = viewport(window);
            let corner = stage.corner(&painted) * scale;
            let off = corner.min.to_vec2() - egui::vec2(origin.x as f32, origin.y as f32);
            assert!(off.abs().max_elem() < 0.01, "{corner} in {window}");
            let panel = stage.on_panel(&painted, "panel")[0];
            let panel = panel.translate(stage.panel().min.to_vec2()) * scale;
            let end = (window - origin).as_vec2();
            for (side, expected) in [
                (panel.left(), corner.left() + stage.field().width() * scale),
                (panel.top(), origin.y as f32),
                (panel.right(), end.x),
                (panel.bottom(), end.y),
            ] {
                assert!((side - expected).abs() < 1.0, "{panel} in {window}");
            }
            assert_field_is_free(&stage, &painted);
        }
    }
}

#[test]
fn long_names_of_keys_stay_in_the_corner() {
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
    ] {
        stage.settings.keys.insert(command, key.into());
    }
    let painted = stage.settled();
    for arrow in ["↑", "←", "↓", "→"] {
        painted.find(arrow);
    }
    let font = egui::FontId::new(7.5, bold());
    assert!(stage.ctx.fonts_mut(|fonts| fonts.has_glyphs(&font, "↑←↓→")));
    assert_field_is_free(&stage, &painted);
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
        let mut stage = Stage::new(world(WorldKind::Arena, vec2(20.0, 15.0)));
        stage.view.me.heals = 12;
        stage.settings.keys.insert(Command::Heal, key.into());
        let painted = stage.settled();
        let count = painted.find("×12");
        let name = painted.find("Солдатик");
        let cup = painted.picture("heal") / viewport(stage.window).scale;
        let corner = stage.panel().min.to_vec2();
        // The other one is that of the way home.
        let key = stage.on_panel(&painted, "key")[0].translate(corner);
        assert!(name.right() <= cup.left(), "{name} covers the tea");
        assert!(cup.right() <= count.left() && count.right() <= key.left());
    }
    // The list of the keys has room for letters of the usual size.
    let mut stage = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    let keys = &mut stage.settings.keys;
    keys.insert(Command::Heal, KeyCode::NumpadBackspace.into());
    let painted = stage.settled();
    let names = painted.texts.iter();
    let names = names.filter(|(text, _)| text == "Num Bksp");
    let widths: Vec<f32> = names.map(|(_, rect)| rect.width()).collect();
    let font = egui::FontId::new(7.5, bold());
    let whole = stage.ctx.fonts_mut(|fonts| {
        let name = "Num Bksp".to_owned();
        fonts.layout_no_wrap(name, font, TEXT).size().x
    });
    let [small, full] = widths[..] else {
        panic!("{widths:?}")
    };
    assert!((full - whole).abs() < 2.0, "{full} of {whole}");
    assert!(small < full - 2.0, "{small} of {whole}");
}

#[test]
fn the_panel_tells_of_the_character_and_the_place() {
    let town = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0))).settled();
    for text in [
        "Солдатик",
        "131/200",
        "80/100",
        "×2",
        "F",
        "Кукольный дом",
        DOORS,
    ] {
        town.find(text);
    }
    let by_portal = Stage::new(by_the_door()).settled();
    by_portal.find("X");
    assert!(!by_portal.text().contains(DOORS));
    // The line names the place behind this door. The list of the keys is for all the doors.
    let ways = by_portal.texts.iter();
    assert_eq!(ways.filter(|(text, _)| text == "на ковёр").count(), 1);
    by_portal.find("в дверцу");
    let by_attic = Stage::new(world(WorldKind::Town, vec2(20.25, 11.25))).settled();
    by_attic.find("X");
    by_attic.find("на чердак");
    assert!(!by_attic.text().contains("на ковёр"));
    let arena = Stage::new(world(WorldKind::Arena, vec2(20.0, 20.0))).settled();
    for text in ["Ковёр", "домой", "R"] {
        arena.find(text);
    }
    // The key is higher than the line, but in the middle of it.
    let off = arena.find("R").center().y - town.find(DOORS).center().y;
    assert!(off.abs() < 0.6, "{off}");
    // Of a boss and its round there is nothing to tell.
    let attic = Stage::new(world(WorldKind::Attic, vec2(20.0, 20.0))).settled();
    for text in ["Чердак", "домой", "R"] {
        attic.find(text);
    }
    for other in ["Ковёр", "Круг", "Босс"] {
        assert!(!attic.text().contains(other), "{other}");
    }
}

/// Regression guard: only the doors of the town told of their key.
#[test]
fn the_doors_of_the_attic_tell_of_their_key_too() {
    let mut stage = with_hints(WorldKind::Attic, false);
    let doors = stage.bundle.maps["attic"].portals.clone();
    assert!(!doors.is_empty());
    for door in doors {
        stage.view.me.pos = door.centre;
        let at_the_door = stage.settled();
        at_the_door.find("Чердак");
        assert_eq!(stage.line(&at_the_door), ["X", "домой"]);
        // A step away from it there is only the key that works anywhere.
        stage.view.me.pos = door.centre + vec2(0.0, door.radius + PORTAL_REACH + 0.1);
        let beside = stage.settled();
        assert_eq!(stage.line(&beside), ["R", "домой"]);
        assert!(!beside.texts.iter().any(|(text, _)| text == "X"));
    }
}

/// Regression guard: the server lets in whoever is half a tile from the edge of a door, but the line
/// told of the key only on the door itself.
#[test]
fn the_key_of_a_door_is_told_as_far_as_it_works() {
    for (kind, home) in [(WorldKind::Town, None), (WorldKind::Attic, Some("домой"))] {
        let mut stage = with_hints(kind, false);
        let map = if kind == WorldKind::Town {
            "town"
        } else {
            "attic"
        };
        let doors = stage.bundle.maps[map].portals.clone();
        assert!(!doors.is_empty());
        for door in doors {
            let way = home.unwrap_or(way_to(door.to));
            for beside in [0.0, PORTAL_REACH - 0.1] {
                stage.view.me.pos = door.centre + vec2(0.0, door.radius + beside);
                let near = stage.settled();
                assert_eq!(
                    stage.line(&near),
                    ["X", way],
                    "{beside} from a door of {map}"
                );
            }
            stage.view.me.pos = door.centre + vec2(0.0, door.radius + PORTAL_REACH + 0.1);
            let far = stage.settled();
            assert!(
                !stage.line(&far).contains(&"X".to_owned()),
                "a door of {map}"
            );
        }
    }
}

/// Regression guard: where there are several doors, the key was said to lead to the rug.
#[test]
fn the_key_of_the_doors_is_told_for_all_of_them() {
    let keys = said_on_field(&Stage::new(world(WorldKind::Town, vec2(20.0, 15.0))));
    let row = keys.iter().position(|text| text == "в дверцу");
    assert_eq!(row.map(|row| keys[row - 1].as_str()), Some("X"), "{keys:?}");
}

#[test]
fn the_panel_tells_of_the_stats() {
    let mut stage = fighting();
    let cap = stage.bundle.content.classes[&stage.character.class].cap;
    stage.character.base.def = cap.def;
    let Character { base, gear, .. } = &stage.character;
    let whole = effective_stats(base, gear, &stage.bundle.content);
    assert_ne!(whole.def, base.def, "the clothes add nothing");
    let painted = stage.settled();
    let corner = stage.panel().min.to_vec2();
    for (sign, number, colour) in [
        ("stat_hp", whole.hp, TEXT),
        ("stat_mp", whole.mp, TEXT),
        ("stat_atk", whole.atk, TEXT),
        // No potion raises it any more.
        ("stat_def", whole.def, GOOD),
        ("stat_spd", whole.spd, TEXT),
        // The main one of the soldier.
        ("stat_dex", whole.dex, MAIN_STAT),
        ("stat_vit", whole.vit, TEXT),
        ("stat_wis", whole.wis, TEXT),
    ] {
        let sign = *stage.on_panel(&painted, sign).last().unwrap();
        let beside = sign.right_center() + corner + egui::vec2(8.0, 0.0);
        let mut texts = painted.texts.iter().zip(&painted.colours);
        let found = texts.find(|((_, rect), _)| rect.expand(2.0).contains(beside));
        let ((text, _), found) = found.expect("no number beside the sign");
        assert_eq!((text, *found), (&number.to_string(), colour));
    }
}

/// In the town, with that level and experience.
fn experienced(level: u8, xp: u32) -> Stage {
    let mut stage = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    (stage.character.level, stage.character.xp) = (level, xp);
    stage
}

/// The bar of experience, in points from the corner of the panel.
const EXPERIENCE: egui::Vec2 = egui::vec2(102.0, 185.0);

/// On the left of the bar of experience, below the numbers and apart from every other text.
#[track_caller]
fn assert_level_stands_apart(stage: &Stage, painted: &Painted, level: &str) {
    let corner = stage.panel().min.to_vec2();
    let place = painted.find(level).translate(-corner);
    assert!((place.left() - 31.0).abs() < 1.5, "{place}");
    assert!(place.right() <= 63.0, "{place}");
    assert!((place.center().y - 185.0).abs() < 2.0, "{place}");
    let place = place.translate(corner);
    let others = painted.texts.iter().filter(|(text, _)| text != level);
    for (text, other) in others {
        assert!(!place.expand(0.5).intersects(*other), "{text:?} at {other}");
    }
}

/// Regression guard: it was a bare number between health and mana, and the owner did not see a level
/// in it.
#[test]
fn the_level_says_that_it_is_one() {
    let max = bundle().content.rules.levels.max;
    let mut stage = experienced(max, 0);
    (stage.view.me.hp, stage.view.me.max_hp) = (999.0, 999.0);
    (stage.view.me.mp, stage.view.me.max_mp) = (999.0, 999.0);
    stage.auto = true;
    for window in [uvec2(640, 360), uvec2(1280, 720), uvec2(1003, 1400)] {
        stage.window = window;
        let painted = stage.settled();
        let level = painted.find(&format!("Ур. {max}"));
        assert_eq!(painted.colour(&format!("Ур. {max}")), ACCENT);
        for text in ["999/999", "авто"] {
            let mut found = painted.texts.iter().filter(|(other, _)| other == text);
            assert!(found.clone().count() > 0, "{text}");
            assert!(
                found.all(|(_, rect)| !rect.intersects(level)),
                "{text} {level}"
            );
        }
        assert_level_stands_apart(&stage, &painted, &format!("Ур. {max}"));
        assert_panel_is_tidy(&stage, &painted);
        // Its picture is drawn pixel for pixel, so the height is that of whole pixels.
        let pixel = 1.0 / viewport(window).scale;
        let height = stage.on_panel(&painted, "bar_xp")[0].height();
        assert!(
            (height - 6.0).abs() <= pixel / 2.0 + 0.01,
            "{height} in {window}"
        );
    }
}

#[test]
fn the_level_stands_where_it_is_whether_auto_fire_is_on() {
    let mut stage = experienced(7, 180);
    let before = stage.settled().find("Ур. 7");
    assert_level_stands_apart(&stage, &stage.settled(), "Ур. 7");
    stage.auto = true;
    assert_eq!(stage.settled().find("Ур. 7"), before);
}

#[test]
fn the_level_tells_of_the_experience_too() {
    let max = bundle().content.rules.levels.max;
    for (level, xp, told) in [
        (7, 180, "Уровень 7 · Опыт: 180/540"),
        (max, 0, "Уровень 20"),
    ] {
        let stage = experienced(level, xp);
        let place = stage.settled().find(&format!("Ур. {level}"));
        stage.pass(vec![Event::PointerMoved(place.center())]);
        stage.settled().find(told);
        stage.pass(vec![Event::PointerMoved(stage.field().center())]);
        assert!(!stage.settled().text().contains("Уровень"));
    }
}

#[test]
fn auto_stays_in_the_middle_of_the_numbers() {
    let mut stage = experienced(7, 180);
    stage.auto = true;
    for most in [200.0, 999.0] {
        (stage.view.me.hp, stage.view.me.max_hp) = (most, most);
        (stage.view.me.mp, stage.view.me.max_mp) = (most, most);
        let middle = stage.settled().find("авто").center().x - stage.panel().left();
        assert!((middle - 86.0).abs() < 1.0, "{middle}");
    }
}

#[test]
fn pointing_at_auto_tells_nothing_of_the_level() {
    let mut stage = experienced(7, 180);
    stage.auto = true;
    let auto = stage.settled().find("авто");
    for x in [auto.center().x, auto.right() - 0.5] {
        stage.pass(vec![Event::PointerMoved(Pos2::new(x, auto.center().y))]);
        assert!(!stage.settled().text().contains("Уровень"), "at {x}");
    }
}

#[test]
fn the_panel_tells_of_the_experience() {
    let stage = experienced(7, 180);
    let painted = stage.settled();
    let fill = stage.on_panel(&painted, "bar_xp")[0];
    assert!((fill.left() - 64.0).abs() < 0.5, "{fill}");
    assert!((fill.width() - 77.0 / 3.0).abs() < 0.6, "{fill}");
    assert!(!painted.text().contains("180"), "{}", painted.text());
    let corner = stage.panel().min;
    stage.pass(vec![Event::PointerMoved(corner + EXPERIENCE)]);
    stage.settled().find("Опыт: 180/540");
    stage.pass(vec![Event::PointerMoved(stage.field().center())]);
    assert!(!stage.settled().text().contains("Опыт"));
}

#[test]
fn on_the_last_level_the_bar_is_full_and_there_are_no_numbers() {
    let max = bundle().content.rules.levels.max;
    let stage = experienced(max, 0);
    let painted = stage.settled();
    let fill = stage.on_panel(&painted, "bar_xp")[0];
    assert!((fill.width() - 77.0).abs() < 0.5, "{fill}");
    let corner = stage.panel().min;
    stage.pass(vec![Event::PointerMoved(corner + EXPERIENCE)]);
    let painted = stage.settled();
    painted.find("Уровень 20");
    assert!(!painted.text().contains("Опыт"), "{}", painted.text());
}

/// No potion raises it any more, which is news even for the main one.
#[test]
fn a_main_stat_at_its_cap_looks_capped() {
    let mut stage = fighting();
    let cap = stage.bundle.content.classes[&stage.character.class].cap;
    stage.character.base.dex = cap.dex;
    let painted = stage.settled();
    let sign = *stage.on_panel(&painted, "stat_dex").last().unwrap();
    let beside = sign.right_center() + stage.panel().min.to_vec2() + egui::vec2(8.0, 0.0);
    let mut texts = painted.texts.iter().zip(&painted.colours);
    let found = texts.find(|((_, rect), _)| rect.expand(2.0).contains(beside));
    assert_eq!(found.map(|(_, colour)| *colour), Some(GOOD));
}

/// How the arena looks in every phase, with the texts that belong to it.
fn phases() -> Vec<(ViewState, Vec<&'static str>)> {
    let boss = |hp| EnemyView {
        id: EntityId(900),
        kind: EnemyDefId("windup_mouse".to_owned()),
        pos: vec2(20.0, 15.0),
        pose: String::new(),
        hp,
        boss: true,
        warning: false,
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
            vec!["Ковёр, круг 1", "Заводная мышь через 4 с", "домой"],
        ),
        // The longest of the names.
        (
            countdown(2),
            0,
            None,
            vec!["Ковёр, круг 2", "Чёртик из табакерки через 4 с", "домой"],
        ),
        // The boss is there a little sooner than the news of the fight.
        (
            countdown(1),
            0,
            Some(1.0),
            vec!["Ковёр, круг 1", "Заводная мышь", "домой"],
        ),
        (
            fight(1),
            1,
            Some(0.4152),
            vec!["Круг 1, заход 2", "Заводная мышь", "домой"],
        ),
        (
            loot(1),
            11,
            None,
            vec!["Круг 1, заход 12", "Следующий через 4 с", "домой"],
        ),
        (
            loot(3),
            11,
            None,
            vec!["Круг 3, заход 12", "Новый заход через 4 с", "домой"],
        ),
        // For a moment after the content has changed, a round may be one that it does not have.
        (
            countdown(200),
            0,
            None,
            vec!["Ковёр, круг 200", "Босс через 4 с", "домой"],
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
fn the_panel_tells_how_the_fight_stands() {
    for (view, texts) in phases() {
        let phase = view.phase;
        let fighting = !view.enemies.is_empty();
        let stage = Stage::new(view);
        let painted = stage.settled();
        for text in texts {
            painted.find(text);
        }
        let bar = painted.quads.iter().any(|quad| quad.texture == "bar_boss");
        assert_eq!(bar, fighting, "{phase:?}");
        let mut texts = painted.texts.iter();
        let countdown = texts.find(|(text, _)| text.contains("через"));
        assert_eq!(countdown.is_none(), fighting, "{phase:?}");
        // In the place of the name of the boss.
        if let Some((_, place)) = countdown {
            let place = place.center() - stage.panel().min;
            assert!((place.y - 131.5).abs() < 1.0, "{place} in {phase:?}");
        }
    }
}

fn by_the_door() -> ViewState {
    world(WorldKind::Town, vec2(23.9, 11.75))
}

/// From the last line of the table to the first: each comes before all that are above it here.
#[test]
fn the_line_tells_what_matters_most() {
    for (kind, mut calm) in [
        (WorldKind::Arena, vec!["R", "домой"]),
        (WorldKind::Town, vec![DOORS]),
    ] {
        let mut stage = Stage::new(world(kind, vec2(20.0, 15.0)));
        stage.view.tick = 1000.0;
        assert_eq!(stage.line(&stage.settled()), calm);
        if kind == WorldKind::Town {
            stage.view.me.pos = by_the_door().me.pos;
            calm = vec!["X", "на ковёр"];
            assert_eq!(stage.line(&stage.settled()), calm);
        } else {
            // A countdown has a place of its own.
            for (view, _) in phases() {
                let fight = Stage::new(view);
                assert_eq!(fight.line(&fight.settled()), calm);
            }
        }
        // From here on, with the sign of a bad link before every text and without it.
        let tells = |stage: &mut Stage, expected: &[&str]| {
            for bad_link in [false, true] {
                stage.view.bad_link = bad_link;
                let painted = stage.settled();
                assert_eq!(stage.line(&painted), expected, "{bad_link}");
                let signs = stage.on_panel(&painted, "icon_link");
                assert_eq!(signs.len(), usize::from(bad_link));
                let first = painted.find(expected[0]).left() - stage.panel().left();
                for sign in signs {
                    assert!((sign.left() - 31.0).abs() < 1.0, "{sign}");
                    assert!((sign.center().y - 288.0).abs() < 1.0, "{sign}");
                    assert!(sign.right() < first, "{sign} {first}");
                }
            }
        };
        stage.view.bad_link = true;
        assert_eq!(stage.line(&stage.settled()), ["Плохая связь"]);
        let me = stage.view.me.pos;
        for (until, hidden, text) in [
            (None, 0, "Мешок"),
            (None, 3, "Мешок +3"),
            (Some(1000 + 12 * 60), 0, "Мешок, 12 с"),
            (Some(1000 + 11 * 60 + 1), 3, "Мешок +3, 12 с"),
        ] {
            let mut bag = things::heap(me);
            bag.items.truncate(8 + hidden);
            bag.until = until;
            // Another one, or its things would stay where they were.
            bag.id.0 += until.unwrap_or(0) + hidden as u32;
            stage.view.loot = vec![bag];
            tells(&mut stage, &[text]);
        }
        // The youngest first.
        stage.unsaved = Some("Не записано");
        tells(&mut stage, &["Не записано"]);
        stage.view.notice = Some("Подойдите ближе к мешку".to_owned());
        tells(&mut stage, &["Подойдите ближе к мешку"]);
        stage.character = things::rich();
        let things = Things {
            you: stage.you,
            character: &stage.character,
            bag: None,
            content: &stage.bundle.content,
        };
        let unknown = Press::Left(Spot::Backpack(6));
        for _ in 0..2 {
            stage.hands.borrow_mut().press(unknown, things);
        }
        let painted = stage.settled();
        assert_eq!(stage.line(&painted), [""; 0]);
        assert_eq!(said_on_field_in(&stage, painted).last().unwrap(), UNKNOWN);
    }
}

/// Whoever stands at a bag while the next boss is on its way has to know of both.
#[test]
fn countdown_bad_link_name_and_bag_are_there_at_once() {
    let pauses = phases().into_iter().map(|(view, _)| view);
    let mut pauses = pauses.filter(|view| matches!(view.phase, ArenaPhase::Loot { round: 1, .. }));
    let mut stage = Stage::new(pauses.next().unwrap());
    stage.character = things::rich();
    stage.auto = true;
    stage.view.tick = 1000.0 - 9.0 * 60.0;
    stage.view.bad_link = true;
    let mut bag = things::heap(stage.view.me.pos);
    bag.until = Some(1000 + 3 * 60);
    stage.view.loot = vec![bag];
    for window in WINDOWS {
        stage.window = window;
        let painted = stage.settled();
        for text in ["Солдатик", "Следующий через 9 с", "Мешок +3, 12 с"]
        {
            painted.find(text);
        }
        assert_eq!(stage.on_panel(&painted, "icon_link").len(), 1, "{window}");
        assert_eq!(stage.on_panel(&painted, "slot").len(), 20, "{window}");
        assert_panel_is_tidy(&stage, &painted);
        assert!(stage.on_field(&painted).is_empty());
    }
}

/// What the line has no room for is not cut and covers nothing of the panel.
#[test]
fn a_message_that_is_too_long_gets_a_card() {
    for (kind, bag) in [
        (WorldKind::Town, false),
        (WorldKind::Town, true),
        (WorldKind::Arena, false),
        (WorldKind::Arena, true),
    ] {
        let mut stage = Stage::new(world(kind, vec2(20.0, 15.0)));
        stage.character = things::rich();
        if bag {
            stage.view.loot = vec![things::heap(stage.view.me.pos)];
        }
        let calm = stage.settled();
        assert!(stage.cards(&calm).is_empty());
        stage.unsaved = Some(UNSAVED);
        for window in WINDOWS {
            stage.window = window;
            let painted = stage.settled();
            assert_eq!(painted.cut, [""; 0]);
            let [card] = stage.cards(&painted)[..] else {
                panic!("one card expected in {window}");
            };
            assert!(card.contains_rect(painted.find(UNSAVED)), "{card}");
            assert!((card.right() - stage.panel().left()).abs() < 0.5, "{card}");
            assert!(stage.field().expand(0.5).contains_rect(card), "{card}");
            let slots = stage.on_panel(&painted, "slot").len();
            assert_eq!(slots, if bag { 20 } else { 12 });
            assert_eq!(stage.line(&painted), [""; 0], "{window}");
        }
    }
    // Each of them is in the one place or in the other, and a bag takes no room from it.
    for message in messages() {
        let in_line = [false, true].map(|bag| {
            let mut stage = fighting();
            stage.view.notice = Some(message.to_owned());
            if bag {
                stage.view.loot = vec![things::heap(stage.view.me.pos)];
            }
            let painted = stage.settled();
            assert_eq!(painted.cut, [""; 0]);
            let in_line = stage.line(&painted).contains(&message.to_owned());
            let in_card = said_on_field_in(&stage, painted).contains(&message.to_owned());
            assert!(in_line != in_card, "{message}: {in_line} {in_card}");
            in_line
        });
        assert_eq!(in_line[0], in_line[1], "{message}");
    }
}

/// Regression guard: it stands on the field for seconds, and a shot that began there did not go off.
#[test]
fn a_shot_goes_through_the_card_of_a_message() {
    let mut stage = fighting();
    stage.view.notice = Some(protocol::Notice::SaveFailed.text().to_owned());
    let painted = stage.settled();
    let [card] = stage.cards(&painted)[..] else {
        panic!("one card expected");
    };
    let pos = card.center();
    assert!(!stage.covers(pos), "{card}");
    let trigger = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    for event in [Event::PointerMoved(pos), trigger(true), trigger(false)] {
        stage.pass(vec![event]);
        let cursor = stage.pass(Vec::new()).cursor;
        assert_eq!(cursor, egui::CursorIcon::Crosshair);
    }
}

/// Regression guard: with the settings open, a message without room in the line was told nowhere.
#[test]
fn a_message_that_is_too_long_is_shortened_beside_the_settings() {
    let mut stage = settings(Place::Town, None);
    for message in messages() {
        stage.view.notice = Some(message.to_owned());
        for window in WINDOWS {
            stage.window = window;
            let painted = stage.settled();
            assert_eq!(stage.line(&painted), [message], "{window}");
            let width = painted.find(message).width();
            assert!(width < 110.5, "{message} is {width} wide in {window}");
        }
    }
}

/// The settings say it in full, and the line beside them would only cut it.
#[test]
fn unsaved_settings_are_told_once() {
    let mut stage = settings(Place::Town, None);
    let calm = stage.line(&stage.settled());
    stage.unsaved = Some(UNSAVED);
    let painted = stage.settled();
    let told = painted.texts.iter().filter(|(text, _)| text == UNSAVED);
    assert_eq!(told.count(), 1);
    assert_eq!(stage.line(&painted), calm);
    // What the server says has no other place.
    stage.view.notice = Some("Сюда эту вещь не положить".to_owned());
    let painted = stage.settled();
    assert_eq!(stage.line(&painted), ["Сюда эту вещь не положить"]);
}

/// While the player changes the settings, they have the field to themselves.
#[test]
fn no_card_stands_beside_the_settings() {
    let mut stage = settings(Place::Town, None);
    stage.unsaved = Some(UNSAVED);
    stage.view.notice = Some(protocol::Notice::SaveFailed.text().to_owned());
    stage.character = things::rich();
    let places = ["armor_t4", "stat_dex"];
    for picture in places {
        let painted = stage.point_at(picture);
        // Only the settings themselves.
        assert_eq!(stage.on_field(&painted).len(), 1, "{picture}");
    }
}

/// Also with the list of the keys: what comes at the player from below is seen all the way.
#[test]
fn the_corner_reaches_down_to_the_middle_on_the_rug_at_most() {
    for (view, _) in phases() {
        let phase = view.phase;
        let mut stage = Stage::new(view);
        stage.settings.hints_in_fight = true;
        let corner = stage.corner(&stage.settled());
        assert!(corner.is_positive());
        let middle = stage.field().center().y;
        assert!(corner.bottom() <= middle, "{corner} in {phase:?}");
    }
}

#[test]
fn from_the_town_there_is_a_way_back_to_the_characters() {
    let town = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    let painted = town.settled();
    // In the list of the keys, too.
    painted.find("Esc");
    painted.find("к персонажам");
    assert_eq!(town.click("Персонажи"), Some(ClientMsg::ToMenu));

    // On the rug, the way home comes first.
    let mut rug = Stage::new(world(WorldKind::Arena, vec2(20.0, 20.0)));
    rug.settings.hints_in_fight = true;
    let rug = rug.settled();
    rug.find("ходить");
    assert!(!rug.text().to_lowercase().contains("персонаж"));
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

/// It stands where the list of the keys is.
#[test]
fn the_corner_shows_a_report_and_the_key_that_closes_it() {
    let calm = Stage::new(world(WorldKind::Arena, vec2(20.0, 20.0))).settled();
    assert!(!calm.text().contains("убрать"));

    let mut stage = full(WorldKind::Arena);
    stage.settled().find("убрать");
    stage.settings.hints_in_fight = true;
    let painted = stage.settled();
    assert!(!painted.text().contains("ходить"));
    let report = painted.find(stage.report.as_deref().unwrap());
    let close = painted.find("убрать");
    let corner = stage.corner(&painted);
    assert!(corner.contains_rect(report) && corner.contains_rect(close));
    let beside = |rect: &Rect| (rect.center().y - close.center().y).abs() < 2.0;
    let mut texts = painted.texts.iter();
    assert!(texts.any(|(text, rect)| text == "F3" && rect.right() < close.left() && beside(rect)));
}

#[test]
fn the_corner_tells_of_the_keys_and_the_debug_numbers() {
    let mut stage = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    stage
        .settings
        .keys
        .insert(Command::Heal, KeyCode::Digit4.into());
    let calm = stage.settled();
    for key in ["W", "A", "S", "D", "Пробел", "Q", "E", "F3", "4"] {
        calm.find(key);
    }
    assert!(!calm.text().contains("Кадров в секунду"));

    let mut stage = full(WorldKind::Town);
    stage.report = None;
    let painted = stage.settled();
    let list = painted.find("ходить");
    let corner = stage.corner(&painted);
    for number in [
        "Кадров в секунду: 120",
        "Кадр: 1.2 мс, худший 1016.4",
        "Задержка: 1234 мс",
        "Запас нажатий: -120",
        "Пуль: 2345",
    ] {
        let place = painted.find(number);
        assert!(corner.contains_rect(place), "{place}");
        assert!(place.top() > list.bottom(), "{place}");
    }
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
    // On the panel, also where nothing stands.
    let panel = stage.screen().right_bottom() + egui::vec2(-20.0, -5.0);
    assert_eq!(at(panel), egui::CursorIcon::Default);
    // Unless the player goes on shooting there.
    let trigger = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    at(stage.field().center());
    stage.pass(vec![trigger(stage.field().center(), true)]);
    assert_eq!(at(panel), egui::CursorIcon::Crosshair);
    stage.pass(vec![trigger(panel, false)]);
    assert_eq!(at(panel), egui::CursorIcon::Default);
    // What begins on the panel is no shot, wherever the mouse goes with the button.
    stage.pass(vec![trigger(panel, true)]);
    assert_eq!(at(panel), egui::CursorIcon::Default);
    assert_eq!(at(stage.field().center()), egui::CursorIcon::Default);
    stage.pass(vec![trigger(stage.field().center(), false)]);
    assert_eq!(at(stage.field().center()), egui::CursorIcon::Crosshair);
    // A second button changes nothing about the first one.
    let second = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    stage.pass(vec![trigger(stage.field().center(), true)]);
    assert_eq!(at(panel), egui::CursorIcon::Crosshair);
    for pressed in [true, false] {
        stage.pass(vec![second(panel, pressed)]);
        assert_eq!(at(panel), egui::CursorIcon::Crosshair, "{pressed}");
    }
    stage.pass(vec![trigger(panel, false)]);
    assert_eq!(at(panel), egui::CursorIcon::Default);
    // The settings over the town are a menu, too.
    let open = settings(Place::Town, None);
    open.pass(vec![Event::PointerMoved(open.field().center())]);
    assert_eq!(open.settled().cursor, egui::CursorIcon::Default);
    let menu = characters(Vec::new());
    menu.pass(vec![Event::PointerMoved(menu.field().center())]);
    assert_eq!(menu.settled().cursor, egui::CursorIcon::Default);
}

/// Regression guard: a button whose release was lost on the way kept the cursor as it was all through
/// the next press.
#[test]
fn a_lost_release_is_forgotten_with_the_next_press() {
    use PointerButton::{Primary, Secondary};
    let stage = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    let (field, panel) = (stage.field().center(), stage.panel().center());
    let press = |pos, button| {
        let down = Event::PointerButton {
            pos,
            button,
            pressed: true,
            modifiers: Modifiers::NONE,
        };
        stage.pass(vec![Event::PointerMoved(pos)]);
        stage.pass(vec![down]);
        stage.pass(Vec::new()).cursor
    };
    let (aims, points) = (egui::CursorIcon::Crosshair, egui::CursorIcon::Default);
    assert_eq!(press(field, Primary), aims);
    assert_eq!(press(panel, Primary), points);
    assert_eq!(press(field, Primary), aims);
    // Another button says nothing about the first one.
    assert_eq!(press(panel, Secondary), aims);
    // When the game comes back to the front, egui knows of none that is held.
    let forget = || {
        let clear = |input: &mut egui::InputState| input.pointer = egui::PointerState::default();
        stage.ctx.input_mut(clear);
    };
    forget();
    assert_eq!(press(panel, Secondary), points);
    forget();
    assert_eq!(press(field, Primary), aims);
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
    // Below the corner there is the field again, and the panel covers nothing of it.
    assert!(!shoots_at(stage.field().min + egui::vec2(20.0, 20.0)));
    assert!(shoots_at(
        stage.field().left_bottom() + egui::vec2(20.0, -5.0)
    ));
    assert!(shoots_at(
        stage.field().right_top() + egui::vec2(-1.0, 20.0)
    ));
    // All that is beside the field is for the panel, whatever stands there.
    let beside = [stage.field().right() + 1.0, stage.screen().right() - 1.0];
    for (x, y) in beside.into_iter().flat_map(|x| [(x, 20.0), (x, 355.0)]) {
        assert!(!shoots_at(Pos2::new(x, y)), "{x}, {y}");
    }
    // So is the black bar beyond it, in a window that is wider than 12:5.
    let mut wide = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    wide.window = uvec2(3000, 1000);
    wide.settled();
    let panel = wide.screen().right_center();
    assert!(panel.x + 50.0 < wide.window.x as f32 / viewport(wide.window).scale);
    for beyond in [-1.0, 1.0, 50.0] {
        let pos = panel + egui::vec2(beyond, 0.0);
        assert!(wide.covers(pos), "{beyond} beyond the panel");
    }
    assert!(!wide.covers(wide.field().right_center() - egui::vec2(1.0, 0.0)));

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
/// change of the window, a click missed its button, and one on a panel was a shot.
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

// --- Settings --------------------------------------------------------------------------------------

/// With the list of the keys shown or hidden, wherever the player is.
fn with_hints(kind: WorldKind, shown: bool) -> Stage {
    let mut stage = Stage::new(world(kind, vec2(20.0, 20.0)));
    stage.settings.hints = shown;
    stage.settings.hints_in_fight = shown;
    stage
}

/// The settings are open there.
fn settings(place: Place, choosing: Option<Command>) -> Stage {
    let mut stage = match place {
        Place::List => characters(vec![soldier(1, 0)]),
        Place::Town => Stage::new(world(WorldKind::Town, vec2(20.0, 15.0))),
        Place::Field => Stage::new(world(WorldKind::Arena, vec2(20.0, 20.0))),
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

/// What is said on the field, from top to bottom.
fn said_on_field(stage: &Stage) -> Vec<String> {
    said_on_field_in(stage, stage.settled())
}

fn said_on_field_in(stage: &Stage, painted: Painted) -> Vec<String> {
    let edge = stage.field().right();
    let texts = painted.texts.into_iter();
    let on_field = texts.filter(|(_, rect)| rect.left() < edge);
    on_field.map(|(text, _)| text).collect()
}

#[test]
fn hidden_hints_leave_one_line_in_the_town() {
    let mut town = with_hints(WorldKind::Town, false);
    assert_eq!(said_on_field(&town), ["H", "подсказки"]);
    let key = KeyCode::F1.into();
    town.settings.keys.insert(Command::Hints, key);
    assert_eq!(said_on_field(&town), ["F1", "подсказки"]);

    // On the rug there is nothing at all.
    let rug = with_hints(WorldKind::Arena, false);
    assert_eq!(said_on_field(&rug), [""; 0]);
    for rect in rug.settled().rects {
        assert!(rect.left() >= rug.field().right() - 0.5, "{rect}");
    }

    // The debug numbers are always told, and trouble has its place on the panel.
    for mut stage in [town, rug] {
        let before = said_on_field(&stage);
        stage.view.notice = Some(protocol::Notice::PortalTooFar.text().to_owned());
        stage.view.bad_link = true;
        assert_eq!(said_on_field(&stage), before);
        stage.pace = full(WorldKind::Town).pace;
        assert_eq!(said_on_field(&stage).len(), before.len() + 5);
        // A line stands only between two things.
        let quads = stage.settled().quads;
        let edge = stage.field().right() * viewport(stage.window).scale;
        let line = |quad: &&Quad| quad.texture == "divider" && quad.to.left() < edge;
        let lines = quads.iter().filter(line).count() / 3;
        assert_eq!(lines, usize::from(!before.is_empty()));
    }
    // With the hints, the key that hides them is told in the town.
    let shown = said_on_field(&Stage::new(world(WorldKind::Town, vec2(20.0, 15.0))));
    assert!(shown.ends_with(&["H".to_owned(), "подсказки".to_owned()]));
}

/// On the rug, the list reaches the middle of the field without it.
#[test]
fn the_key_to_the_sight_is_told_in_the_town() {
    let told = |kind| {
        let painted = with_hints(kind, true).settled();
        painted.find("ходить");
        let texts = painted.texts.iter();
        let words = ["C", "обзор"];
        texts
            .filter(|(text, _)| words.contains(&text.as_str()))
            .count()
    };
    assert_eq!(told(WorldKind::Town), 2);
    assert_eq!(told(WorldKind::Arena), 0);
}

/// Regression guard: a row of its own for it moved everything below it.
#[test]
fn auto_fire_is_told_while_it_is_on() {
    for kind in [WorldKind::Town, WorldKind::Arena] {
        let mut stage = Stage::new(world(kind, vec2(20.0, 15.0)));
        let off = stage.settled();
        assert!(!off.texts.iter().any(|(text, _)| text == "авто"));
        stage.auto = true;
        let on = stage.settled();
        // Between the numbers, in the middle of the panel.
        let (left, right) = (on.find("131/200"), on.find("80/100"));
        let mark = on.find("авто");
        assert!(mark.left() > left.right() && mark.right() < right.left());
        assert!((mark.center().x - stage.panel().left() - 86.0).abs() < 1.0);
        assert!(left.y_range().contains(mark.center().y));
        // Nothing else moves.
        let others = on.texts.iter().filter(|(text, _)| text != "авто");
        assert!(others.eq(&off.texts), "{kind:?}");
        assert_eq!(on.quads, off.quads, "{kind:?}");
    }
    // Its key is in the list.
    let town = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    let keys = said_on_field(&town);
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
        let stage = || with_hints(kind, true);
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
    for kind in [WorldKind::Town, WorldKind::Arena] {
        stages.extend([true, false].map(|shown| with_hints(kind, shown)));
    }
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
    town.view.me.pos = vec2(23.9, 11.75);
    town.settled().find("ПКМ");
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

const PLACES: [Place; 3] = [Place::List, Place::Town, Place::Field];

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
        ("F3", Command::Debug),
        ("=", Command::MapCloser),
        ("-", Command::MapFarther),
        ("O", Command::Settings),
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
            ("Вращается", Change::Map(MapView::Turns)),
            ("Стоит", Change::Map(MapView::Still)),
            ("Готово", Change::Close),
        ] {
            assert_eq!(stage.change(text), Some(change), "{text}");
        }
        let view = stage.settled();
        let (what, show) = (view.find("Список клавиш"), view.find("Показать"));
        assert!(what.bottom() < show.top() && show.top() < what.bottom() + 15.0);
        // The list of the keys has such a button, too.
        let below = Rect::everything_below(view.find("Карта").bottom());
        let mut buttons = view.texts.iter();
        let hide = buttons.find(|(text, rect)| text == "Скрыть" && below.contains_rect(*rect));
        let hide = hide.expect("no such button").1.center();
        let change = stage.click_at(hide).change;
        assert_eq!(change, Some(Change::Map(MapView::Hidden)));
        assert!(!view.text().contains("Лечиться"));
        let keys = settings(place, None).settled();
        assert!(!keys.text().contains("Здоровье и мана"));
        assert!(!keys.text().contains("Список клавиш"));
    }
}

#[test]
fn every_volume_has_its_own_buttons() {
    for place in PLACES {
        let mut stage = settings_at(place, Page::Sound);
        stage.settings.volume = Volume {
            all: 75,
            effects: 25,
            music: 50,
        };
        let painted = stage.settled();
        for (what, text, all, effects, music) in [
            ("Общая громкость", "Выкл", 0, 25, 50),
            ("Общая громкость", "50", 50, 25, 50),
            ("Общая громкость", "100", 100, 25, 50),
            ("Эффекты", "Выкл", 75, 0, 50),
            ("Эффекты", "75", 75, 75, 50),
            ("Эффекты", "100", 75, 100, 50),
            ("Музыка", "Выкл", 75, 25, 0),
            ("Музыка", "25", 75, 25, 25),
            ("Музыка", "100", 75, 25, 100),
        ] {
            let label = painted.find(what);
            // The panel has such a number, too.
            let below = Rect::everything_below(label.bottom()).with_max_x(stage.field().right());
            let mut buttons = painted.texts.iter();
            let button = buttons.find(|(t, rect)| t == text && below.contains_rect(*rect));
            let button = button.expect("no such button").1.center();
            let change = stage.click_at(button).change;
            let expected = Change::Volume(Volume {
                all,
                effects,
                music,
            });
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
    // The panel is still there, and the corner would be half covered.
    painted.find("Кукольный дом");
    assert!(!painted.text().contains("ходить"));
    assert_eq!(stage.click("Персонажи"), None);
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

/// In the town beside the panel, which stays in sight.
#[test]
fn the_settings_fit_into_the_field() {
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
            let area = match place {
                Place::List => stage.screen(),
                Place::Town | Place::Field => stage.field(),
            };
            let panel = stage.ctx.memory(|memory| {
                let panel = memory.area_rect(egui::Id::unique("settings"));
                panel.expect("the settings are not there")
            });
            let inside = area.expand(0.5).contains_rect(panel);
            assert!(inside, "{panel} in {window}");
            assert!(panel.width() > 300.0, "{panel} in {window}");
            // The panel has a button of that name. It is painted before them.
            let mut texts = painted.texts.iter();
            let begin = texts.rposition(|(text, _)| text == "Настройки").unwrap();
            let own = &painted.texts[begin..];
            for (number, (text, rect)) in own.iter().enumerate() {
                assert!(panel.contains_rect(*rect), "{text:?} at {rect} in {window}");
                // Nothing is written over something else.
                for (other, place) in &own[..number] {
                    let shared = rect.shrink(1.0).intersect(place.shrink(1.0));
                    assert!(!shared.is_positive(), "{text:?} over {other:?}, {window}");
                }
            }
        }
    }
}

// --- Menus -----------------------------------------------------------------------------------------

#[test]
fn the_list_tells_of_the_level_of_each_character() {
    let mut seasoned = soldier(2, 3);
    seasoned.level = 12;
    let painted = characters(vec![soldier(1, 0), seasoned]).settled();
    assert_says(&painted, &["Ур. 1\n", "Ур. 12\nПройдено кругов: 3"]);
}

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
        level: 1,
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
    for (mut stage, button) in [
        (full(WorldKind::Town), "Персонажи"),
        (dead(), "К персонажам"),
    ] {
        let before = stage.settled();
        stage.view.waiting = true;
        let waiting = stage.settled();
        assert!(waiting.looks().contains(&"button.disabled"));
        assert_eq!(waiting.texts, before.texts, "something moves");
        assert_eq!(stage.click(button), None);
        stage.view.waiting = false;
        stage.wait();
        assert_eq!(stage.click(button), Some(ClientMsg::ToMenu));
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
        assert!(stage.screen().contains_rect(rect), "{rect}");
    }

    // The name of the game is the first to go when there is too much to say.
    stage.trouble = Some("Файл настроек сломан. ".repeat(30));
    let crowded = stage.settled();
    assert!(!crowded.text().contains("Забытые игрушки"));
    for rect in crowded.rects {
        assert!(stage.screen().contains_rect(rect), "{rect}");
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

/// It stands on the same panel as the one of the connection, and nothing else is there.
#[test]
fn the_loading_screen_tells_how_far_it_is() {
    let looks = |screen| {
        let stage = Stage::new(ViewState {
            screen,
            ..ViewState::default()
        });
        let painted = stage.settled();
        let texts = painted.texts.into_iter().map(|(text, _)| text);
        let texts: Vec<_> = texts.collect();
        (texts, (painted.quads, stage.background.shown()))
    };
    let (_, panel) = looks(Screen::Connecting);
    for percent in [0, 42, 100] {
        let map = "attic".to_owned();
        let (texts, around) = looks(Screen::Loading { map, percent });
        assert_eq!(texts, [format!("Загрузка: {percent} %")]);
        assert!(around == panel, "{percent}");
    }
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
        level: 1,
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
        &["Заводная мышь", "Пройдено кругов: 2", "Ур. 1", &weapon],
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
            level: 1,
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
    assert_says(&stage.settled(), &["lost_long_ago", "×2"]);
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
        menu(Screen::Loading {
            map: "attic".to_owned(),
            percent: 100,
        }),
        menu(Screen::ServerDown),
        menu(Screen::WrongVersion),
        menu(Screen::Characters(vec![soldier(1, 0), soldier(2, 3)])),
        menu(Screen::Dead(DeathReport {
            killer: "Заводная мышь".to_owned(),
            rounds: 2,
            level: 1,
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

/// The names and points of docs/art-tasks/02-interface.md and 10-right-panel.md.
const TABLE: [(&str, [usize; 2]); 46] = [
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
    ("bar_boss", [8, 6]),
    ("tube", [12, 64]),
    ("tube_hp", [6, 8]),
    ("tube_mp", [6, 8]),
    ("map_frame", [48, 48]),
    ("map_door", [9, 9]),
    ("map_bag", [8, 8]),
    ("map_friend", [7, 7]),
    ("map_enemy", [5, 5]),
    ("map_boss", [11, 11]),
    ("map_me", [9, 9]),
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
    ("icon_link", [12, 12]),
    ("key", [16, 16]),
    ("mouse_left", [16, 16]),
    ("crosshair", [24, 24]),
    ("pointer", [16, 16]),
    ("title_board", [240, 56]),
];

/// What is stretched between its corners, with their size in points. Where that is 0, it is not
/// stretched in this direction.
const FRAMES: [(&str, [f32; 2]); 12] = [
    ("panel", [12.0, 12.0]),
    ("card", [10.0, 10.0]),
    ("card.selected", [10.0, 10.0]),
    ("button", [10.0, 0.0]),
    ("button.hover", [10.0, 0.0]),
    ("bar", [6.0, 0.0]),
    ("tube", [0.0, 6.0]),
    ("map_frame", [12.0, 12.0]),
    ("key", [6.0, 0.0]),
    ("divider", [8.0, 0.0]),
    ("button.pressed", [10.0, 0.0]),
    ("button.disabled", [10.0, 0.0]),
];

/// What is stretched as a whole, and in which direction: 0 along the X axis, 1 along the Y axis.
const FILLS: [(&str, usize); 3] = [("bar_boss", 0), ("tube_hp", 1), ("tube_mp", 1)];

/// What is drawn at any angle, and smoothed for that.
const TURNED: [&str; 2] = ["ground", "map_me"];

/// Some pieces are also drawn smaller than in `TABLE`.
const ZOOMS: [f32; 3] = [1.0, 0.8, 0.75];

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
            for quad in stage.settled().quads {
                let Quad {
                    texture,
                    whole,
                    from,
                    to,
                    ..
                } = quad;
                if TURNED.contains(&&*texture) {
                    continue;
                }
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
                let ends = FRAMES.iter().find(|(name, _)| *name == texture);
                let ends = ends.map_or([0.0; 2], |(_, ends)| *ends);
                // Between two ends it is stretched, but the ends themselves never are.
                let middle = |axis: usize| {
                    let piece = TABLE.iter().find(|(name, _)| *name == texture);
                    let side = piece.unwrap().1[axis] as f32 * scale;
                    let mut zooms = ZOOMS.into_iter();
                    let zoom = zooms.find(|zoom| (side * zoom).round() == whole[axis]);
                    let end = (ends[axis] * zoom.expect("another zoom") * scale).round();
                    from.min[axis] > end - 0.01 && from.max[axis] < whole[axis] - end + 0.01
                };
                for axis in 0..2 {
                    let free = FILLS.contains(&(&*texture, axis));
                    let free = free || (ends[axis] > 0.0 && middle(axis));
                    assert!(free || off[axis] < 0.01, "{what}");
                }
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
        "tube",
        "tube_hp",
        "tube_mp",
        "map_frame",
        "map_door",
        "map_bag",
        "map_boss",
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
            stage.quads(&clipped.shape, clipped.clip_rect, 2.0, &mut quads);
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
            let width = if stage.open.is_some() {
                super::settings::WIDTH
            } else {
                MENU_WIDTH
            };
            let expected = match stage.view.screen {
                // From the left edge of the settings, in the middle of the field, to the panel.
                Screen::World if stage.open.is_some() => {
                    (stage.field().width() + width) / 2.0 + Viewport::PANEL_WIDTH
                }
                // From the corner to the panel.
                Screen::World => stage.screen().width(),
                _ => width,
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
