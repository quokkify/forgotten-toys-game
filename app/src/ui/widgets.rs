//! What the screens are made of, drawn from the pieces of `Skin`. Sizes are in points.
//!
//! egui draws a mesh where it is told to, even between two pixels. Here, all of them are put on
//! whole ones, or they would be blurred.

use std::sync::Arc;

use egui::emath::GuiRounding;
use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align, Align2, Area, Color32, FontFamily, FontId, Frame, Galley, Id, LayerId, Layout, Margin,
    Mesh, Order, Pos2, Rect, Response, Role, Sense, Shape, StrokeKind, TextStyle, TextureHandle,
    Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};
use sim::character::Item;
use sim::defs::{Bundle, ItemDef, ItemKind, Slot, Tier};

use super::skin::Skin;
use super::{TEXT, TITLE, WARNING, bold};

const PANEL_ENDS: Vec2 = Vec2::splat(12.0);
const PANEL_MARGIN: Margin = Margin::symmetric(10, 9);
/// How far the edge of the frame lies over what is inside.
const PANEL_EDGE: f32 = 2.0;
const CARD_ENDS: Vec2 = Vec2::splat(10.0);
const CARD_HEIGHT: f32 = 40.0;
const CARD_MARGIN: f32 = 9.0;
const BUTTON_ENDS: Vec2 = vec2(10.0, 0.0);
const BUTTON_HEIGHT: f32 = 20.0;
const BUTTON_MIN_WIDTH: f32 = 66.0;
const BUTTON_MARGIN: f32 = 19.0;
const SMALL_BUTTON_FONT: f32 = 6.5;
const BAR_ENDS: Vec2 = vec2(6.0, 0.0);
const BAR_EDGE: f32 = 3.0;
const BAR_BACK: Color32 = Color32::from_rgb(0x12, 0x0a, 0x08);
const TUBE_WIDTH: f32 = 12.0;
const TUBE_ENDS: Vec2 = vec2(0.0, 6.0);
const TUBE_EDGE: f32 = 3.0;
const MAP_ENDS: Vec2 = Vec2::splat(12.0);
const KEY_ENDS: Vec2 = vec2(6.0, 0.0);
const KEY_SIZE: f32 = 16.0;
const KEY_MARGIN: f32 = 7.0;
const KEY_FONT: f32 = 7.5;
/// Of a whole key, for `sign_button`.
const SIGN_KEY: f32 = 0.8;
const KEY_TEXT: Color32 = Color32::from_rgb(0xf3, 0xe4, 0xc6);
/// The smallest letters that can be read.
const LEAST: f32 = 6.0;
/// The same for the name of a key, which the player knows.
const LEAST_KEY: f32 = 5.0;
const DIVIDER_ENDS: Vec2 = vec2(8.0, 0.0);
const DIVIDER_HEIGHT: f32 = 4.0;
/// Above and below, besides the usual space between two things.
const DIVIDER_MARGIN: f32 = 3.0;
const DISABLED_TEXT: Color32 = Color32::from_rgb(0xa5, 0x9c, 0x96);
pub(super) const SLOT_SIZE: f32 = 26.0;
const ITEM_SIZE: f32 = 24.0;
/// From the corner of a slot to the mark of the tier.
const TIER_MARGIN: f32 = 1.5;
/// All of a texture.
const WHOLE: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));

/// Whom a press of the mouse on an area is for.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mouse {
    Area,
    /// What lies below.
    Below,
}

/// A panel over everything else, with that side or corner of it at `pos`.
pub(super) fn panel_at<R>(
    ui: &Ui,
    name: &str,
    side: Align2,
    pos: Pos2,
    width: f32,
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    area_at(ui, name, side, pos, Mouse::Area, |ui| {
        panel(ui, width, content)
    })
}

/// The same without the panel.
pub(super) fn area_at<R>(
    ui: &Ui,
    name: &str,
    side: Align2,
    pos: Pos2,
    mouse: Mouse,
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    area_of(ui, name, side, pos, mouse, false, content)
}

/// Over everything else and all of it on the screen, with that side or corner of it at `pos` where
/// there is room. No click is for it.
pub(super) fn note_at<R>(
    ui: &Ui,
    name: &str,
    side: Align2,
    pos: Pos2,
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    area_of(ui, name, side, pos, Mouse::Below, true, content)
}

