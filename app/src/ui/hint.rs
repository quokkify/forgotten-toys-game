//! The cards beside the panel: what the thing or the stats under the mouse are good for, and what the
//! line of text has no room for.

use egui::{Align, Align2, Layout, Pos2, Rect, RichText, Ui, pos2, vec2};
use sim::character::{Character, Item, effective_stats};
use sim::defs::{Content, ItemKind, ShotDef, Slot, Stat, StatBonus, Tier};
use sim::inventory::{can_take, growth, has_room_for_tea};
use sim::levels::xp_to_leave;
use sim::player::damage_to_enemy;

use super::inventory::{Pointed, What};
use super::keys::small_key_of;
use super::widgets::{self, Mouse, SLOT_SIZE, area_at, height_of, icon, note_at, panel_at, row};
use super::{ACCENT, DIM, GOOD, Shown, TEXT, TITLE, WARNING, bold, item_name};
use crate::hands::{Spot, Things};
use crate::settings::Command;

/// In points.
const WIDTH: f32 = 130.0;
/// Of a message. In a fight, a wider one would come too near to the player, and so would the longest
/// text in letters of the usual size.
const MESSAGE_WIDTH: f32 = 110.0;
const LOSS_WIDTH: f32 = 124.0;
/// Between a thing on its way and what is told of it.
const LOSS_GAP: f32 = 2.0;
/// Of a line with a number.
const LINE: f32 = 10.0;
/// Of a line with a small picture.
const ICON_LINE: f32 = 12.0;
/// For the difference at the end of a line, so that the numbers before it stand below each other.
const DIFFERENCE: f32 = 24.0;

/// With a number at its end.
struct Line {
    picture: Option<&'static str>,
    what: &'static str,
    value: String,
    /// How much it is more or less, and whether that is good.
    more: Option<(String, bool)>,
    /// As high as it can be.
    highlit: bool,
}

/// A number of a thing.
struct Fact {
    what: &'static str,
    now: f32,
    /// What it is with the thing that is worn. `None` if there is nothing to compare it with.
    before: Option<f32>,
    less_is_better: bool,
}

impl Fact {
    fn new(what: &'static str, now: f32, before: Option<f32>) -> Self {
        Self {
            what,
            now,
            before,
            less_is_better: false,
        }
    }

    /// `None` if it is the same, also if it only looks so.
    fn difference(&self) -> Option<(String, bool)> {
        let more = self.now - self.before?;
        let text = number(more.abs());
        let sign = if more > 0.0 { '+' } else { '−' };
        (text != "0").then(|| (format!("{sign}{text}"), (more > 0.0) != self.less_is_better))
    }

    fn line(&self) -> Line {
        Line {
            picture: None,
            what: self.what,
            value: number(self.now),
            more: self.difference(),
            highlit: false,
        }
    }
}

/// As high as what it tells of, but all of it on the screen.
pub(super) fn card(ui: &Ui, panel: Rect, shown: &Shown, pointed: Pointed) {
    const NAME: &str = "hint";
    let lowest = panel.bottom() - height_of(ui, NAME);
    let top = pointed.top.min(lowest).max(panel.top());
    let (side, corner) = (Align2::RIGHT_TOP, pos2(panel.left(), top));
    panel_at(ui, NAME, side, corner, WIDTH, |ui| match pointed.what {
        What::Stats => stats(ui, shown),
        What::Experience => experience(ui, shown, false),
        // The label on the panel is short, so the card says the word in full.
        What::Level => experience(ui, shown, true),
        What::Zoom(closer) => zoom(ui, shown, closer),
        What::Thing(spot) => thing(ui, shown, spot),
    });
}

/// What a button of the map does, and its key.
fn zoom(ui: &mut Ui, shown: &Shown, closer: bool) {
    let (command, what) = match closer {
        true => (Command::MapCloser, "Карта ближе"),
        false => (Command::MapFarther, "Карта дальше"),
    };
    row(ui, ICON_LINE, |ui| {
        small_key_of(ui, shown, command);
        ui.label(what);
    });
}

/// At the upper edge, which the player is never near to. Shots go through it.
pub(super) fn message(ui: &Ui, panel: Rect, text: &str) {
    let (side, corner) = (Align2::RIGHT_TOP, panel.left_top());
    let text = RichText::new(text).small().family(bold()).color(ACCENT);
    area_at(ui, "message", side, corner, Mouse::Below, |ui| {
        widgets::panel(ui, MESSAGE_WIDTH, |ui| ui.label(text))
    });
}

