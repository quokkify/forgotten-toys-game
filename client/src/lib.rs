//! Everything between the socket and the picture: turns the messages of the server and the intents
//! of the player into a `ViewState`. No graphics, and no clock: `now` is always passed in, in
//! seconds from any moment.

mod camera;
mod clock;
#[cfg(feature = "dev")]
mod dev;
mod driver;
mod fired;
mod numbers;
mod others;
mod ping;
mod predict;
mod socket;
mod stay;
mod view;

use std::collections::BTreeSet;
use std::mem;
use std::sync::Arc;

use glam::Vec2;
use protocol::{
    ClientMsg, DecodeError, Held, MAX_SERVER_MESSAGE, Notice, PROTOCOL_VERSION, PackError,
    PackHash, PackInfo, PackPart, PackParts, PartError, Refusal, ServerMsg, decode,
};
use sim::character::{Character, CharacterSummary};
use sim::defs::Bundle;
use sim::inventory::InvAction;
use sim::map::Map;
use sim::player::{Hit, PlayerShot};
#[cfg(feature = "dev")]
use sim::world::{DevCommand, Switches};
use sim::{EntityId, Tick};

pub use camera::{Camera, ENEMY_FOOT, HALF, PANEL_WIDTH, Sight, TILE, in_sight};
pub use driver::Driver;
pub use numbers::BLOW;
pub use socket::{FakeLag, LagQueue, Socket, SocketEvent, connect};
pub use view::{
    BulletView, EnemyView, MeView, NumberView, OtherView, Screen, ViewState, nearest_bag,
};

use ping::Pings;
use stay::{Entry, News, Stay};

/// How many seconds a notice is shown.
const NOTICE_TIME: f64 = 5.0;
/// The same for the news of a new level.
const LEVEL_UP_TIME: f64 = 3.0;
/// For how many seconds the player can do nothing but wait for an answer.
const LONGEST_WAIT: f64 = 5.0;
/// The average way there and back, in seconds, from which on the link is bad.
const BAD_TRIP: f64 = 0.15;

/// What the player wants to do right now. The angles are those of the world, in radians.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Intent {
    pub mv: Option<f32>,
    pub aim: f32,
    /// `SHOOT`, `ABILITY` and `HEAL` of `sim::player`.
    pub buttons: u8,
}

impl Intent {
    pub const NOTHING: Self = Self {
        mv: None,
        aim: 0.0,
        buttons: 0,
    };
}

/// How the connection stands.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Link {
    /// There has been none yet, or this side has ended it.
    Awaited,
    Open,
    /// The server has ended it, or cannot be reached.
    Lost,
    /// The server is of another version. Trying again would not make them match.
    WrongVersion,
}

impl Link {
    /// What the player sees until there are characters to choose from.
    fn screen(self) -> Screen {
        match self {
            Self::Awaited | Self::Open => Screen::Connecting,
            Self::Lost => Screen::ServerDown,
            Self::WrongVersion => Screen::WrongVersion,
        }
    }
}

/// Newer content on its way to the client, pack by pack.
#[derive(Default)]
struct Download {
    /// What is there of the last list. `None` once that is all of it.
    held: Option<Held>,
    /// Of the next pack.
    parts: PackParts,
    /// The pack that has to come next, `None` while nothing is missing.
    wanted: Option<PackHash>,
    /// Every pack that this connection has wanted. One of an older list may come after a new one.
    asked: BTreeSet<PackHash>,
    /// What the next frame has to send.
    messages: Vec<ClientMsg>,
}

impl Download {
    fn begin(&mut self, list: Vec<PackInfo>) -> Result<(), PackError> {
        self.held = Some(Held::new(list)?);
        // Not sent yet, so it is about an older list. Nor may a `Have` go out for a pack that is on both:
        // it is not held any more.
        self.messages.clear();
        self.want_next();
        Ok(())
    }

    /// Returns the content with the last part of the last pack.
    fn add(&mut self, part: PackPart) -> Result<Option<Bundle>, DecodeError> {
        if !self.asked.contains(&part.pack) {
            return Err(PartError::OtherPack.into());
        }
        let Some((hash, packed)) = self.parts.add(part)? else {
            return Ok(None);
        };
        // One of an older list is of no use any more.
        let Some(held) = self.held.as_mut().filter(|_| self.wanted == Some(hash)) else {
            return Ok(None);
        };
        held.add(&packed)?;
        self.messages.push(ClientMsg::Have(hash));
        Ok(self.want_next())
    }