/// `over_all` if it is above every other one and kept on the screen.
fn area_of<R>(
    ui: &Ui,
    name: &str,
    side: Align2,
    pos: Pos2,
    mouse: Mouse,
    over_all: bool,
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    let id = Id::unique(name);
    let size = || ui.memory(|memory| memory.area_rect(id).map(|rect| rect.size()));
    let before = size();
    let order = if over_all {
        Order::Tooltip
    } else {
        Order::Middle
    };
    let area = Area::new(id).order(order).pivot(side).fixed_pos(pos);
    let area = area.movable(false).interactable(mouse == Mouse::Area);
    let area = area.constrain(over_all).fade_in(false);
    let shown = area.show(ui.ctx(), content).inner;
    if size() != before {
        // It has been put where its last size belongs.
        ui.ctx().request_discard("a panel has another size");
    }
    shown
}

/// Of the panel that `panel_at` has shown last under this name.
pub(super) fn height_of(ui: &Ui, name: &str) -> f32 {
    let area = ui.memory(|memory| memory.area_rect(Id::unique(name)));
    area.map_or(0.0, |area| area.height())
}

/// A frame around `content`, as high as it needs to be. Every panel has the same margins.
pub(super) fn panel<R>(ui: &mut Ui, width: f32, content: impl FnOnce(&mut Ui) -> R) -> R {
    let back = ui.painter().add(Shape::Noop);
    let inside = Frame::new().inner_margin(PANEL_MARGIN).show(ui, |ui| {
        ui.set_width(width - PANEL_MARGIN.sum().x);
        content(ui)
    });
    let back_of_panel = back_of_panel(ui, inside.response.rect);
    ui.painter().set(back, back_of_panel);
    inside.inner
}

/// Paper in a frame of wood.
pub(super) fn back_of_panel(ui: &Ui, rect: Rect) -> Shape {
    let rect = snap(ui, rect);
    let fill = piece(ui, "panel_fill");
    let inner = snap(ui, rect.shrink(PANEL_EDGE));
    let repeats = inner.size() / size_of(ui, &fill);
    let mut paper = Mesh::with_texture(fill.id());
    let uv = Rect::from_min_size(Pos2::ZERO, repeats);
    paper.add_rect_with_uv(inner, uv, Color32::WHITE);
    let frame = stretched(ui, "panel", rect, PANEL_ENDS);
    Shape::Vec(vec![paper.into(), frame])
}

/// Its middle is clear, so it comes over the map.
pub(super) fn map_frame(ui: &Ui, rect: Rect) -> Shape {
    stretched(ui, "map_frame", rect, MAP_ENDS)
}

/// A row of a list, as wide as there is room.
pub(super) fn card<R>(ui: &mut Ui, selected: bool, content: impl FnOnce(&mut Ui) -> R) -> R {
    let size = vec2(ui.available_width(), CARD_HEIGHT);
    let (_, rect) = ui.allocate_space(size);
    let name = if selected { "card.selected" } else { "card" };
    ui.painter().add(stretched(ui, name, rect, CARD_ENDS));
    let builder = UiBuilder::new()
        .max_rect(rect.shrink2(vec2(CARD_MARGIN, 0.0)))
        .layout(Layout::left_to_right(Align::Center));
    content(&mut ui.new_child(builder))
}

pub(super) fn button(ui: &mut Ui, text: &str) -> Response {
    button_with_id(ui, ui.make_persistent_id(text), text)
}

/// For those who have to know what the button will be.
pub(super) fn button_with_id(ui: &mut Ui, id: Id, text: &str) -> Response {
    push_button(ui, id, text, false)
}

/// One of several that exclude each other. The one that is `chosen` stays down.
pub(super) fn choice(ui: &mut Ui, text: &str, chosen: bool) -> Response {
    push_button(ui, ui.make_persistent_id(text), text, chosen)
}

fn push_button(ui: &mut Ui, id: Id, text: &str, down: bool) -> Response {
    let font = TextStyle::Button.resolve(ui.style());
    let text = ui.painter().layout_no_wrap(text.to_owned(), font, TEXT);
    let width = (text.size().x + 2.0 * BUTTON_MARGIN).max(BUTTON_MIN_WIDTH);
    let (_, rect) = ui.allocate_space(vec2(width, BUTTON_HEIGHT));
    button_at(ui, id, rect, text, down)
}