/// Beside a thing that the mouse holds at `at` over the floor: what becomes of it there.
pub(super) fn loss(ui: &Ui, at: Pos2, things: Things, item: &Item) {
    // Up and to the left, where neither the thing nor the slots of the panel are.
    let corner = at - egui::Vec2::splat(SLOT_SIZE / 2.0 + LOSS_GAP);
    note_at(ui, "loss", Align2::RIGHT_BOTTOM, corner, |ui| {
        widgets::panel(ui, LOSS_WIDTH, |ui| lost(ui, things, item));
    });
}

/// What becomes of a thing that is put on the floor.
fn lost(ui: &mut Ui, things: Things, item: &Item) {
    let life = things.content.rules.player.drop_life;
    ui.colored_label(WARNING, format!("Исчезнет с пола через {}", time(life)));
    let kind = things.content.items.get(&item.def).map(|def| &def.kind);
    // As `sim` puts it down.
    if matches!(kind, Some(ItemKind::Gear { tier, .. }) if *tier == Tier::Unique) {
        ui.colored_label(WARNING, "Увидите её только вы");
    }
}

fn thing(ui: &mut Ui, shown: &Shown, spot: Spot) {
    let Some((things, item)) = shown.things.and_then(|t| Some((t, t.at(spot)?))) else {
        return;
    };
    let name = RichText::new(item_name(item, shown.bundle));
    ui.label(name.size(8.0).family(bold()).color(TITLE));
    let rules = &things.content.rules.player;
    let kind = things.content.items.get(&item.def).map(|def| &def.kind);
    let click = match kind {
        Some(ItemKind::Gear {
            slot, tier, stats, ..
        }) => {
            ui.colored_label(DIM, format!("{}, {}", name_of_slot(*slot), name_of(*tier)));
            let shot = shot_of(item, things.content);
            ui.label(purpose(*slot, shot, stats));
            let worn = things.character.gear[*slot as usize].as_ref();
            let compared = !matches!(spot, Spot::Worn(_));
            let facts = facts(things, *slot, item, worn, compared);
            lines(ui, LINE, facts.iter().map(Fact::line).collect());
            if let Some(worn) = worn.filter(|_| compared) {
                let worn = item_name(worn, shown.bundle);
                ui.colored_label(DIM, format!("Надето: {worn}"));
            }
            Some("Двойной щелчок – надеть")
        }
        Some(ItemKind::StatPotion(stat)) => {
            ui.colored_label(DIM, "Зелье");
            ui.label(format!("{} – навсегда", purpose_of(*stat)));
            potion(ui, things, *stat).then_some("Двойной щелчок – выпить")
        }
        Some(ItemKind::HealPotion) => {
            ui.colored_label(DIM, "Чай");
            let room = has_room_for_tea(things.character, things.content);
            let what = format!("Чашка возвращает {} здоровья", rules.heal_amount);
            ui.label(what);
            let line = Line {
                picture: None,
                what: "У вас",
                value: format!("{} из {}", things.character.heals, rules.heal_max),
                more: None,
                highlit: !room,
            };
            lines(ui, LINE, vec![line]);
            if !room {
                ui.colored_label(WARNING, "Больше чая не унести");
            }
            room.then_some("Двойной щелчок – перелить к чаю")
        }
        None => {
            ui.label("Игра её больше не знает. Она только занимает место");
            None
        }
    };
    let click = match spot {
        Spot::Worn(_) => {
            let room = can_take(things.character, item, things.content);
            room.then_some("Двойной щелчок – снять")
        }
        Spot::Bag(_) if can_take(things.character, item, things.content) => {
            Some("Двойной щелчок – взять")
        }
        Spot::Bag(_) => {
            // Why tea cannot be taken is told above.
            if kind != Some(&ItemKind::HealPotion) {
                ui.colored_label(WARNING, "В рюкзаке нет места");
            }
            None
        }
        Spot::Backpack(_) => click,
    };
    if let Some(click) = click {
        ui.colored_label(ACCENT, click);
    }
    // What lies on the floor is there already.
    if !matches!(spot, Spot::Bag(_)) {
        ui.colored_label(DIM, "Потяните на поле – выбросить");
    }
}

/// `false` if the potion is of no use any more.
fn potion(ui: &mut Ui, things: Things, stat: Stat) -> bool {
    let now = things.character.base.get(stat);
    let Some((more, cap)) = growth(things.character, stat, things.content) else {
        return false;
    };
    let useful = more > 0;
    let line = Line {
        picture: None,
        what: name_of_stat(stat),
        value: format!("{now} из {cap}"),
        more: useful.then(|| (format!("+{more}"), true)),
        highlit: !useful,
    };
    lines(ui, LINE, vec![line]);
    if !useful {
        ui.colored_label(WARNING, "Выше уже не поднять");
    }
    useful
}

