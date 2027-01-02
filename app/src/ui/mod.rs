//! Everything that egui draws. The unit is the point of the field, whatever the size of the window.

mod corner;
mod death;
#[cfg(feature = "dev")]
pub(crate) mod dev;
mod hint;
mod inventory;
mod keys;
mod map;
mod menu;
mod panel;
pub(crate) mod settings;
mod skin;
mod widgets;

use std::sync::Arc;

use client::{Screen, ViewState};
use egui::{
    Color32, CursorIcon, FontData, FontDefinitions, FontFamily, FontId, Id, Order, PointerButton,
    Pos2, Rect, RichText, TextStyle, Ui, vec2,
};
use epaint_default_fonts::HACK_REGULAR;
use protocol::ClientMsg;
use render::Viewport;
use sim::character::Item;
use sim::defs::{Bundle, ClassId, Ground};
use sim::map::Map;

use crate::frames::Pace;
use crate::hands::{Dragged, Hands, Press, Target, Things};
use crate::settings::Settings;

pub(crate) use map::zoomed;
use settings::{Change, Open};
pub use skin::Skin;
pub(crate) use skin::has_same_icons;

/// Of the panel in the middle, in points.
const MENU_WIDTH: f32 = 284.0;
const TEXT: Color32 = Color32::from_rgb(0xec, 0xdc, 0xc0);
const DIM: Color32 = Color32::from_rgb(0xb9, 0xa2, 0x87);
const TITLE: Color32 = Color32::from_rgb(0xe9, 0xcf, 0x9a);
const ACCENT: Color32 = Color32::from_rgb(0xf0, 0xc9, 0xa0);
const WARNING: Color32 = Color32::from_rgb(0xff, 0x9a, 0x86);
/// What a thing is better by.
const GOOD: Color32 = Color32::from_rgb(0xa9, 0xd6, 0x8c);
/// The stat that the class of the character is about.
const MAIN_STAT: Color32 = Color32::from_rgb(0xcf, 0xae, 0xff);

const ARROWS: &str = "Hack";
/// Of a mouse, as egui knows them.
const BUTTONS: [PointerButton; 5] = [
    PointerButton::Primary,
    PointerButton::Secondary,
    PointerButton::Middle,
    PointerButton::Extra1,
    PointerButton::Extra2,
];

/// What the panels and menus tell of.
pub(crate) struct Shown<'a> {
    pub view: &'a ViewState,
    pub bundle: Option<&'a Bundle>,
    pub map: Option<&'a Map>,
    /// The picture of its floor, if the server has sent one.
    pub ground: Option<&'a Ground>,
    /// Only in the world.
    pub things: Option<Things<'a>>,
    pub hands: &'a Hands,
    pub settings: &'a Settings,
    /// What is wrong with the file they are from.
    pub trouble: Option<&'a str>,
    /// That they could not be saved, for a while.
    pub unsaved: Option<&'a str>,
    /// Only while the player changes them.
    pub open: Option<Open>,
    /// Only while the player wants to see the debug numbers.
    pub pace: Option<Pace>,
    /// What has been measured, until the player closes it.
    pub report: Option<&'a str>,
    /// Whether the player shoots without holding anything.
    pub auto: bool,
    /// Whether the developer panel stands in the corner of the field.
    pub developing: bool,
    /// Of the camera.
    pub angle: f32,
    /// Where the player aims, as an angle in the world.
    pub aim: f32,
    /// The time of this frame, in seconds.
    pub now: f64,
}

/// Where the player sees the world.
pub(crate) fn field(viewport: Viewport) -> Rect {
    let corner = viewport.origin.as_vec2() / viewport.scale;
    let size = viewport.half * 2.0;
    Rect::from_min_size(corner.to_array().into(), size.to_array().into())
}

/// The field with the panel beside it.
pub(crate) fn screen(viewport: Viewport) -> Rect {
    let field = field(viewport);
    field.with_max_x(field.right() + Viewport::PANEL_WIDTH)
}

/// Whether `pos` is on the panel beside the field, even where nothing stands on it, or on the black
/// bar beyond it.
fn is_beside(viewport: Viewport, pos: Pos2) -> bool {
    pos.x >= field(viewport).right()
}

/// Whether the interface is at `point`, in points from the middle of the field.
/// `egui_wants_pointer_input` is not the same: as long as any button is held, it is about that one.
pub(crate) fn covers(ctx: &egui::Context, viewport: Viewport, point: glam::Vec2) -> bool {
    let pos = field(viewport).center() + vec2(point.x, point.y);
    is_interface(ctx, viewport, pos)
}

fn is_interface(ctx: &egui::Context, viewport: Viewport, pos: Pos2) -> bool {
    let layer = ctx.layer_id_at(pos);
    is_beside(viewport, pos) || layer.is_some_and(|layer| layer.order != Order::Background)
}

fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

fn ornate() -> FontFamily {
    FontFamily::Name("ornate".into())
}