/// One that is narrower than its text would have it, in a place of its own.
pub(super) fn small_button(ui: &Ui, rect: Rect, text: &str) -> Response {
    let id = ui.make_persistent_id(text);
    let font = FontId::new(SMALL_BUTTON_FONT, bold());
    let text = ui.painter().layout_no_wrap(text.to_owned(), font, TEXT);
    button_at(ui, id, rect, text, false)
}

fn button_at(ui: &Ui, id: Id, rect: Rect, text: Arc<Galley>, down: bool) -> Response {
    let button = ui.interact(rect, id, Sense::click());
    button.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), text.text()));
    let (piece, colour) = if !ui.is_enabled() {
        ("button.disabled", DISABLED_TEXT)
    } else if down {
        ("button.pressed", TITLE)
    } else if button.is_pointer_button_down_on() {
        ("button.pressed", TEXT)
    } else if button.hovered() || button.has_focus() {
        ("button.hover", TEXT)
    } else {
        ("button", TEXT)
    };
    ui.painter().add(stretched(ui, piece, rect, BUTTON_ENDS));
    let corner = rect.center() - text.size() / 2.0;
    ui.painter()
        .galley_with_override_text_color(corner, text, colour);
    button
}

/// A cap of a key with a sign, for a button that is too small for `button`. Pale if it is disabled.
pub(super) fn sign_button(ui: &Ui, rect: Rect, sign: &str) -> Response {
    let button = ui.interact(rect, ui.make_persistent_id(sign), Sense::click());
    button.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), sign));
    let colour = match (ui.is_enabled(), button.hovered() || button.has_focus()) {
        (false, _) => DISABLED_TEXT,
        (true, true) => TITLE,
        (true, false) => KEY_TEXT,
    };
    let key = piece_sized(ui, "key", SIGN_KEY);
    ui.painter()
        .add(stretched_piece(ui, &key, rect, KEY_ENDS * SIGN_KEY));
    let font = FontId::new(KEY_FONT, bold());
    let text = ui.painter().layout_no_wrap(sign.to_owned(), font, colour);
    let corner = snap(ui, rect).center() - text.size() / 2.0;
    ui.painter().galley(corner, text, colour);
    button
}

/// A line of things beside each other, all of them in the middle of its height. What does not fit
/// goes on in another line.
pub(super) fn row<R>(ui: &mut Ui, height: f32, content: impl FnOnce(&mut Ui) -> R) -> R {
    let size = vec2(ui.available_width(), height);
    let layout = Layout::left_to_right(Align::Center).with_main_wrap(true);
    ui.allocate_ui_with_layout(size, layout, content).inner
}

/// `share` of it is full, from 0 to 1.
pub(super) fn bar(ui: &Ui, fill: &str, share: f32, rect: Rect) {
    let rect = snap(ui, rect);
    let window = snap(ui, rect.shrink(BAR_EDGE));
    ui.painter().rect_filled(window, 0.0, BAR_BACK);
    if let Some(full) = filled(ui, share, window.width()) {
        let full = window.with_max_x(window.left() + full);
        ui.painter().add(stretched(ui, fill, full, Vec2::ZERO));
    }
    ui.painter().add(stretched(ui, "bar", rect, BAR_ENDS));
}

/// A bar too thin for a frame: `fill` is as large as it, and `share` of it is shown.
pub(super) fn strip(ui: &Ui, fill: Option<&TextureHandle>, share: f32, rect: Rect) {
    let rect = snap(ui, rect);
    let size = fill.map_or(rect.size(), |fill| size_of(ui, fill));
    let rect = Rect::from_min_size(rect.min, size);
    ui.painter().rect_filled(rect, 0.0, BAR_BACK);
    if let Some((fill, full)) = fill.zip(filled(ui, share, size.x)) {
        let mut mesh = Mesh::with_texture(fill.id());
        let uv = WHOLE.with_max_x(full / size.x);
        mesh.add_rect_with_uv(rect.with_max_x(rect.left() + full), uv, Color32::WHITE);
        ui.painter().add(mesh);
    }
}