    /// Asks for the first pack that is not there. If all of them are, they make up the content.
    fn want_next(&mut self) -> Option<Bundle> {
        let held = self.held.as_ref()?;
        let missing = held.list().iter().find(|info| !held.has(&info.kind));
        self.wanted = missing.map(|info| info.hash);
        let Some(hash) = self.wanted else {
            return self.held.take()?.bundle();
        };
        self.asked.insert(hash);
        self.messages.push(ClientMsg::Want(hash));
        None
    }
}

pub struct Client {
    profile: String,
    link: Link,
    /// The last content that is complete, perhaps from an earlier connection.
    bundle: Option<Arc<Bundle>>,
    download: Download,
    /// Whether this connection has brought its content. Before that, nobody can play.
    up_to_date: bool,
    /// The characters, if they have come before that.
    early_list: Option<Vec<CharacterSummary>>,
    pings: Pings,
    stay: Option<Stay>,
    news: News,
    /// The next frame will tell that the character is dead.
    died: bool,
    /// When the player has asked for a character or for the list of them. `None` once the server has
    /// answered, however late.
    asked_at: Option<f64>,
    notice_until: f64,
    view: ViewState,
    #[cfg(feature = "dev")]
    wishes: dev::Wishes,
}

impl Client {
    pub fn new(profile: String) -> Self {
        Self {
            profile,
            link: Link::Awaited,
            bundle: None,
            download: Download::default(),
            up_to_date: false,
            early_list: None,
            pings: Pings::default(),
            stay: None,
            news: News::default(),
            died: false,
            asked_at: None,
            notice_until: 0.0,
            view: ViewState::default(),
            #[cfg(feature = "dev")]
            wishes: dev::Wishes::default(),
        }
    }

    /// A connection is there. Returns what has to be sent first.
    pub fn on_open(&mut self) -> Vec<ClientMsg> {
        self.link = Link::Open;
        self.download = Download::default();
        self.up_to_date = false;
        self.early_list = None;
        self.pings = Pings::default();
        #[cfg(feature = "dev")]
        self.wishes.on_open();
        self.turn_to(self.link.screen());
        vec![ClientMsg::Hello {
            version: PROTOCOL_VERSION,
            profile: self.profile.clone(),
        }]
    }

    pub fn on_close(&mut self) {
        self.end(Link::Lost);
    }

    /// The connection has ended because this side wanted it to.
    fn on_leave(&mut self) {
        self.end(Link::Awaited);
    }

    fn end(&mut self, link: Link) {
        // An attempt to connect that fails ends nothing: the player goes on reading why the last
        // connection is over.
        if self.link == Link::Open {
            // Everything else was about what is over now.
            let lasts = [
                Notice::SaveFailed.text(),
                #[cfg(feature = "dev")]
                Refusal::NoDev.text(),
            ];
            let notice = &mut self.view.notice;
            notice.take_if(|notice| !lasts.contains(&notice.as_str()));
        }
        if !self.has_given_up() {
            self.link = link;
        }
        self.stay = None;
        self.turn_to(self.link.screen());
    }

    /// Whether there is no use in trying again.
    fn has_given_up(&self) -> bool {
        self.link == Link::WrongVersion
    }

    /// The player wants `message` sent. `false` if it must not be: there is no connection, or the
    /// answer to the last request is still on its way.
    pub fn on_ask(&mut self, now: f64, message: &ClientMsg) -> bool {
        if self.link != Link::Open {
            if *message == ClientMsg::ToMenu {
                self.view.screen = self.link.screen();
            }
            return false;
        }
        #[cfg(feature = "dev")]
        self.wishes.take_note(message);
        match message {
            ClientMsg::Create { .. } | ClientMsg::Play { .. } | ClientMsg::ToMenu => {
                let goes = !self.is_waiting(now);
                if goes {
                    self.asked_at = Some(now);
                }
                goes
            }
            _ => true,
        }
    }

    fn is_waiting(&self, now: f64) -> bool {
        self.asked_at.is_some_and(|at| now - at < LONGEST_WAIT)
    }

    /// Shows what the server or the connection has brought. Only the player can put away the report
    /// of a death.
    fn turn_to(&mut self, screen: Screen) {
        let asked = self.asked_at.take().is_some();
        if asked || !matches!(self.view.screen, Screen::Dead(_)) {
            self.view.screen = screen;
        }
    }