/// The monospaced one of egui stands behind our own, for the arrows of the keys. The others of egui
/// have nothing for us, and a browser would download them all.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::empty();
    let own: [(FontFamily, &str, &'static [u8]); 4] = [
        (FontFamily::Monospace, ARROWS, HACK_REGULAR),
        (
            FontFamily::Proportional,
            "PT Sans Caption",
            include_bytes!("../../../art/fonts/PTSansCaption-Regular.ttf"),
        ),
        (
            bold(),
            "PT Sans Caption Bold",
            include_bytes!("../../../art/fonts/PTSansCaption-Bold.ttf"),
        ),
        (
            ornate(),
            "Yeseva One",
            include_bytes!("../../../art/fonts/YesevaOne-Regular.ttf"),
        ),
    ];
    for (family, name, file) in own {
        let font = Arc::new(FontData::from_static(file));
        fonts.font_data.insert(name.to_owned(), font);
        fonts
            .families
            .insert(family, vec![name.to_owned(), ARROWS.to_owned()]);
    }
    fonts
}

/// The looks and sizes that `Game::ui` is made for. To be set once for a context.
pub fn set_style(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::Theme::Dark);
    ctx.options_mut(|options| options.zoom_with_keyboard = false);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, 6.5, FontFamily::Proportional),
            (TextStyle::Body, 7.25, FontFamily::Proportional),
            (TextStyle::Button, 8.0, bold()),
            (TextStyle::Heading, 12.5, ornate()),
        ]
        .map(|(style, size, family)| (style, FontId::new(size, family)))
        .into();
        style.spacing.item_spacing = vec2(3.0, 2.0);
        style.interaction.selectable_labels = false;
        style.visuals.widgets.noninteractive.fg_stroke.color = TEXT;
    });
}

/// What has come of showing it.
#[derive(Debug, Default)]
pub(crate) struct Answer {
    /// What the player asks the server for.
    pub request: Option<ClientMsg>,
    pub change: Option<Change>,
    /// What the player does with a thing: every click of this frame, in order.
    pub presses: Vec<Press>,
    /// A thing that was let go in this frame, and where.
    pub drag: Option<(Dragged, Target)>,
}

pub(crate) fn show(ui: &mut Ui, viewport: Viewport, shown: &Shown) -> Answer {
    let skin = Skin::of(ui.ctx());
    let screen = screen(viewport);
    let has_mouse = has_mouse(ui, viewport);
    if shown.view.screen == Screen::World {
        skin.forget_background();
        let field = field(viewport);
        let beside = screen.with_min_x(field.right());
        let mut answer = panel::show(ui, beside, shown);
        if let Some(open) = &shown.open {
            answer.change = settings::show(ui, field, shown, open);
        } else if !shown.developing {
            corner::show(ui, field, shown);
        }
        cursor(ui, &skin, shown.open.is_none() && !has_mouse);
        return answer;
    }
    inventory::forget(ui);
    cursor(ui, &skin, false);
    match (&shown.view.screen, &shown.open) {
        (_, Some(open)) => {
            widgets::background(ui, "bg_menu");
            Answer {
                change: settings::show(ui, screen, shown, open),
                ..Answer::default()
            }
        }
        (Screen::Dead(report), None) => Answer {
            request: death::show(ui, screen, report, shown),
            ..Answer::default()
        },
        _ => menu::show(ui, screen, shown),
    }
}

/// Whether the mouse is for the interface, and so is not a crosshair. With no button down, that goes
/// by what it is over. The first button to go down settles it until all are up: whoever shoots may
/// pass over the panel, and whoever has pressed the panel may leave it. If the first button goes down
/// again, its release was lost, and that counts as a new press.
fn has_mouse(ui: &Ui, viewport: Viewport) -> bool {
    let id = Id::unique("first press");
    let first = ui.data(|data| data.get_temp::<(PointerButton, bool)>(id));
    let (first, pressed, pos) = ui.input(|input| {
        let pointer = &input.pointer;
        let lasts = |(button, _): &_| pointer.any_down() && !pointer.button_pressed(*button);
        let pressed = BUTTONS.into_iter().find(|b| pointer.button_pressed(*b));
        let pos = pointer.press_origin().or(pointer.latest_pos());
        (first.filter(lasts), pressed, pos)
    });
    if let Some((_, taken)) = first {
        return taken;
    }
    let taken = pos.is_some_and(|pos| is_interface(ui.ctx(), viewport, pos));
    ui.data_mut(|data| match pressed {
        Some(button) => {
            data.insert_temp(id, (button, taken));
        }
        None => data.remove::<(PointerButton, bool)>(id),
    });
    taken
}

/// The system draws it, so it is never a frame late.
fn cursor(ui: &Ui, skin: &Skin, aims: bool) {
    let ctx = ui.ctx();
    // The icon is for a system that does not take the picture.
    let (icon, name, hot) = match aims {
        true => (CursorIcon::Crosshair, "crosshair", 0.5),
        false => (CursorIcon::Default, "pointer", 0.0),
    };
    ctx.set_cursor_icon(icon);
    ctx.set_cursor_image(Some(skin.cursor(ctx, name, hot)));
}

fn title(text: impl Into<String>) -> RichText {
    RichText::new(text).heading().color(TITLE)
}

/// The id stands in until the content is there.
fn class_name<'a>(bundle: Option<&'a Bundle>, class: &'a ClassId) -> &'a str {
    let def = bundle.and_then(|bundle| bundle.content.classes.get(class));
    def.map_or(&class.0, |def| &def.name)
}

/// The content may not have it any more.
fn item_name<'a>(item: &Item, bundle: Option<&'a Bundle>) -> &'a str {
    let def = bundle.and_then(|bundle| bundle.content.items.get(&item.def));
    def.map_or("Неизвестная вещь", |def| &def.name)
}

#[cfg(test)]
mod tests;