/// A `bar` upright. It fills from below. The wood of a narrower one is thinner, too.
pub(super) fn tube(ui: &Ui, fill: &str, share: f32, rect: Rect) {
    // The place on the screen leaves its marks in the last digits of the width.
    let zoom = (rect.width() / TUBE_WIDTH * 100.0).round() / 100.0;
    let (wood, fill) = (piece_sized(ui, "tube", zoom), piece_sized(ui, fill, zoom));
    let rect = snap(ui, rect);
    let rect = rect.with_max_x(rect.left() + size_of(ui, &wood).x);
    let width = size_of(ui, &fill).x;
    let window = rect.shrink2(vec2((rect.width() - width) / 2.0, TUBE_EDGE * zoom));
    let window = snap(ui, window);
    let window = window.with_max_x(window.left() + width);
    ui.painter().rect_filled(window, 0.0, BAR_BACK);
    if let Some(full) = filled(ui, share, window.height()) {
        let full = window.with_min_y(window.bottom() - full);
        let mut mesh = Mesh::with_texture(fill.id());
        mesh.add_rect_with_uv(full, WHOLE, Color32::WHITE);
        ui.painter().add(mesh);
    }
    ui.painter()
        .add(stretched_piece(ui, &wood, rect, TUBE_ENDS * zoom));
}

/// How much of `length` is full. The last bit is not nothing.
fn filled(ui: &Ui, share: f32, length: f32) -> Option<f32> {
    let scale = ui.pixels_per_point();
    let full = (length * share).round_to_pixels(scale);
    (share > 0.0).then(|| full.max(1.0 / scale).min(length))
}

/// In one line of at most `width` points. What is too long is written in smaller letters, and cut off
/// if these would be smaller than `least`.
pub(super) fn fitted(
    ui: &Ui,
    text: &str,
    font: FontId,
    least: f32,
    width: f32,
    colour: Color32,
) -> Arc<Galley> {
    let whole = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font.clone(), colour);
    if whole.size().x <= width {
        return whole;
    }
    // In steps, or there would be letters of every size.
    let size = (font.size * width / whole.size().x * 4.0).floor() / 4.0;
    let font = FontId::new(size.max(least), font.family);
    let mut text = LayoutJob::simple_singleline(text.to_owned(), font, colour);
    text.wrap = TextWrapping::truncate_at_width(width);
    ui.painter().layout_job(text)
}

/// A line of text of at most `width` points, in smaller letters if there is no room.
pub(super) fn line_of(
    ui: &Ui,
    text: &str,
    width: f32,
    colour: Color32,
    family: FontFamily,
) -> Arc<Galley> {
    let size = TextStyle::Body.resolve(ui.style()).size;
    fitted(ui, text, FontId::new(size, family), LEAST, width, colour)
}

/// The same at that side of `rect`.
pub(super) fn text_at(
    ui: &Ui,
    rect: Rect,
    side: Align2,
    text: &str,
    colour: Color32,
    family: FontFamily,
) {
    let text = line_of(ui, text, rect.width(), colour, family);
    galley_at(ui, rect, side, text);
}

/// Returns where the text is.
pub(super) fn galley_at(ui: &Ui, rect: Rect, side: Align2, text: Arc<Galley>) -> Rect {
    let place = side.align_size_within_rect(text.size(), rect);
    ui.painter().galley(place.min, text, TEXT);
    place
}

/// A place for `item`. If only one kind belongs there, a pale shape of it stands in for one that is
/// not there or has no picture.
pub(super) fn slot(
    ui: &mut Ui,
    kind: Option<Slot>,
    item: Option<&Item>,
    bundle: Option<&Bundle>,
    sense: Sense,
) -> Response {
    let (id, rect) = ui.allocate_space(Vec2::splat(SLOT_SIZE));
    let place = ui.interact(rect, id, sense);
    let hot = sense.senses_click() && place.hovered();
    let slot = piece(ui, if hot { "slot.hover" } else { "slot" });
    draw_at(ui, &slot, Align2::CENTER_CENTER, rect);
    let shown = item.and_then(|item| picture_of(ui, item, bundle));
    if let (None, Some(kind)) = (&shown, kind) {
        let shape = piece(ui, shape_of(kind));
        draw_at(ui, &shape, Align2::CENTER_CENTER, rect);
    }
    if item.is_some() {
        thing_at(ui, shown, rect);
    }
    place
}

type Picture<'a> = Option<(&'a ItemDef, TextureHandle)>;

fn picture_of<'a>(ui: &Ui, item: &Item, bundle: Option<&'a Bundle>) -> Picture<'a> {
    let bundle = bundle?;
    let def = bundle.content.items.get(&item.def)?;
    let room = Vec2::splat(ITEM_SIZE);
    let picture = Skin::of(ui.ctx()).sprite(ui.ctx(), bundle, &def.sprite, room)?;
    Some((def, picture))
}