    pub fn on_message(&mut self, now: f64, bytes: &[u8]) -> Result<(), DecodeError> {
        // In memory, it could take many times its size.
        if bytes.len() > MAX_SERVER_MESSAGE {
            return Err(DecodeError::TooLarge(bytes.len()));
        }
        match decode(bytes)? {
            ServerMsg::Welcome { characters } => {
                if self.stay.take().is_some() {
                    self.view.notice = None;
                }
                if self.up_to_date {
                    self.turn_to(Screen::Characters(characters));
                } else {
                    self.early_list = Some(characters);
                }
            }
            ServerMsg::Packs(list) => self.download.begin(list)?,
            ServerMsg::Part(part) => {
                if let Some(bundle) = self.download.add(part)? {
                    self.learn(bundle);
                }
            }
            // No server says it yet: whoever plays has every map.
            ServerMsg::Awaited { .. } => {}
            ServerMsg::Refused(Refusal::Version { .. }) => self.end(Link::WrongVersion),
            ServerMsg::Refused(refusal) => {
                #[cfg(feature = "dev")]
                let refusal = self.wishes.explain(refusal);
                self.asked_at = None;
                self.notify(now, refusal.text());
            }
            ServerMsg::Notice(notice) => self.notify(now, notice.text()),
            ServerMsg::Enter {
                world,
                map,
                tick,
                you,
                state,
                character,
                events,
                seen_event,
            } => {
                let entry = Entry {
                    world,
                    map,
                    tick,
                    you,
                    state,
                    character,
                    events,
                    seen_event,
                };
                self.stay = Some(Stay::new(now, entry, self.pings.middle()));
                #[cfg(feature = "dev")]
                self.wishes.on_enter();
                self.view.notice = None;
                self.turn_to(Screen::World);
                self.show(now, &Intent::NOTHING);
            }
            ServerMsg::Snapshot(snapshot) => {
                if let (Some(stay), Some(bundle)) = (&mut self.stay, &self.bundle) {
                    let level = stay.hear(now, snapshot, self.pings.middle(), bundle);
                    // News may be about something that is still on its way. Once it is there, the
                    // player is where the old rules have put it until the next snapshot.
                    if self.download.wanted.is_none() {
                        stay.confirm_events();
                    }
                    if let Some(level) = level {
                        let text = format!("Новый уровень: {level}");
                        self.notify_for(now, &text, LEVEL_UP_TIME);
                    }
                }
            }
            ServerMsg::Loot(loot) => {
                if let Some(stay) = &mut self.stay {
                    stay.hear_loot(loot);
                }
            }
            ServerMsg::Character(character) => {
                if let Some(stay) = &mut self.stay {
                    stay.hear_character(character);
                }
            }
            ServerMsg::Died(report) => {
                self.stay = None;
                self.view.notice = None;
                self.turn_to(Screen::Dead(report));
                self.died = true;
            }
            ServerMsg::Pong(number) => self.pings.hear(now, number),
        }
        Ok(())
    }

    fn learn(&mut self, bundle: Bundle) {
        self.bundle = Some(Arc::new(bundle));
        self.up_to_date = true;
        if let Some(characters) = self.early_list.take() {
            self.turn_to(Screen::Characters(characters));
        }
    }

    /// Makes up for the time since the last call and shows the world as it is now. Returns what has
    /// to be sent.
    pub fn frame(&mut self, now: f64, intent: &Intent) -> Vec<ClientMsg> {
        self.news.clear();
        self.news.died = mem::take(&mut self.died);
        let mut messages = Vec::new();
        if self.link == Link::Open {
            messages.append(&mut self.download.messages);
            messages.extend(self.pings.due(now).map(ClientMsg::Ping));
        }
        if let (Some(stay), Some(bundle)) = (&mut self.stay, &self.bundle) {
            #[cfg(feature = "dev")]
            {
                messages.extend(self.wishes.renew(stay.you()));
                stay.set_safe(self.wishes.switches.safe);
            }
            let frames = stay.frame(now, intent, bundle, &mut self.news);
            if !frames.is_empty() {
                let you = stay.you();
                messages.push(ClientMsg::Inputs { you, frames });
            }
        }
        self.show(now, intent);
        messages
    }

    fn show(&mut self, now: f64, intent: &Intent) {
        if let (Some(stay), Some(bundle)) = (&self.stay, &self.bundle) {
            stay.show(now, intent, bundle, &mut self.view);
        }
        self.view.waiting = self.is_waiting(now);
        let trip = self.pings.average();
        let silent = self.stay.as_ref().is_some_and(|stay| stay.is_silent(now));
        self.view.rtt_ms = (trip * 1000.0) as f32;
        self.view.bad_link = trip > BAD_TRIP || silent;
        if now >= self.notice_until {
            self.view.notice = None;
        }
    }

