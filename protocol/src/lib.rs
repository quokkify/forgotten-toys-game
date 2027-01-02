//! The messages between the client and the server. Both sides are built from this crate, and
//! `PROTOCOL_VERSION` tells apart builds that would not understand each other.

pub mod bench;
mod packs;
mod parts;

use std::collections::BTreeMap;
use std::mem;

use glam::Vec2;
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize};
use sim::character::{Character, CharacterId, CharacterSummary, Item};
use sim::defs::{Bundle, ClassId, MAX_PAGE_PIXELS, MAX_PAGE_SIDE, Page, Sprite, at_most};
use sim::inventory::{InvAction, InvReject};
use sim::loot::Bag;
use sim::map::{BLOCK, Block, MAX_BLOCK_SIDE, Map, Picture};
use sim::player::{InputFrame, PlayerState};
use sim::world::{CombatEvent, World, WorldKind};
#[cfg(feature = "dev")]
use sim::world::{DevCommand, DevReject};
use sim::{EntityId, Tick};

pub use packs::{Held, MAX_PACKS, Pack, PackError, PackHash, PackInfo, PackKind, cut};
pub use parts::{ContentPart, ContentParts, MAX_CONTENT, MAX_PART, PartError};

pub const PROTOCOL_VERSION: u32 = 20;
/// The most frames that one `ClientMsg::Inputs` may carry: about a second of them.
pub const MAX_FRAMES: usize = 64;
/// The most living characters a profile may have.
pub const MAX_CHARACTERS: u32 = 4;
/// The most bytes of one message to a client. None comes near it since the content goes in parts.
pub const MAX_SERVER_MESSAGE: usize = 1 << 20;
const MAX_PROFILE_NAME: usize = 32;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ClientMsg {
    /// The first message of every connection.
    Hello {
        version: u32,
        profile: String,
    },
    Create {
        class: ClassId,
    },
    Play {
        id: CharacterId,
    },
    Inputs {
        /// From the last `Enter`. What is meant for any other stay is ignored.
        you: EntityId,
        #[serde(deserialize_with = "at_most::<MAX_FRAMES, _, _>")]
        frames: Vec<InputFrame>,
    },
    /// What the player does with its things.
    Inv {
        /// As in `Inputs`.
        you: EntityId,
        action: InvAction,
    },
    EnterPortal,
    Escape,
    /// The window or the tab cannot be seen any more.
    Hidden,
    ToMenu,
    Ping(u32),
    /// The last one, so that every other has the same number in a game for players, which is built
    /// without it.
    #[cfg(feature = "dev")]
    Dev {
        /// As in `Inputs`.
        you: EntityId,
        command: DevCommand,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ServerMsg {
    /// The connection is at the list of characters.
    Welcome {
        characters: Vec<CharacterSummary>,
    },
    /// Too large for one message. It is sent as `Part`s, and a client takes it in no other way.
    Content(#[serde(deserialize_with = "sound_bundle")] Box<Bundle>),
    /// Clients of every version have to understand `Refusal::Version`, so its number stays.
    Refused(Refusal),
    Enter {
        world: WorldKind,
        /// A key of `Bundle::maps`.
        map: String,
        tick: Tick,
        you: EntityId,
        state: PlayerState,
        character: Character,
        /// What `World::recap` tells instead of everything up to event number `seen_event`, which is
        /// the first that the inputs carry.
        events: Vec<CombatEvent>,
        seen_event: u32,
    },
    Snapshot(Snapshot),
    /// Every bag that this player may see, as `World::bags_for` has them, whenever that has changed.
    /// There are none on entering a world.
    Loot(Vec<Bag>),
    /// The character as it is on disk now.
    Character(Character),
    Died(DeathReport),
    Notice(Notice),
    Pong(u32),
    Part(ContentPart),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub tick: Tick,
    pub me: PlayerState,
    pub frozen: bool,
    /// How many ticks before its time the least timely input since the previous snapshot came.
    /// Negative is late.
    pub slack: i16,
    /// What the player wears, if that has changed since the previous snapshot. The ticks after that
    /// of `me` are played with it.
    pub gear: Option<[Option<Item>; 4]>,
    pub others: Vec<OtherPlayer>,
    /// What has happened since the previous snapshot.
    pub events: Vec<(u32, CombatEvent)>,
}

impl Snapshot {
    /// What `world` looks like to player `id`, who has been told of the events up to `after`. `None`
    /// if there is no such player. Only a `Feed` knows whether its gear is news.
    pub fn of(world: &World, id: EntityId, slack: i16, after: u32) -> Option<Self> {
        let others = world.players().filter(|(other, ..)| *other != id);
        Some(Self {
            tick: world.tick(),
            me: world.player(id)?.clone(),
            frozen: world.frozen(id),
            slack,
            gear: None,
            others: others
                .map(|(id, state, character)| OtherPlayer {
                    id,
                    class: character.class.clone(),
                    tick: state.tick,
                    pos: state.pos,
                    hp: state.hp / state.stats.hp as f32,
                })
                .collect(),
            events: world.events_since(after).to_vec(),
        })
    }
}

/// What a player has been told about the world it is in, to tell it only the news.
pub struct Feed {
    player: EntityId,
    /// The number of the last event sent.
    told: u32,
    /// The smallest since the last snapshot, `None` if no input has come.
    slack: Option<i16>,
    /// The slack in the last snapshot.
    last_slack: i16,
    gear: [Option<Item>; 4],
    loot: Vec<Bag>,
    /// What `loot` goes by, `None` before the first look.
    bags_version: Option<u64>,
}

impl Feed {
    /// Begins with the `Enter` to send. `map` is a key of `Bundle::maps`. `None` if there is no such
    /// player.
    pub fn start(world: &World, player: EntityId, map: &str) -> Option<(Self, ServerMsg)> {
        let character = world.character(player)?.clone();
        let feed = Self {
            player,
            told: world.last_event(),
            slack: None,
            last_slack: 0,
            gear: character.gear.clone(),
            loot: Vec::new(),
            bags_version: None,
        };
        let enter = ServerMsg::Enter {
            world: world.kind(),
            map: map.to_owned(),
            tick: world.tick(),
            you: player,
            state: world.player(player)?.clone(),
            character,
            events: world.recap(),
            seen_event: feed.told,
        };
        Some((feed, enter))
    }

    /// Takes note of an input for `tick` that has just come. Returns its slack.
    pub fn hear_input(&mut self, world: &World, tick: Tick) -> i16 {
        let next = i64::from(world.tick()) + 1;
        let slack = (i64::from(tick) - next).clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16;
        self.slack = Some(self.slack.map_or(slack, |least| least.min(slack)));
        slack
    }

    /// The news about the bags that the player may see, if there is any.
    pub fn loot(&mut self, world: &World) -> Option<ServerMsg> {
        // On most ticks there is none, and hundreds of bags may lie there.
        // No test pins that unchanged bags are skipped: without that, only the time shows it.
        let version = Some(world.bags_version());
        if version == self.bags_version {
            return None;
        }
        self.bags_version = version;
        let loot = world.bags_for(self.player);
        if loot == self.loot {
            return None;
        }
        self.loot.clone_from(&loot);
        Some(ServerMsg::Loot(loot))
    }

    /// `None` if the player is not in the world any more.
    pub fn snapshot(&mut self, world: &World) -> Option<Snapshot> {
        self.last_slack = self.slack.take().unwrap_or(self.last_slack);
        let mut snapshot = Snapshot::of(world, self.player, self.last_slack, self.told)?;
        let gear = &world.character(self.player)?.gear;
        if *gear != self.gear {
            self.gear = gear.clone();
            snapshot.gear = Some(gear.clone());
        }
        if let Some((number, _)) = snapshot.events.last() {
            self.told = *number;
        }
        Some(snapshot)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OtherPlayer {
    pub id: EntityId,
    pub class: ClassId,
    /// The player's own clock: `pos` belongs to this tick, not to the one of the snapshot.
    pub tick: Tick,
    pub pos: Vec2,
    /// The share of health left.
    pub hp: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeathReport {
    /// As the player knows it.
    pub killer: String,
    pub rounds: u32,
    pub level: u8,
    pub gear: [Option<Item>; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
    Version {
        server: u32,
    },
    InUse,
    Limit,
    NoSuchCharacter,
    ArenaLocked,
    Malformed,
    /// A server obeys `ClientMsg::Dev` only if it is started for that.
    #[cfg(feature = "dev")]
    NoDev,
}

impl Refusal {
    pub fn text(self) -> &'static str {
        match self {
            Self::Version { .. } => "Версии игры и сервера не совпали. Обновите игру",
            Self::InUse => "Персонаж уже в игре",
            Self::Limit => "Больше персонажей создать нельзя",
            Self::NoSuchCharacter => "Такого персонажа нет",
            Self::ArenaLocked => "На ковре ещё идёт бой, из которого вы ушли. Дождитесь нового",
            Self::Malformed => "Сервер не понял запрос",
            #[cfg(feature = "dev")]
            Self::NoDev => "Сервер запущен без dev. Введите ./play stop, потом ./play dev",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Notice {
    PortalTooFar,
    NoPortal,
    AtticFull,
    SaveFailed,
    Inv(InvReject),
    /// More actions with things than anyone clicks. Those that are too many do nothing.
    TooFast,
    #[cfg(feature = "dev")]
    Dev(DevReject),
}

impl Notice {
    pub fn text(self) -> &'static str {
        match self {
            Self::PortalTooFar => "Подойдите ближе к дверце",
            Self::NoPortal => "Здесь нет дверцы",
            Self::AtticFull => "На чердаке нет места",
            Self::SaveFailed => {
                "Не удалось сохранить персонажа, сервер остановлен. \
                 Последние изменения могли пропасть"
            }
            Self::Inv(InvReject::BagFull) => {
                "Больше не помещается. Используйте или выбросьте лишнее"
            }
            Self::Inv(InvReject::StatAtCap) => {
                "Выше уже не поднять. Этот пузырёк можно выбросить на пол"
            }
            Self::Inv(InvReject::WrongSlot) => "Так не получится: вещи надевают, а зелья пьют",
            Self::Inv(InvReject::Nothing) => "Здесь уже пусто. Выберите другую вещь",
            Self::Inv(InvReject::TooFar) => "Подойдите ближе к мешку",
            Self::Inv(InvReject::WrongPlace) => "Сюда эту вещь не положить",
            Self::TooFast => "Слишком много действий сразу. Подождите секунду",
            #[cfg(feature = "dev")]
            Self::Dev(reject) => match reject {
                DevReject::Unknown => "Сервер такого не знает. Выберите другое",
                DevReject::NoBoss => "Босса сейчас нет. Сначала начните бой",
                DevReject::BagFull => "В рюкзаке нет места. Вещь не взята",
                DevReject::Blocked => "Там стена или край. Выберите другое место",
                DevReject::Leaving => "Вы уже уходите в город. Попробуйте там",
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DecodeError {
    #[error("the message has {0} bytes, and {MAX_SERVER_MESSAGE} is the most")]
    TooLarge(usize),
    #[error("the message is malformed")]
    Malformed(#[from] postcard::Error),
    #[error("the message goes on after its end")]
    TrailingBytes,
    #[error("the content has come as a message of its own instead of in parts")]
    WholeContent,
    #[error("a part of the content does not fit: {0}")]
    Part(#[from] PartError),
}

impl DecodeError {
    /// For the player, who sees the connection end because of it.
    pub fn text(&self) -> &'static str {
        match self {
            Self::Part(_) => {
                "Картинки и правила игры пришли с ошибкой. Игра подключится и загрузит их заново"
            }
            Self::TooLarge(_) | Self::Malformed(_) | Self::TrailingBytes | Self::WholeContent => {
                "Игра не поняла сообщение сервера и подключится заново"
            }
        }
    }
}

pub fn encode<T: Serialize>(m: &T) -> Vec<u8> {
    postcard::to_stdvec(m).expect("messages hold only types that postcard can encode")
}

pub fn decode<T: DeserializeOwned>(b: &[u8]) -> Result<T, DecodeError> {
    let (message, rest) = postcard::take_from_bytes(b)?;
    if rest.is_empty() {
        Ok(message)
    } else {
        Err(DecodeError::TrailingBytes)
    }
}

/// Whether the server lets in a `Hello` with this profile.
pub fn is_profile_name(name: &str) -> bool {
    (1..=MAX_PROFILE_NAME).contains(&name.chars().count())
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
}

/// Part of decoding, so that no client can forget it: `sim` indexes maps without checking, and the
/// renderer looks for every sprite on its page.
fn sound_bundle<'de, D: Deserializer<'de>>(d: D) -> Result<Box<Bundle>, D::Error> {
    let bundle = Box::<Bundle>::deserialize(d)?;
    for map in bundle.maps.values() {
        sound_map(map).map_err(D::Error::custom)?;
    }
    let sizes: Option<Vec<_>> = bundle.pages.iter().map(page_size).collect();
    let sizes = sizes.ok_or_else(|| D::Error::custom("a page is not made of strips"))?;
    sound_pages(&sizes, &bundle.sprites).map_err(D::Error::custom)?;
    if !every_page_has_its_map(&bundle) {
        return Err(D::Error::custom("a page is for a map that is not there"));
    }
    if !every_map_has_its_pages(&bundle) {
        return Err(D::Error::custom("a map needs the page of another one"));
    }
    Ok(bundle)
}

/// Whether the tiles, blocks and pictures of a map are as `sim` and the renderer expect them.
fn sound_map(map: &Map) -> Result<(), &'static str> {
    if !has_all_tiles(map) {
        return Err("a map has unsound tiles");
    }
    if !has_sorted_pictures(map) {
        return Err("the pictures of a map are out of order");
    }
    Ok(())
}

/// Whether pages of these sizes fit into textures, and every sprite is on one of them.
fn sound_pages(sizes: &[[u32; 2]], sprites: &BTreeMap<String, Sprite>) -> Result<(), &'static str> {
    if sizes
        .as_flattened()
        .iter()
        .any(|side| *side > MAX_PAGE_SIDE)
    {
        return Err("a page is too large");
    }
    let pixels = sizes.iter().map(|[w, h]| u64::from(*w) * u64::from(*h));
    if pixels.sum::<u64>() > MAX_PAGE_PIXELS {
        return Err("the pages are too large together");
    }
    if !sprites.values().all(|sprite| sprite.is_sound(sizes)) {
        return Err("a sprite is not on its page");
    }
    Ok(())
}

fn every_page_has_its_map(bundle: &Bundle) -> bool {
    let mut maps = bundle.pages.iter().filter_map(|page| page.map.as_ref());
    maps.all(|map| bundle.maps.contains_key(map))
}

fn every_map_has_its_pages(bundle: &Bundle) -> bool {
    let page_map = |page: u8| bundle.pages.get(usize::from(page))?.map.as_deref();
    let mut maps = bundle.maps.iter();
    maps.all(|(name, map)| has_its_pages(name, map, &bundle.sprites, page_map))
}

/// Whether every sprite that a map names is on a common page or on one of this map. Those that are
/// on no page at all are not looked at. `page_map` says which map a page is the only one for.
fn has_its_pages<'a>(
    name: &str,
    map: &Map,
    sprites: &BTreeMap<String, Sprite>,
    page_map: impl Fn(u8) -> Option<&'a str>,
) -> bool {
    let names = map.sprites();
    let mut used = names.iter().filter_map(|name| sprites.get(name));
    used.all(|sprite| page_map(sprite.page).is_none_or(|other| other == name))
}

/// `None` if a strip is no WebP file or does not fit to the others.
fn page_size(page: &Page) -> Option<[u32; 2]> {
    let strips: Option<Vec<_>> = page.strips.iter().map(|strip| webp_size(strip)).collect();
    Page::size(&strips?)
}

/// Of a WebP file, from its headers, before anything is unpacked. There is one with the size before
/// the pixels, `VP8L` if they are exact and `VP8 ` if not. With alpha, the latter has another one at
/// the start of the file, `VP8X`, that must say the same. The decoder believes the first of those,
/// so there may be no second.
pub fn webp_size(file: &[u8]) -> Option<[u32; 2]> {
    let mut rest = file.strip_prefix(b"RIFF")?.get(4..)?;
    rest = rest.strip_prefix(b"WEBP")?;
    let mut said = None;
    let mut first = true;
    let size = loop {
        let (name, after) = rest.split_first_chunk()?;
        let (length, data) = after.split_first_chunk()?;
        match name {
            // 14 bits for one less than each side.
            b"VP8L" => {
                let bits = u32::from_le_bytes(*data.strip_prefix(b"\x2f")?.first_chunk()?);
                break [bits, bits >> 14].map(|side| (side & 0x3fff) + 1);
            }
            // 14 bits for each side, with two others after them.
            b"VP8 " => {
                let start = data.get(3..)?.strip_prefix(b"\x9d\x01\x2a")?;
                let bits = u32::from_le_bytes(*start.first_chunk()?);
                break [bits, bits >> 16].map(|side| side & 0x3fff);
            }
            // 24 bits for one less than each side.
            b"VP8X" if first => {
                let [w0, w1, w2, h0, h1, h2] = *data.get(4..)?.first_chunk()?;
                let sides = [[w0, w1, w2, 0], [h0, h1, h2, 0]];
                said = Some(sides.map(|side| u32::from_le_bytes(side) + 1));
            }
            b"ALPH" => {}
            _ => return None,
        }
        first = false;
        let length = u32::from_le_bytes(*length) as usize;
        rest = data.get(length.checked_next_multiple_of(2)?..)?;
    };
    said.is_none_or(|said| said == size).then_some(size)
}

fn has_all_tiles(map: &Map) -> bool {
    let tiles = u64::from(map.size.x) * u64::from(map.size.y);
    let numbered = |number: &u16| usize::from(*number) < map.names.len();
    tiles > 0
        && [map.tiles.len(), map.solid.len()].map(|len| len as u64) == [tiles, tiles]
        && map.names.first().is_some_and(String::is_empty)
        && map.tiles.iter().filter(|n| **n != BLOCK).all(numbered)
        && has_sound_blocks(map)
}

/// Whether the renderer finds those in view. What is no number has its place in the order, but a
/// search for the rows in view goes wrong there.
fn has_sorted_pictures(map: &Map) -> bool {
    [&map.decals, &map.props].into_iter().all(|pictures| {
        let all_somewhere = pictures.iter().all(|picture| picture.pos.is_finite());
        all_somewhere && Picture::are_sorted(pictures)
    })
}

/// Whether every block is as `sim` says it is, and every tile with the number of a block is under
/// exactly one. There are as many tiles as the map should have.
fn has_sound_blocks(map: &Map) -> bool {
    let mut bare: Vec<_> = map.tiles.iter().map(|number| *number == BLOCK).collect();
    let is_sound = |block: &Block| {
        let Block { corner, size, name } = *block;
        size.min_element() > 0
            && size.max_element() <= MAX_BLOCK_SIDE
            // Without a sum, which may be too large for its type.
            && size.cmple(map.size).all()
            && corner.cmple(map.size - size).all()
            && (1..map.names.len()).contains(&usize::from(name))
            && block.tiles().all(|tile| {
                let i = (tile.y * map.size.x + tile.x) as usize;
                map.solid[i] && mem::take(&mut bare[i])
            })
    };
    map.blocks
        .is_sorted_by_key(|block| (block.corner.y, block.corner.x))
        && map.blocks.iter().all(is_sound)
        && !bare.contains(&true)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fmt::Debug;

    use glam::{UVec2, uvec2, vec2};
    use sim::arena::ArenaPhase;
    use sim::bullets::Emission;
    use sim::defs::{
        ArenaRules, AtticRules, Content, EnemyDefId, Ground, ItemDefId, LevelRules,
        MAX_GROUND_BYTES, MAX_GROUNDS, MAX_PAGES, MAX_STRIPS, PatternId, PlayerRules, Rules, STRIP,
        Slot, Sprite, Stats,
    };
    use sim::inventory::Place;
    use sim::loot::BagId;
    use sim::math::Angle;

    use super::*;

    fn stats() -> Stats {
        Stats {
            hp: 200,
            mp: 100,
            atk: 10,
            def: 11,
            spd: 12,
            dex: 13,
            vit: 14,
            wis: 15,
        }
    }

    fn musket() -> Option<Item> {
        Some(Item {
            uid: u64::MAX,
            def: ItemDefId("musket".to_owned()),
        })
    }

    fn state() -> PlayerState {
        PlayerState {
            tick: 70_000,
            pos: vec2(1.5, -2.25),
            hp: 180.5,
            mp: 0.1,
            stats: stats(),
            heals: 2,
            next_shot: 70_000.25,
            next_ability: 70_030,
            next_heal: 0,
            shot_seq: 9,
            taken: vec![(3, 15)],
            resumed_event: 3,
        }
    }

    fn events() -> Vec<(u32, CombatEvent)> {
        let fire = Emission {
            seq: 4,
            enemy: EntityId(900),
            tick: 70_015,
            origin: vec2(3.0, 4.0),
            angle: Angle(16384),
            pattern: PatternId("ring".to_owned()),
            speed_mul: 1.08,
        };
        let enemy = EntityId(1 << 31 | 1);
        let pattern = PatternId("ring".to_owned());
        let events = [
            CombatEvent::Fire(fire),
            CombatEvent::Spawn {
                enemy,
                def: EnemyDefId("mouse".to_owned()),
                tick: 70_016,
                pos: vec2(5.0, 6.0),
                hp: 4200,
                max_hp: 5100,
            },
            CombatEvent::Move {
                enemy,
                from_tick: 70_020,
                to_tick: 70_050,
                from: vec2(5.0, 6.0),
                to: vec2(-7.5, 8.0),
            },
            CombatEvent::Telegraph {
                enemy,
                from_tick: 70_050,
                to_tick: 70_080,
                pattern,
                angle: Angle(u16::MAX),
            },
            CombatEvent::State {
                enemy,
                tick: 70_081,
                invulnerable: true,
                pose: "still".to_owned(),
            },
            CombatEvent::EnemyHit {
                enemy,
                by: EntityId(5),
                damage: 26,
                tick: 69_998,
            },
            CombatEvent::LevelUp {
                who: EntityId(5),
                level: 8,
                tick: 70_018,
            },
            CombatEvent::EnemyDied {
                enemy,
                tick: 69_999,
            },
            CombatEvent::Arena {
                phase: ArenaPhase::Countdown {
                    round: 2,
                    boss_at: vec2(9.5, 10.0),
                    until: 70_300,
                },
                lap: 1,
            },
        ];
        (4..).zip(events).collect()
    }

    fn inputs(frames: usize) -> ClientMsg {
        let frame = InputFrame {
            tick: 70_003,
            seen_event: 4,
            mv: Some(Angle(1)),
            aim: Angle(u16::MAX),
            buttons: 5,
        };
        ClientMsg::Inputs {
            you: EntityId(5),
            frames: vec![frame; frames],
        }
    }

    /// As much of a WebP file as tells its size.
    pub(crate) fn webp(width: u32, height: u32) -> Vec<u8> {
        let size = (width - 1) | (height - 1) << 14;
        [b"RIFF\0\0\0\0WEBPVP8L\0\0\0\0\x2f", &size.to_le_bytes()[..]].concat()
    }

    /// A page of one strip.
    pub(crate) fn single(strip: Vec<u8>) -> Page {
        let strips = vec![strip];
        Page { map: None, strips }
    }

    /// A page of this size with strips that `strip` makes, given the size of each.
    fn page(strip: impl Fn(u32, u32) -> Vec<u8>, width: u32, height: u32) -> Page {
        let tops = (0..height).step_by(STRIP as usize);
        let strips = tops.map(|top| strip(width, STRIP.min(height - top)));
        Page {
            map: None,
            strips: strips.collect(),
        }
    }

    pub(crate) fn bundle(size: UVec2, floor: usize, solid: usize) -> ServerMsg {
        let map = Map {
            size,
            names: vec![String::new(), "wood".to_owned()],
            tiles: vec![1; floor],
            solid: vec![false; solid],
            blocks: Vec::new(),
            circle: Some((vec2(1.0, 1.0), 1.0)),
            spawn: vec2(1.0, 1.0),
            entrances: Vec::new(),
            portals: Vec::new(),
            decals: Vec::new(),
            props: Vec::new(),
            backdrop: None,
        };
        let content = Content {
            rules: Rules {
                player: PlayerRules {
                    radius: 0.3,
                    stat_origin: 10,
                    speed_base: 4.0,
                    speed_per_point: 0.1,
                    speed_max: 5.0,
                    shots_base: 2.5,
                    shots_per_dex: 0.05,
                    hp_regen_base: 0.5,
                    hp_regen_per_vit: 0.05,
                    mp_regen_base: 2.0,
                    mp_regen_per_wis: 0.1,
                    min_damage_share: 0.15,
                    heal_amount: 80,
                    heal_max: 6,
                    heal_cooldown: 0.5,
                    ability_cooldown: 0.5,
                    hits_per_volley: 2,
                    pot_points: 1,
                    pot_vitals: 5,
                    drop_life: 60.0,
                },
                arena: ArenaRules {
                    rounds: vec![EnemyDefId("mouse".to_owned())],
                    countdown: 5.0,
                    boss_distance: 6.0,
                    loot_pause: 15.0,
                    hp_per_lap: 1.4,
                    bullet_speed_per_lap: 1.08,
                    bullet_speed_cap: 1.4,
                    hp_per_extra_player: 0.7,
                    unique_per_lap: 1.25,
                    pots_per_lap: 1,
                    loot_share: 0.05,
                },
                attic: AtticRules { players: 50 },
                levels: LevelRules {
                    max: 20,
                    xp_first: 60,
                    xp_step: 80,
                    kill_share: 0.08,
                    prize_share: 0.4,
                    xp_radius: 16.0,
                },
            },
            classes: BTreeMap::new(),
            items: BTreeMap::new(),
            patterns: BTreeMap::new(),
            enemies: BTreeMap::new(),
            loot: BTreeMap::new(),
        };
        let sprite = Sprite {
            page: 1,
            rect: [8, 8, 24, 48],
            density: 8,
        };
        ServerMsg::Content(Box::new(Bundle {
            content,
            pages: vec![single(webp(64, 64)), single(webp(32, 56))],
            sprites: BTreeMap::from([("wood".to_owned(), sprite)]),
            maps: BTreeMap::from([("town".to_owned(), map)]),
            grounds: BTreeMap::new(),
        }))
    }

    fn character() -> Character {
        Character {
            id: 7,
            class: ClassId("soldier".to_owned()),
            base: stats(),
            gear: [musket(), None, None, None],
            bag: Default::default(),
            heals: 2,
            rounds_cleared: 1,
            level: 7,
            xp: 180,
        }
    }

    #[test]
    fn a_snapshot_shows_the_world_to_one_of_its_players() {
        let ServerMsg::Content(bundle) = bundle(uvec2(2, 3), 6, 6) else {
            unreachable!();
        };
        let map = bundle.maps["town"].clone();
        let mut world = World::new(WorldKind::Town, map.into(), bundle.content.into(), 1);
        let (before, me, after) = (EntityId(4), EntityId(5), EntityId(6));
        for id in [before, me, after] {
            world.join(id, character()).unwrap();
        }
        let ClientMsg::Inputs { frames, .. } = inputs(1) else {
            unreachable!();
        };
        let input = InputFrame {
            tick: 1,
            ..frames[0]
        };
        for id in [before, me] {
            world.push_input(id, input).unwrap();
        }
        world.step();

        let other = |id| {
            let state = world.player(id).unwrap();
            OtherPlayer {
                id,
                class: ClassId("soldier".to_owned()),
                tick: state.tick,
                pos: state.pos,
                hp: 1.0,
            }
        };
        assert_eq!((other(before).tick, other(after).tick), (1, 0));
        // The first of the two events is that `before` has come to play.
        let resumed = CombatEvent::Resumed {
            player: me,
            tick: 1,
        };
        let expected = Snapshot {
            tick: 1,
            me: world.player(me).unwrap().clone(),
            frozen: false,
            slack: -3,
            gear: None,
            others: vec![other(before), other(after)],
            events: vec![(2, resumed)],
        };
        assert_eq!(Snapshot::of(&world, me, -3, 1), Some(expected));
        assert!(Snapshot::of(&world, after, 0, 0).unwrap().frozen);
        assert_eq!(Snapshot::of(&world, EntityId(7), 0, 0), None);
    }

    #[test]
    fn messages_survive_the_trip() {
        let enter = ServerMsg::Enter {
            world: WorldKind::Arena,
            map: "arena".to_owned(),
            tick: 70_001,
            you: EntityId(5),
            state: state(),
            character: character(),
            events: events().into_iter().map(|(_, event)| event).collect(),
            seen_event: 12,
        };
        let snapshot = ServerMsg::Snapshot(Snapshot {
            tick: 70_002,
            me: state(),
            frozen: true,
            slack: -3,
            gear: Some([None, musket(), None, None]),
            others: vec![OtherPlayer {
                id: EntityId(6),
                class: ClassId("soldier".to_owned()),
                tick: 69_999,
                pos: vec2(0.5, 0.5),
                hp: 0.25,
            }],
            events: events(),
        });
        let bag = Bag {
            id: BagId(70_003),
            pos: vec2(20.0, 21.5),
            items: vec![None, musket()],
            owner: Some(7),
            until: None,
            pending: Vec::new(),
        };
        let common = Bag {
            owner: None,
            until: Some(70_004),
            ..bag.clone()
        };
        let loot = ServerMsg::Loot(vec![bag, common]);
        let notice = ServerMsg::Notice(Notice::Inv(InvReject::TooFar));
        let grown = ServerMsg::Character(character());
        let died = ServerMsg::Died(DeathReport {
            killer: "mouse".to_owned(),
            rounds: 2,
            level: 7,
            gear: [musket(), None, None, None],
        });
        let content = bundle(uvec2(2, 3), 6, 6);
        for message in [enter, snapshot, loot, notice, grown, died, content] {
            assert_eq!(decode(&encode(&message)), Ok(message));
        }

        let take = ClientMsg::Inv {
            you: EntityId(5),
            action: InvAction::Take(BagId(70_003), 3),
        };
        let drop = ClientMsg::Inv {
            you: EntityId(5),
            action: InvAction::Drop(u64::MAX - 7),
        };
        let put = ClientMsg::Inv {
            you: EntityId(5),
            action: InvAction::Move {
                from: Place::Backpack(7),
                to: Place::Worn(Slot::Ring),
            },
        };
        let take_to = ClientMsg::Inv {
            you: EntityId(5),
            action: InvAction::TakeTo(BagId(70_003), 3, 7),
        };
        for message in [inputs(1), take, drop, put, take_to] {
            assert_eq!(decode(&encode(&message)), Ok(message));
        }
    }

    /// Or an old game would connect again and again instead of telling the player to update it.
    #[test]
    fn the_refusal_of_a_version_never_changes() {
        let refusal = ServerMsg::Refused(Refusal::Version { server: 9 });
        assert_eq!(encode(&refusal), [2, 0, 9]);
        let hello = ClientMsg::Hello {
            version: 10,
            profile: "a".to_owned(),
        };
        assert_eq!(encode(&hello), [0, 10, 1, b'a']);
    }

    /// Everything else has the same number in a build without them, and a server that has never heard
    /// of them refuses them by theirs.
    #[test]
    fn what_only_developers_have_comes_last() {
        let move_to = DevCommand::Move(vec2(1.5, 2.5));
        let message = ClientMsg::Dev {
            you: EntityId(5),
            command: move_to,
        };
        let bytes = encode(&message);
        assert_eq!(decode(&bytes), Ok(message));
        assert_eq!((encode(&ClientMsg::Ping(0))[0], bytes[0]), (9, 10));
        let last = |notice: Notice| encode(&notice)[0];
        let dev = Notice::Dev(DevReject::BagFull);
        assert_eq!((last(Notice::TooFast), last(dev)), (5, 6));
        let last = |refusal: Refusal| encode(&refusal)[0];
        assert_eq!((last(Refusal::Malformed), last(Refusal::NoDev)), (5, 6));

        // Nobody knows the next number. Of one with something in it, the rest would be missing.
        let unknown = DecodeError::from(postcard::Error::SerdeDeCustom);
        assert_eq!(decode::<ClientMsg>(&[11]).unwrap_err(), unknown);
        assert_eq!(decode::<Notice>(&[7]).unwrap_err(), unknown);
        assert_eq!(decode::<Refusal>(&[7]).unwrap_err(), unknown);
    }

    #[test]
    fn a_feed_tells_of_things_once() {
        let ServerMsg::Content(bundle) = bundle(uvec2(2, 3), 6, 6) else {
            unreachable!();
        };
        let map = bundle.maps["town"].clone();
        let mut world = World::new(WorldKind::Town, map.into(), bundle.content.into(), 1);
        let me = EntityId(5);
        world.join(me, character()).unwrap();
        let (mut feed, _) = Feed::start(&world, me, "town").unwrap();
        let mut told = |world: &World| (feed.snapshot(world).unwrap().gear, feed.loot(world));
        // What it wears on entering is in `Enter`.
        assert_eq!(told(&world), (None, None));
        world
            .inventory(me, InvAction::Unequip(Slot::Weapon))
            .unwrap();
        assert_eq!(told(&world), (Some([None, None, None, None]), None));
        assert_eq!(told(&world), (None, None));
        // Of the backpack it tells nothing, but of what lies on the floor.
        let musket = musket().unwrap().uid;
        world.inventory(me, InvAction::Drop(musket)).unwrap();
        let bags = world.bags_for(me);
        assert_eq!(bags.len(), 1);
        assert_eq!(told(&world), (None, Some(ServerMsg::Loot(bags))));
        assert_eq!(told(&world), (None, None));
    }

    /// Every one of them is seen for a few seconds in the middle of a fight.
    #[test]
    fn refusals_of_things_are_short_and_differ() {
        let texts = [
            Notice::Inv(InvReject::BagFull),
            Notice::Inv(InvReject::StatAtCap),
            Notice::Inv(InvReject::WrongSlot),
            Notice::Inv(InvReject::Nothing),
            Notice::Inv(InvReject::TooFar),
            Notice::Inv(InvReject::WrongPlace),
            Notice::TooFast,
            Notice::Dev(DevReject::Unknown),
            Notice::Dev(DevReject::NoBoss),
            Notice::Dev(DevReject::BagFull),
            Notice::Dev(DevReject::Blocked),
            Notice::Dev(DevReject::Leaving),
        ]
        .map(Notice::text);
        for (i, text) in texts.iter().enumerate() {
            assert!(text.chars().count() <= 60, "{text}");
            assert!(!texts[..i].contains(text), "{text}");
        }
        assert!(texts[1].ends_with("можно выбросить на пол"), "{}", texts[1]);
    }

    /// The list of the keys and the hints call it that. «Портал» was a second name for the same thing.
    #[test]
    fn what_is_said_of_a_door_calls_it_a_door() {
        for notice in [Notice::PortalTooFar, Notice::NoPortal] {
            assert!(notice.text().contains("дверц"), "{}", notice.text());
        }
    }

    #[test]
    fn profile_names_are_letters_digits_and_dashes() {
        for name in ["a", "Владелец-1_a", &"я".repeat(32)] {
            assert!(is_profile_name(name), "{name}");
        }
        for name in ["", " ", "a b", "../a", "a\n", "a\0", &"я".repeat(33)] {
            assert!(!is_profile_name(name), "{name:?}");
        }
    }

    #[test]
    fn too_many_frames_are_refused() {
        let most = inputs(MAX_FRAMES);
        assert_eq!(decode(&encode(&most)), Ok(most));
        let more = decode::<ClientMsg>(&encode(&inputs(MAX_FRAMES + 1)));
        assert!(matches!(more, Err(DecodeError::Malformed(_))));
    }

    /// An item can take a single byte of a message, and many more in memory.
    #[test]
    fn a_list_is_not_read_beyond_the_most_that_it_may_have() {
        fn check<T: DeserializeOwned + Debug>(message: impl Fn(usize) -> Vec<u8>, most: usize) {
            // Its list says that it has 100 items, but the message ends after `there` of them.
            let error = |there: usize| match decode::<T>(&message(100)[..message(there).len()]) {
                Err(DecodeError::Malformed(error)) => error,
                other => panic!("{other:?}"),
            };
            assert_eq!(error(most), postcard::Error::DeserializeUnexpectedEnd);
            assert_eq!(error(most + 1), postcard::Error::SerdeDeCustom);
        }
        let content = |pages| {
            let ServerMsg::Content(mut bundle) = bundle(uvec2(2, 3), 6, 6) else {
                unreachable!();
            };
            bundle.pages = pages;
            // They come after the pages. What is left of them is a byte for each.
            bundle.sprites.clear();
            bundle.maps.clear();
            bundle.grounds.clear();
            let mut bytes = encode(&ServerMsg::Content(bundle));
            bytes.truncate(bytes.len() - 3);
            bytes
        };
        let page = |strips| Page {
            map: None,
            strips: vec![Vec::new(); strips],
        };
        check::<ServerMsg>(|pages| content(vec![page(0); pages]), MAX_PAGES);
        check::<ServerMsg>(|strips| content(vec![page(strips)]), MAX_STRIPS);
        check::<ClientMsg>(|frames| encode(&inputs(frames)), MAX_FRAMES);
        // The grounds are the last thing of all.
        let grounds = |count| {
            let ServerMsg::Content(mut bundle) = bundle(uvec2(2, 3), 6, 6) else {
                unreachable!();
            };
            bundle.grounds = (0..count).map(|i| (format!("{i:03}"), ground(0))).collect();
            encode(&ServerMsg::Content(bundle))
        };
        check::<ServerMsg>(grounds, MAX_GROUNDS);
    }

    fn ground(bytes: usize) -> Ground {
        Ground {
            per_tile: 8,
            picture: vec![0; bytes],
        }
    }

    #[test]
    fn content_with_a_ground_of_too_many_bytes_is_refused() {
        let accepts = |bytes| {
            let ServerMsg::Content(mut bundle) = bundle(uvec2(2, 3), 6, 6) else {
                unreachable!();
            };
            bundle.grounds.insert("town".to_owned(), ground(bytes));
            decode::<ServerMsg>(&encode(&ServerMsg::Content(bundle))).is_ok()
        };
        assert!(accepts(MAX_GROUND_BYTES));
        assert!(!accepts(MAX_GROUND_BYTES + 1));
    }

    #[test]
    fn anything_but_a_whole_message_is_an_error() {
        let bytes = encode(&ClientMsg::Hello {
            version: PROTOCOL_VERSION,
            profile: "owner".to_owned(),
        });
        for cut in 0..bytes.len() {
            assert!(decode::<ClientMsg>(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        let longer = [&bytes[..], &[0]].concat();
        assert_eq!(
            decode::<ClientMsg>(&longer),
            Err(DecodeError::TrailingBytes)
        );
        assert!(decode::<ClientMsg>(&[200, 1, 2, 3]).is_err());
    }

    #[test]
    fn content_with_a_map_of_the_wrong_shape_is_refused() {
        for (size, floor, solid) in [
            (uvec2(2, 3), 6, 5),
            (uvec2(2, 3), 7, 6),
            (uvec2(0, 3), 0, 0),
            (uvec2(2, 0), 0, 0),
            // 2^32 tiles, which is 0 in 32 bits.
            (uvec2(1 << 16, 1 << 16), 0, 0),
        ] {
            let bytes = encode(&bundle(size, floor, solid));
            assert!(
                decode::<ServerMsg>(&bytes).is_err(),
                "{size}, {floor} floor tiles, {solid} solid flags"
            );
        }
    }

    #[test]
    fn content_with_sprites_that_cannot_be_drawn_is_refused() {
        let accepts = |change: fn(&mut Bundle)| {
            let ServerMsg::Content(mut bundle) = bundle(uvec2(2, 3), 6, 6) else {
                unreachable!();
            };
            change(&mut bundle);
            decode::<ServerMsg>(&encode(&ServerMsg::Content(bundle))).is_ok()
        };
        fn wood(bundle: &mut Bundle) -> &mut Sprite {
            bundle.sprites.get_mut("wood").unwrap()
        }
        let sound: [fn(&mut Bundle); 5] = [
            |_| {},
            |b| b.pages.resize(MAX_PAGES, single(webp(1, 1))),
            |b| wood(b).density = 1,
            |b| wood(b).density = 2,
            |b| wood(b).density = 4,
        ];
        for (i, change) in sound.into_iter().enumerate() {
            assert!(accepts(change), "change {i}");
        }
        let unsound: [fn(&mut Bundle); 11] = [
            |b| b.pages.resize(MAX_PAGES + 1, single(webp(1, 1))),
            |b| wood(b).density = 0,
            |b| wood(b).density = 3,
            |b| wood(b).density = 16,
            |b| wood(b).page = 2,
            |b| wood(b).rect = [9, 8, 24, 48],
            |b| wood(b).rect = [8, 9, 24, 48],
            // More than 16 bits together.
            |b| wood(b).rect = [u16::MAX, 0, 1, 1],
            |b| b.pages[0].strips[0].clear(),
            |b| b.pages[0].strips[0].truncate(23),
            |b| b.pages[1].strips[0][1] = b'J',
        ];
        for (i, change) in unsound.into_iter().enumerate() {
            assert!(!accepts(change), "change {i}");
        }
    }

    /// Whether a client takes the map of `bundle` after `change`.
    fn takes_map(change: impl FnOnce(&mut Map)) -> bool {
        takes_map_of(uvec2(2, 3), change)
    }

    fn takes_map_of(size: UVec2, change: impl FnOnce(&mut Map)) -> bool {
        let tiles = size.element_product() as usize;
        let ServerMsg::Content(mut bundle) = bundle(size, tiles, tiles) else {
            unreachable!();
        };
        change(bundle.maps.get_mut("town").unwrap());
        decode::<ServerMsg>(&encode(&ServerMsg::Content(bundle))).is_ok()
    }

    #[test]
    fn a_map_with_a_tile_beyond_its_names_is_not_taken() {
        // The last name there is, and the first that there is not.
        assert!(takes_map(|map| map.tiles[5] = 1));
        assert!(!takes_map(|map| map.tiles[5] = map.names.len() as u16));
    }

    #[test]
    fn a_map_without_the_empty_name_is_not_taken() {
        assert!(takes_map(|_| {}));
        assert!(!takes_map(|map| map.names[0] = "wood".to_owned()));
        assert!(!takes_map(|map| map.names.clear()));
    }

    /// `sim` and the renderer look for the block of a tile and for the tiles of a block.
    #[test]
    fn a_map_with_unsound_blocks_is_not_taken() {
        // 10×5 tiles with a box of 2×2 at (1, 1) and a trunk of 6×3 at (4, 2), up to two edges.
        let takes = |change: fn(&mut Map)| {
            takes_map_of(uvec2(10, 5), |map| {
                map.put_block(uvec2(1, 1), uvec2(2, 2), "box").unwrap();
                map.put_block(uvec2(4, 2), uvec2(6, 3), "trunk").unwrap();
                change(map);
            })
        };
        /// Makes tiles look as if there was a block on them.
        fn cover(map: &mut Map, tiles: impl IntoIterator<Item = usize>) {
            for i in tiles {
                map.tiles[i] = BLOCK;
                map.solid[i] = true;
            }
        }
        fn block(corner: UVec2, size: UVec2) -> Block {
            Block {
                corner,
                size,
                name: 1,
            }
        }
        let sound: [fn(&mut Map); 3] = [
            |_| {},
            |map| map.put_block(uvec2(0, 0), uvec2(8, 1), "book").unwrap(),
            // The last name there is.
            |map| map.blocks[0].name = 3,
        ];
        for (i, change) in sound.into_iter().enumerate() {
            assert!(takes(change), "change {i}");
        }
        let unsound: [fn(&mut Map); 20] = [
            // The first name that there is not, and the one of no picture.
            |map| map.blocks[0].name = 4,
            |map| map.blocks[0].name = BLOCK,
            |map| map.blocks[0].name = 0,
            // Beyond the right edge and the lower one, and too far for a sum.
            |map| map.blocks[1].corner.x = 5,
            |map| map.blocks[1].corner.y = 3,
            |map| map.blocks[1].corner = UVec2::MAX,
            |map| map.blocks[1].size.y = 4,
            // Too small, and too large with all of its tiles there.
            |map| map.blocks[0].size.x = 0,
            |map| map.blocks[0].size = UVec2::ZERO,
            |map| {
                cover(map, 0..9);
                map.blocks.insert(0, block(uvec2(0, 0), uvec2(9, 1)));
            },
            // Not in their order.
            |map| map.blocks.reverse(),
            // A tile without its block, and one of a block that does not say so or lets through.
            |map| cover(map, [0]),
            |map| map.blocks.truncate(1),
            |map| map.tiles[11] = 1,
            |map| map.solid[11] = false,
            |map| map.blocks[0].size.x = 3,
            // Two on one tile. The second time, as many tiles are covered as there should be.
            |map| map.blocks.push(map.blocks[1]),
            |map| {
                cover(map, [23]);
                map.blocks.insert(1, block(uvec2(2, 2), uvec2(2, 1)));
            },
            |map| {
                cover(map, [23, 0]);
                map.blocks.insert(1, block(uvec2(2, 2), uvec2(2, 1)));
            },
            // Near the number of a block, but it is none.
            |map| map.tiles[0] = BLOCK - 1,
        ];
        for (i, change) in unsound.into_iter().enumerate() {
            assert!(!takes(change), "change {i}");
        }
    }

    /// The renderer looks only at a part of each list, and that part has to be the right one.
    #[test]
    fn a_map_whose_pictures_are_not_in_their_order_is_not_taken() {
        let lists: [fn(&mut Map) -> &mut Vec<Picture>; 2] = [|m| &mut m.decals, |m| &mut m.props];
        for (i, list) in lists.into_iter().enumerate() {
            let takes = |change: fn(&mut Vec<Picture>)| {
                takes_map(|map| {
                    // Two in a row, one below them, and one in the very same place as that.
                    let places = [(0.5, 2.5), (1.5, 0.5), (0.5, 2.5), (0.5, 0.5)];
                    *list(map) = Picture::sorted(places.map(|(x, y)| (vec2(x, y), "wood")));
                    change(list(map));
                })
            };
            let sound: [fn(&mut Vec<Picture>); 4] = [
                |_| {},
                Vec::clear,
                // What covers what is of no matter here, and neither is how large the numbers are.
                |pictures| pictures[0].order = u32::MAX,
                |pictures| pictures.swap(2, 3),
            ];
            for (j, change) in sound.into_iter().enumerate() {
                assert!(takes(change), "list {i}, change {j}");
            }
            let unsound: [fn(&mut Vec<Picture>); 7] = [
                |pictures| pictures.swap(0, 1),
                |pictures| pictures.swap(1, 2),
                |pictures| pictures.reverse(),
                |pictures| pictures[3].pos.y = -1.0,
                // In their order, but at no place.
                |pictures| pictures[0].pos.y = -f32::NAN,
                |pictures| pictures[3].pos.y = f32::INFINITY,
                |pictures| pictures[3].pos.x = f32::NAN,
            ];
            for (j, change) in unsound.into_iter().enumerate() {
                assert!(!takes(change), "list {i}, change {j}");
            }
        }
    }

    /// Whoever is on a map has only the common pages and those of this map.
    #[test]
    fn a_map_without_its_pictures_is_refused() {
        // The map is `town`, with `wood` on page 1. The other one is just like it.
        let accepts = |place: Option<&str>, change: fn(&mut Bundle)| {
            let ServerMsg::Content(mut bundle) = bundle(uvec2(2, 3), 6, 6) else {
                unreachable!();
            };
            let mut attic = bundle.maps["town"].clone();
            attic.names[1] = "stone".to_owned();
            bundle.maps.insert("attic".to_owned(), attic);
            bundle.pages[1].map = place.map(str::to_owned);
            change(&mut bundle);
            decode::<ServerMsg>(&encode(&ServerMsg::Content(bundle))).is_ok()
        };
        assert!(accepts(None, |_| {}));
        assert!(accepts(Some("town"), |_| {}));
        // There is no such map.
        assert!(!accepts(Some("cellar"), |_| {}));
        assert!(!accepts(Some(""), |_| {}));
        // The town needs it, too.
        assert!(!accepts(Some("attic"), |_| {}));
        assert!(!accepts(Some("town"), |b| {
            let attic = b.maps.get_mut("attic").unwrap();
            attic.names.push("wood".to_owned());
            attic.tiles[5] = 2;
        }));
        // The top of a wall, a decal, a prop and the backdrop.
        let others: [fn(&mut Bundle); 4] = [
            |b| {
                let wood = b.sprites["wood"];
                b.sprites.insert("stone.top".to_owned(), wood);
                b.maps.get_mut("attic").unwrap().solid[2] = true;
            },
            |b| {
                let attic = b.maps.get_mut("attic").unwrap();
                attic.decals = Picture::sorted([(vec2(1.0, 1.0), "wood")]);
            },
            |b| {
                let attic = b.maps.get_mut("attic").unwrap();
                attic.props = Picture::sorted([(vec2(1.0, 1.0), "wood")]);
            },
            |b| b.maps.get_mut("attic").unwrap().backdrop = Some("wood".to_owned()),
        ];
        for (i, change) in others.into_iter().enumerate() {
            assert!(accepts(None, change), "change {i}");
            assert!(!accepts(Some("town"), change), "change {i}");
        }
    }

    /// Whether a message with these pages, besides those of `bundle`, is accepted.
    fn accepts(pages: impl IntoIterator<Item = Page>) -> bool {
        let ServerMsg::Content(mut bundle) = bundle(uvec2(2, 3), 6, 6) else {
            unreachable!();
        };
        bundle.pages.extend(pages);
        decode::<ServerMsg>(&encode(&ServerMsg::Content(bundle))).is_ok()
    }

    /// They are put one below the other, in the texture of their page and for the icons.
    #[test]
    fn strips_that_make_up_no_page_are_refused() {
        let accepts = |sizes: &[(u32, u32)]| {
            let strips = sizes.iter().map(|&(width, height)| webp(width, height));
            accepts([Page {
                map: None,
                strips: strips.collect(),
            }])
        };
        for sound in [
            &[(40, 1)][..],
            &[(40, 256)],
            &[(40, 256), (40, 1)],
            &[(40, 256), (40, 256)],
            &[(40, 256), (40, 256), (40, 100)],
        ] {
            assert!(accepts(sound), "{sound:?}");
        }
        for unsound in [
            &[][..],
            // Nobody has to unpack more than that at once.
            &[(40, 257)],
            &[(40, 256), (40, 257)],
            // Of another width.
            &[(40, 256), (39, 256), (40, 100)],
            &[(40, 256), (40, 256), (41, 100)],
            // Short, but not the last.
            &[(40, 255), (40, 256)],
            &[(40, 256), (40, 100), (40, 100)],
        ] {
            assert!(!accepts(unsound), "{unsound:?}");
        }
    }

    /// The header of a strip says how much memory it takes, and that is not in the message.
    #[test]
    fn a_small_message_cannot_ask_for_gigabytes() {
        let largest = |strip: fn(u32, u32) -> Vec<u8>| page(strip, 4096, 4096);
        assert!(accepts([largest(webp)]));
        assert!(accepts(vec![largest(webp); 3]));
        assert!(!accepts(vec![largest(webp); 4]));
        assert!(!accepts([page(webp, 4097, 1)]));
        assert!(!accepts([page(webp, 1, 4097)]));
        assert!(!accepts(vec![page(webp, 16384, 16384); 2]));

        // Those that lose a little of their colours tell it in another way.
        let clear = |width, height| with_alpha((width, height), lossy(width, height));
        assert!(accepts([largest(lossy)]));
        assert!(accepts(vec![largest(clear); 3]));
        assert!(!accepts(vec![largest(clear); 4]));
        assert!(!accepts([page(lossy, 4097, 1)]));
        assert!(!accepts([page(clear, 1, 4097)]));
        assert!(!accepts([single(lossy(0, 8))]));
        assert!(!accepts([single(lossy(8, 0))]));
        // Whoever believes one of the two sizes is surprised by the other.
        assert!(!accepts([single(with_alpha((8, 8), lossy(16, 16)))]));
        assert!(!accepts([single(with_alpha((16, 16), lossy(8, 8)))]));
        let nothing = with_alpha((8, 8), b"RIFF\0\0\0\0WEBP".to_vec());
        assert!(!accepts([single(nothing)]));
        // Regression guard: the decoder believes the first such header, and the last one counted.
        let small = clear(8, 8);
        assert!(accepts([single(small.clone())]));
        assert!(!accepts([single(with_alpha((16, 16), small.clone()))]));
        assert!(!accepts([single(with_alpha((8, 8), small.clone()))]));
        // It is the first of all or none.
        let late = [&small[..12], b"ALPH\0\0\0\0", &small[12..]].concat();
        assert!(!accepts([single(late)]));
    }

    /// The same as `webp` for a file without alpha that is not exact.
    fn lossy(width: u32, height: u32) -> Vec<u8> {
        let size = [width, height].map(|side| (side as u16).to_le_bytes());
        let start = b"RIFF\0\0\0\0WEBPVP8 \0\0\0\0\0\0\0\x9d\x01\x2a";
        [start, size.as_flattened()].concat()
    }

    /// `file` behind the header that alpha needs, and behind five bytes of alpha.
    fn with_alpha(size: (u32, u32), file: Vec<u8>) -> Vec<u8> {
        let [w, h] = [size.0, size.1].map(|side| (side - 1).to_le_bytes());
        let head = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x10\0\0\0";
        let alpha = b"ALPH\x05\0\0\0alpha\0";
        [&head[..], &w[..3], &h[..3], alpha, &file[12..]].concat()
    }
}