/// A thing in the middle of `rect`, which is as large as a slot. If it has no picture, it is there
/// all the same.
fn thing_at(ui: &Ui, shown: Picture, rect: Rect) {
    let Some((def, picture)) = shown else {
        let font = TextStyle::Heading.resolve(ui.style());
        let (middle, side) = (rect.center(), Align2::CENTER_CENTER);
        ui.painter().text(middle, side, "?", font, TEXT);
        return;
    };
    draw_at(ui, &picture, Align2::CENTER_CENTER, rect);
    if let ItemKind::Gear { tier, .. } = def.kind {
        let mark = piece(ui, mark_of(tier));
        draw_at(ui, &mark, Align2::RIGHT_BOTTOM, rect.shrink(TIER_MARGIN));
    }
}

/// A thing that the mouse carries, over everything else. `warned` if it is about to be lost.
pub(super) fn carried(ui: &mut Ui, item: &Item, bundle: Option<&Bundle>, at: Pos2, warned: bool) {
    let rect = Rect::from_center_size(at, Vec2::splat(SLOT_SIZE));
    let layer = LayerId::new(Order::Tooltip, Id::unique("carried"));
    let mut ui = ui.new_child(UiBuilder::new().layer_id(layer).max_rect(rect));
    // Also on the field, where the panel is not.
    ui.set_clip_rect(Rect::EVERYTHING);
    thing_at(&ui, picture_of(&ui, item, bundle), rect);
    if warned {
        frame_around(&ui, rect, WARNING);
    }
}

/// A line around a slot that has something to say.
pub(super) fn frame_around(ui: &Ui, slot: Rect, colour: Color32) {
    let scale = ui.pixels_per_point();
    let width = 1.5f32.round_to_pixels(scale).max(1.0 / scale);
    let slot = snap(ui, slot);
    ui.painter()
        .rect_stroke(slot, 2.0, (width, colour), StrokeKind::Inside);
}

fn shape_of(kind: Slot) -> &'static str {
    match kind {
        Slot::Weapon => "slot_weapon",
        Slot::Ability => "slot_ability",
        Slot::Armor => "slot_armor",
        Slot::Ring => "slot_ring",
    }
}

fn mark_of(tier: Tier) -> &'static str {
    match tier {
        Tier::T1 => "tier_1",
        Tier::T2 => "tier_2",
        Tier::T3 => "tier_3",
        Tier::T4 => "tier_4",
        Tier::Unique => "tier_unique",
    }
}

/// A key of the keyboard. A name that is too long for the room is written in smaller letters.
pub(super) fn key(ui: &mut Ui, text: &str) {
    key_sized(ui, text, 1.0);
}

pub(super) fn key_sized(ui: &mut Ui, text: &str, zoom: f32) {
    let (size, margin) = (KEY_SIZE * zoom, KEY_MARGIN * zoom);
    let font = FontId::new(KEY_FONT * zoom, bold());
    let room = ui.available_width() - 2.0 * margin;
    let text = fitted(ui, text, font, LEAST_KEY, room, KEY_TEXT);
    let width = match text.size().x {
        // One letter.
        text if text <= size - margin => size,
        text => text + 2.0 * margin,
    };
    let (_, rect) = ui.allocate_space(vec2(width, size));
    let key = piece_sized(ui, "key", zoom);
    ui.painter()
        .add(stretched_piece(ui, &key, rect, KEY_ENDS * zoom));
    let corner = rect.center() - text.size() / 2.0;
    ui.painter().galley(corner, text, KEY_TEXT);
}

pub(super) fn divider(ui: &mut Ui) {
    let height = DIVIDER_HEIGHT + 2.0 * DIVIDER_MARGIN;
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), height));
    let rect = rect.shrink2(vec2(0.0, DIVIDER_MARGIN));
    ui.painter()
        .add(stretched(ui, "divider", rect, DIVIDER_ENDS));
}

/// A small picture among text.
pub(super) fn icon(ui: &mut Ui, name: &str) {
    let texture = piece(ui, name);
    picture(ui, &texture);
}

pub(super) fn picture(ui: &mut Ui, texture: &TextureHandle) {
    let (_, rect) = ui.allocate_space(size_of(ui, texture));
    draw_at(ui, texture, Align2::CENTER_CENTER, rect);
}