    fn notify(&mut self, now: f64, text: &str) {
        self.notify_for(now, text, NOTICE_TIME);
    }

    /// For `seconds` from now, in the place of what was said before.
    fn notify_for(&mut self, now: f64, text: &str, seconds: f64) {
        self.view.notice = Some(text.to_owned());
        self.notice_until = now + seconds;
    }

    pub fn view(&self) -> &ViewState {
        &self.view
    }

    pub fn bundle(&self) -> Option<&Arc<Bundle>> {
        self.bundle.as_ref()
    }

    /// Where the player is. Only on `Screen::World`.
    pub fn map(&self) -> Option<&Map> {
        self.stay.as_ref()?.map(self.bundle.as_ref()?)
    }

    /// The name of that map, a key of `Bundle::maps`.
    pub fn map_name(&self) -> Option<&str> {
        self.stay.as_ref().map(Stay::map_name)
    }

    /// Where the player is as the last snapshot has it, and after which of their ticks. `None` until
    /// there is one.
    pub fn confirmed(&self) -> Option<(Tick, Vec2)> {
        self.stay.as_ref()?.confirmed()
    }

    /// At the list of characters, the request of someone who plays without a menu: for the first
    /// one, or for a new one if there is none.
    pub fn way_in(&self) -> Option<ClientMsg> {
        let Screen::Characters(list) = &self.view.screen else {
            return None;
        };
        if let Some(character) = list.first() {
            return Some(ClientMsg::Play { id: character.id });
        }
        let classes = &self.bundle.as_ref()?.content.classes;
        let class = classes.keys().next()?.clone();
        Some(ClientMsg::Create { class })
    }

    /// The character as it is on disk, with everything it has. Only on `Screen::World`.
    pub fn character(&self) -> Option<&Character> {
        self.stay.as_ref().map(Stay::character)
    }

    /// What stands for the character in the world it is in now. After a portal and after an escape it
    /// is another one.
    pub fn you(&self) -> Option<EntityId> {
        self.stay.as_ref().map(Stay::you)
    }

    /// The request to do this with the things of the character that is in the world now.
    pub fn handle(&self, action: InvAction) -> Option<ClientMsg> {
        let you = self.you()?;
        Some(ClientMsg::Inv { you, action })
    }

    /// The request of the developer panel to do this in the world that the character is in now.
    #[cfg(feature = "dev")]
    pub fn develop(&self, command: DevCommand) -> Option<ClientMsg> {
        let you = self.you()?;
        Some(ClientMsg::Dev { you, command })
    }

    #[cfg(feature = "dev")]
    pub fn switches(&self) -> Switches {
        self.wishes.switches
    }

    /// What the last frame has predicted to hit the player, and on which tick. Every tick is
    /// predicted here once, before the server has said anything about it.
    pub fn hits(&self) -> &[(Tick, Hit)] {
        &self.news.hits
    }

    /// Whether something has hit the player in the last frame that was still alive then, as far as the
    /// client knows. What hits the dead is in `hits` all the same.
    pub fn hurt(&self) -> bool {
        self.news.hurt
    }

    /// Whether the server has told since the frame before the last one that the character is dead.
    pub fn died(&self) -> bool {
        self.news.died
    }

    /// What the player has fired in the last frame, every bullet of it. It is not told again when the
    /// server confirms or corrects it.
    pub fn shots(&self) -> &[PlayerShot] {
        &self.news.shots
    }

    /// How many times the player has hit an enemy, as the server has told since the frame before the
    /// last one.
    pub fn dealt(&self) -> usize {
        self.news.dealt
    }

    /// How many cups of tea the player has drunk in the last frame, as first predicted. Each is told once.
    /// One that only a correction by the server has made possible is not told.
    pub fn teas(&self) -> usize {
        self.news.teas
    }

    /// How many bags of loot have fallen for the player, as the server has told since the frame before the
    /// last one. What somebody has put down is not loot.
    pub fn bags(&self) -> usize {
        self.news.bags
    }

    /// How many attacks have begun in the last frame whose bullets fly as far as the player, wherever they
    /// are aimed. Each is told once. One that comes that near only shortly before its first shot is not
    /// told at all.
    pub fn warnings(&self) -> usize {
        self.news.warnings
    }
}