/// Everything that is worth a line. With `compared`, each has the difference to what is worn.
fn facts(
    things: Things,
    slot: Slot,
    item: &Item,
    worn: Option<&Item>,
    compared: bool,
) -> Vec<Fact> {
    let content = things.content;
    let mut gear = things.character.gear.clone();
    gear[slot as usize] = Some(item.clone());
    let mut facts = Vec::new();

    if let Some(shot) = shot_of(item, content) {
        // As hard as it really hits, once it is worn.
        let hits = |shot: &ShotDef, gear: &[Option<Item>; 4]| {
            let stats = effective_stats(&things.character.base, gear, content);
            damage_to_enemy(shot.damage, stats.atk) as f32
        };
        let other = worn.and_then(|worn| shot_of(worn, content));
        let before = |of: fn(&ShotDef) -> f32| other.filter(|_| compared).map(of);
        // Without a weapon, nobody is hurt at all.
        let old_hit = other.map_or(0.0, |other| hits(other, &things.character.gear));
        facts.push(Fact::new(
            "Урон пули",
            hits(shot, &gear),
            compared.then_some(old_hit),
        ));
        let range = |shot: &ShotDef| shot.speed * shot.life;
        for (what, of, always) in [
            (
                "Пуль",
                (|shot| f32::from(shot.count)) as fn(&ShotDef) -> f32,
                shot.count > 1,
            ),
            ("Дальность", range, true),
            ("Скорость пули", |shot| shot.speed, false),
            ("Размер пули", |shot| shot.radius, false),
        ] {
            let fact = Fact::new(what, of(shot), before(of));
            if always || fact.difference().is_some() {
                facts.push(fact);
            }
        }
        let mut mana = Fact::new("Тратит маны", shot.mana as f32, before(|s| s.mana as f32));
        mana.less_is_better = true;
        if shot.mana > 0 || mana.difference().is_some() {
            facts.push(mana);
        }
    }

    let bonus = bonus_of(Some(item), content);
    let before = bonus_of(worn, content);
    for stat in Stat::ALL {
        let (now, before) = (points(&bonus, stat), points(&before, stat));
        if now > 0 || (compared && before > 0) {
            let before = compared.then_some(before as f32);
            facts.push(Fact::new(name_of_stat(stat), now as f32, before));
        }
    }
    facts
}

/// The numbers stand below each other, at the edge or before the differences if there are any.
fn lines(ui: &mut Ui, height: f32, lines: Vec<Line>) {
    let compared = lines.iter().any(|line| line.more.is_some());
    let end_of_line = Layout::right_to_left(Align::Center);
    for line in lines {
        let colour = if line.highlit { ACCENT } else { TEXT };
        row(ui, height, |ui| {
            if let Some(picture) = line.picture {
                icon(ui, picture);
            }
            ui.colored_label(colour, line.what);
            ui.with_layout(end_of_line, |ui| {
                if compared {
                    let room = vec2(DIFFERENCE, ui.available_height());
                    ui.allocate_ui_with_layout(room, end_of_line, |ui| {
                        ui.set_width(DIFFERENCE);
                        if let Some((more, good)) = line.more {
                            let colour = if good { GOOD } else { WARNING };
                            ui.label(RichText::new(more).family(bold()).color(colour));
                        }
                    });
                }
                ui.label(RichText::new(line.value).family(bold()).color(colour));
            });
        });
    }
}

/// How far it is to the next level, with the level before it if that is `named`. On the last one,
/// there is no further to go, and only the level is left to tell.
fn experience(ui: &mut Ui, shown: &Shown, named: bool) {
    let Some(things) = shown.things else {
        return;
    };
    let Character { level, xp, .. } = things.character;
    let level_told = format!("Уровень {level}");
    ui.label(match xp_to_leave(*level, &things.content.rules.levels) {
        Some(all) if named => format!("{level_told} · Опыт: {xp}/{all}"),
        Some(all) => format!("Опыт: {xp}/{all}"),
        None => level_told,
    });
}