/// Fills the window behind everything else. What does not fit is cut off at the edges.
pub(super) fn background(ui: &Ui, name: &str) {
    let ctx = ui.ctx();
    // That of `ctx` itself is rounded to parts of a point.
    let window = ctx.input(|input| input.viewport_rect());
    let pixels = (window.size() * ui.pixels_per_point()).round();
    let Some(seen) = Skin::of(ctx).background(ctx, name, pixels) else {
        return;
    };
    let mut mesh = Mesh::with_texture(render::BACKGROUND_ID);
    mesh.add_rect_with_uv(window, seen, Color32::WHITE);
    ctx.layer_painter(LayerId::background()).add(mesh);
}

pub(super) fn piece(ui: &Ui, name: &str) -> TextureHandle {
    piece_sized(ui, name, 1.0)
}

pub(super) fn piece_sized(ui: &Ui, name: &str, zoom: f32) -> TextureHandle {
    Skin::of(ui.ctx()).piece(ui.ctx(), name, zoom)
}

pub(super) fn size_of(ui: &Ui, texture: &TextureHandle) -> Vec2 {
    texture.resolution_vec2() / ui.pixels_per_point()
}

/// Draws a picture as it is, at that side or corner of `rect`.
pub(super) fn draw_at(ui: &Ui, texture: &TextureHandle, side: Align2, rect: Rect) {
    let size = size_of(ui, texture);
    let corner = side.align_size_within_rect(size, rect).min;
    let corner = corner.round_to_pixels(ui.pixels_per_point());
    let mut mesh = Mesh::with_texture(texture.id());
    mesh.add_rect_with_uv(Rect::from_min_size(corner, size), WHOLE, Color32::WHITE);
    ui.painter().add(mesh);
}

/// Draws all of a picture, with its corners where `place` puts them. That gets each as a share of the
/// picture: the first is (0, 0), the last (1, 1).
pub(super) fn draw_turned(ui: &Ui, texture: &TextureHandle, place: impl Fn(Pos2) -> Pos2) {
    let mut mesh = Mesh::with_texture(texture.id());
    mesh.add_rect_with_uv(WHOLE, WHOLE, Color32::WHITE);
    for corner in &mut mesh.vertices {
        corner.pos = place(corner.uv);
    }
    ui.painter().add(mesh);
}

/// A piece that fills `rect`: its corners stay as they are, and what is between them is stretched.
/// `ends` is the size of a corner. Without a height, there are only the two ends of a row, and it
/// keeps its own height.
fn stretched(ui: &Ui, name: &str, rect: Rect, ends: Vec2) -> Shape {
    stretched_piece(ui, &piece(ui, name), rect, ends)
}

fn stretched_piece(ui: &Ui, texture: &TextureHandle, rect: Rect, ends: Vec2) -> Shape {
    let (size, mut rect) = (size_of(ui, texture), snap(ui, rect));
    if ends.y == 0.0 {
        rect.set_height(size.y);
    }
    let ends = ends.round_to_pixels(ui.pixels_per_point());
    let cut = ends / size;
    let columns = [
        (rect.left(), 0.0),
        (rect.left() + ends.x, cut.x),
        (rect.right() - ends.x, 1.0 - cut.x),
        (rect.right(), 1.0),
    ];
    let rows = [
        (rect.top(), 0.0),
        (rect.top() + ends.y, cut.y),
        (rect.bottom() - ends.y, 1.0 - cut.y),
        (rect.bottom(), 1.0),
    ];
    let mut mesh = Mesh::with_texture(texture.id());
    for y in rows.windows(2) {
        for x in columns.windows(2) {
            let part = |corner: [(f32, f32); 2]| {
                let [(x, u), (y, v)] = corner;
                (pos2(x, y), pos2(u, v))
            };
            let (min, uv_min) = part([x[0], y[0]]);
            let (max, uv_max) = part([x[1], y[1]]);
            let quad = Rect::from_min_max(min, max);
            if quad.is_positive() {
                let uv = Rect::from_min_max(uv_min, uv_max);
                mesh.add_rect_with_uv(quad, uv, Color32::WHITE);
            }
        }
    }
    mesh.into()
}

fn snap(ui: &Ui, rect: Rect) -> Rect {
    rect.round_to_pixels(ui.pixels_per_point())
}
