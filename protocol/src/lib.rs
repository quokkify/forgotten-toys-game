//! The messages between the client and the server. Both sides are built from this crate, and
//! `PROTOCOL_VERSION` tells apart builds that would not understand each other.

pub mod bench;
mod packs;
mod parts;

use std::collections::BTreeMap;
use std::mem;

use glam::Vec2;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sim::character::{Character, CharacterId, CharacterSummary, Item};
use sim::defs::{ClassId, MAX_PAGE_PIXELS, MAX_PAGE_SIDE, Page, Sprite, at_most};
use sim::inventory::{InvAction, InvReject};
use sim::loot::Bag;
use sim::map::{BLOCK, Block, MAX_BLOCK_SIDE, Map, Picture};
use sim::player::{InputFrame, PlayerState};
use sim::world::{CombatEvent, World, WorldKind};
#[cfg(feature = "dev")]
use sim::world::{DevCommand, DevReject};
use sim::{EntityId, Tick};

pub use packs::{Held, MAX_PACKS, Pack, PackError, PackHash, PackInfo, PackKind, cut};
pub use parts::{MAX_CONTENT, MAX_PART, PackPart, PackParts, PartError};

pub const PROTOCOL_VERSION: u32 = 21;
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
    /// The client lacks this pack of the last list.
    Want(PackHash),
    /// The client has this pack, and nothing is wrong with it. The server stops sending what is left of
    /// that pack.
    Have(PackHash),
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
    /// What the content is made of now. Any other list does not count any more.
    Packs(#[serde(deserialize_with = "at_most::<MAX_PACKS, _, _>")] Vec<PackInfo>),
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
    /// Of a pack that the client wants. All of it would be too large for one message.
    Part(PackPart),
    /// The character is on its way to this map and the server waits for `Have` of its pack, of the
    /// numbers and of the common pages. That may be while the client shows the list of characters. Each
    /// new list that comes meanwhile is followed by another one of these, and it can also come twice for
    /// the same map and list.
    Awaited {
        map: String,
    },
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
    #[error("a part of the content does not fit: {0}")]
    Part(#[from] PartError),
    #[error("the content is not sound: {0}")]
    Pack(#[from] PackError),
}

impl DecodeError {
    /// For the player, who sees the connection end because of it.
    pub fn text(&self) -> &'static str {
        match self {
            Self::Part(_) | Self::Pack(_) => {
                "Картинки и правила игры пришли с ошибкой. Игра подключится и загрузит их заново"
            }
            Self::TooLarge(_) | Self::Malformed(_) | Self::TrailingBytes => {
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
    use std::iter;

    use glam::{UVec2, uvec2, vec2};
    use sim::arena::ArenaPhase;
    use sim::bullets::Emission;
    use sim::defs::{
        ArenaRules, AtticRules, Bundle, Content, EnemyDefId, ItemDefId, LevelRules, PatternId,
        PlayerRules, Rules, Slot, Sprite, Stats,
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

    /// Bytes that do not repeat, without an end.
    pub(crate) fn noise() -> impl Iterator<Item = u8> {
        let mut state = 0x9e37_79b9_u32;
        iter::repeat_with(move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 24) as u8
        })
    }

    pub(crate) fn bundle(size: UVec2, floor: usize, solid: usize) -> Bundle {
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
        Bundle {
            content,
            pages: vec![single(webp(64, 64)), single(webp(32, 56))],
            sprites: BTreeMap::from([("wood".to_owned(), sprite)]),
            maps: BTreeMap::from([("town".to_owned(), map)]),
            grounds: BTreeMap::new(),
        }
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
        let bundle = bundle(uvec2(2, 3), 6, 6);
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
        let packs = list(MAX_PACKS);
        let part = ServerMsg::Part(PackPart {
            pack: PackHash([7; 32]),
            total: 70_000,
            start: 65_536,
            bytes: vec![1, 2, 3],
        });
        let awaited = ServerMsg::Awaited {
            map: "attic".to_owned(),
        };
        for message in [
            enter, snapshot, loot, notice, grown, died, packs, part, awaited,
        ] {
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
        let want = ClientMsg::Want(PackHash([7; 32]));
        let have = ClientMsg::Have(PackHash([8; 32]));
        for message in [inputs(1), take, drop, put, take_to, want, have] {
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
        let have = ClientMsg::Have(PackHash([0; 32]));
        assert_eq!((encode(&have)[0], bytes[0]), (11, 12));
        let last = |notice: Notice| encode(&notice)[0];
        let dev = Notice::Dev(DevReject::BagFull);
        assert_eq!((last(Notice::TooFast), last(dev)), (5, 6));
        let last = |refusal: Refusal| encode(&refusal)[0];
        assert_eq!((last(Refusal::Malformed), last(Refusal::NoDev)), (5, 6));

        // Nobody knows the next number. Of one with something in it, the rest would be missing.
        let unknown = DecodeError::from(postcard::Error::SerdeDeCustom);
        assert_eq!(decode::<ClientMsg>(&[13]).unwrap_err(), unknown);
        assert_eq!(decode::<Notice>(&[7]).unwrap_err(), unknown);
        assert_eq!(decode::<Refusal>(&[7]).unwrap_err(), unknown);
    }

    #[test]
    fn a_feed_tells_of_things_once() {
        let bundle = bundle(uvec2(2, 3), 6, 6);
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

    /// The list of `count` packs, all of them alike.
    fn list(count: usize) -> ServerMsg {
        let info = PackInfo {
            kind: PackKind::Map("town".to_owned()),
            hash: PackHash([7; 32]),
            bytes: 70_000,
        };
        ServerMsg::Packs(vec![info; count])
    }

    #[test]
    fn a_list_of_packs_is_never_longer_than_allowed() {
        let most = list(MAX_PACKS);
        assert_eq!(decode(&encode(&most)), Ok(most));
        let more = decode::<ServerMsg>(&encode(&list(MAX_PACKS + 1)));
        assert!(matches!(more, Err(DecodeError::Malformed(_))), "{more:?}");
    }

    /// Checks that of a list of 100 items, which is the last thing in `message`, no more than `most`
    /// are read.
    pub(crate) fn reads_at_most<T: DeserializeOwned>(
        message: impl Fn(usize) -> Vec<u8>,
        most: usize,
    ) {
        // The list says that it has 100 items, but the message ends after `there` of them.
        let error = |there: usize| {
            let cut = decode::<T>(&message(100)[..message(there).len()]);
            match cut.err() {
                Some(DecodeError::Malformed(error)) => error,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(error(most), postcard::Error::DeserializeUnexpectedEnd);
        assert_eq!(error(most + 1), postcard::Error::SerdeDeCustom);
    }

    /// An item can take a single byte of a message, and many more in memory.
    #[test]
    fn a_list_is_not_read_beyond_the_most_that_it_may_have() {
        reads_at_most::<ServerMsg>(|packs| encode(&list(packs)), MAX_PACKS);
        reads_at_most::<ClientMsg>(|frames| encode(&inputs(frames)), MAX_FRAMES);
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
}