/// What the class can reach by potions, what of it is there, and what the gear adds.
fn stats(ui: &mut Ui, shown: &Shown) {
    let Some(things) = shown.things else {
        return;
    };
    let Character {
        base, gear, class, ..
    } = things.character;
    let cap = things.content.classes.get(class).map(|class| class.cap);
    let whole = effective_stats(base, gear, things.content);
    ui.label(RichText::new("Сейчас и предел").family(bold()));
    let all = Stat::ALL.map(|stat| {
        let now = base.get(stat);
        let more = whole.get(stat).saturating_sub(now);
        let cap = cap.map(|cap| cap.get(stat));
        Line {
            picture: Some(picture_of(stat)),
            what: name_of_stat(stat),
            value: cap.map_or(now.to_string(), |cap| format!("{now}/{cap}")),
            more: (more > 0).then(|| (format!("+{more}"), true)),
            highlit: cap.is_some_and(|cap| now >= cap),
        }
    });
    let dressed = all.iter().any(|line| line.more.is_some());
    lines(ui, ICON_LINE, all.into());
    if dressed {
        ui.colored_label(DIM, "С плюсом – от надетых вещей");
    }
}

/// Without a comma if there is nothing after it.
fn number(value: f32) -> String {
    let tenths = (value * 10.0).round() / 10.0;
    // As it is written in Russian.
    format!("{tenths}").replace('.', ",")
}

/// In minutes if there is nothing left over.
fn time(seconds: f32) -> String {
    if seconds % 60.0 == 0.0 {
        format!("{} мин", number(seconds / 60.0))
    } else {
        format!("{} с", number(seconds))
    }
}

fn shot_of<'a>(item: &Item, content: &'a Content) -> Option<&'a ShotDef> {
    sim::player::shot_def(&item.def, content)
}

fn bonus_of(item: Option<&Item>, content: &Content) -> StatBonus {
    let def = item.and_then(|item| content.items.get(&item.def));
    match def.map(|def| &def.kind) {
        Some(ItemKind::Gear { stats, .. }) => *stats,
        _ => StatBonus::default(),
    }
}

fn points(bonus: &StatBonus, stat: Stat) -> u32 {
    match stat {
        Stat::Hp => bonus.hp,
        Stat::Mp => bonus.mp,
        Stat::Atk => bonus.atk,
        Stat::Def => bonus.def,
        Stat::Spd => bonus.spd,
        Stat::Dex => bonus.dex,
        Stat::Vit => bonus.vit,
        Stat::Wis => bonus.wis,
    }
}

/// What the thing is good for.
fn purpose(slot: Slot, shot: Option<&ShotDef>, bonus: &StatBonus) -> String {
    if let Some(shot) = shot {
        let begin = match slot {
            Slot::Ability => "Залп за ману",
            _ => "Стреляет",
        };
        return match shot.count {
            1 => format!("{begin}: одна пуля"),
            _ if shot.arc_deg >= 360.0 => format!("{begin}: пули во все стороны"),
            _ => format!("{begin}: пули веером"),
        };
    }
    let given = Stat::ALL
        .into_iter()
        .filter(|stat| points(bonus, *stat) > 0);
    let given: Vec<&str> = given.map(purpose_of).collect();
    given.join(". ")
}

/// What a stat is good for.
fn purpose_of(stat: Stat) -> &'static str {
    match stat {
        Stat::Hp => "Больше здоровья",
        Stat::Mp => "Больше маны",
        Stat::Atk => "Ваши пули бьют сильнее",
        Stat::Def => "Чужие пули ранят слабее",
        Stat::Spd => "Вы ходите быстрее",
        Stat::Dex => "Вы стреляете чаще",
        Stat::Vit => "Здоровье прибывает быстрее",
        Stat::Wis => "Мана прибывает быстрее",
    }
}

fn name_of_stat(stat: Stat) -> &'static str {
    match stat {
        Stat::Hp => "Здоровье",
        Stat::Mp => "Мана",
        Stat::Atk => "Атака",
        Stat::Def => "Защита",
        Stat::Spd => "Скорость",
        Stat::Dex => "Ловкость",
        Stat::Vit => "Живучесть",
        Stat::Wis => "Мудрость",
    }
}

pub(super) fn picture_of(stat: Stat) -> &'static str {
    match stat {
        Stat::Hp => "stat_hp",
        Stat::Mp => "stat_mp",
        Stat::Atk => "stat_atk",
        Stat::Def => "stat_def",
        Stat::Spd => "stat_spd",
        Stat::Dex => "stat_dex",
        Stat::Vit => "stat_vit",
        Stat::Wis => "stat_wis",
    }
}

fn name_of_slot(slot: Slot) -> &'static str {
    match slot {
        Slot::Weapon => "Оружие",
        Slot::Ability => "Умение",
        Slot::Armor => "Броня",
        Slot::Ring => "Кольцо",
    }
}

fn name_of(tier: Tier) -> &'static str {
    match tier {
        Tier::T1 => "тир 1",
        Tier::T2 => "тир 2",
        Tier::T3 => "тир 3",
        Tier::T4 => "тир 4",
        Tier::Unique => "уникальное",
    }
}
