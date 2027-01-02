# Content Packs Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A client downloads only the numbers, the common pages and the town before it can play, gets every other map later, and never downloads again what it already holds.

**Architecture:** The server cuts the `Bundle` into packs with a SHA-256 each (numbers, common pages, one per map) and sends their list. The client asks for the packs it lacks over the same WebSocket, confirms each one, and keeps them on a shelf of its own: the Cache API in a browser, a folder for the app and the bot. The server shows characters and lets a character into a world only after the packs for it are confirmed.

**Tech Stack:** Rust 1.101, `postcard`, `miniz_oxide`, `sha2` (new in `protocol`), `web-sys` Cache API and `wasm-bindgen-futures` (new in `client` for wasm), `directories` (new in `client` for native), axum/tokio on the server.

**Spec:** `docs/superpowers/specs/2027-01-02-content-packs-design.md`. Read it first, and `AGENTS.md`.

## Global Constraints

- `./check quick` is green before every commit. Test first, then code.
- Branch `feat/content-packs`, one pull request into `stage-1`, `gh pr merge --auto --merge` right after it is opened. No force-push. Conventional Commits, in English.
- The repository is public: no paths of a machine, no personal data, no names of other games.
- Texts for the player are Russian. No `unwrap()` on data from the network, files or the shelf.
- Numbers of balance stay in `data/`. In code only constants of the engine and the network.
- `sim` gets no network, disk, clock or `HashMap` iteration.
- Versions of libraries as in `Cargo.lock`; a new library's licence is read and added to `mac/about.toml`.
- `window.__toys` only with feature `e2e`, developer commands only with feature `dev`.
- Limits from the spec, verbatim: first entry (page + numbers + common pages + town) at most 10 000 000 bytes; every other pack at most 2 000 000 bytes; a pack and all packs of a list together at most `MAX_CONTENT`, packed and unpacked; parts of `MAX_PART` = 64 KiB; at most `MAX_GROUNDS + 2` packs in a list; a shelf keeps at most `MAX_CONTENT` bytes for one server.
- Comments in code are English and say why, in the style of the files around them.

## Review Focus

1. A pack taken from the shelf is damaged or belongs to other content: the client must drop it and ask the server, never play with it. Test in Task 5.
2. The connection breaks while a pack is half there: after the next `on_open` the half is forgotten and nothing of it reaches the shelf. Test in Task 5.
3. The list changes (content edited) while a pack of the old list is in flight: its remaining parts are an error only if the client never asked for that hash; a pack that is no longer listed is not put into the bundle. Tests in Tasks 3 and 5.
4. The player steps into a door while the pack of another map is coming in the background: the awaited pack goes first, the other one continues later from where it stopped, and the player is not hurt while waiting. Tests in Tasks 4 and 9.
5. The shelf cannot be used (private mode, no rights on the folder, full disk): the game plays as without it and logs one line. Test in Task 6; in Task 7 the same rule is written into `PageShelf` and checked by the reviewer, a browser in private mode is not part of `./e2e`.

---

## File Structure

| File | Responsibility |
|---|---|
| `protocol/src/packs.rs` (new) | What a pack is, how a `Bundle` is cut into packs, how packs are checked and put back |
| `protocol/src/parts.rs` | Parts of one pack on the wire, and putting them together with the hash checked |
| `protocol/src/lib.rs` | The new messages, `PROTOCOL_VERSION` |
| `sim/src/world.rs` | `WorldKind::map`: the one place that names the map of a world |
| `server/src/lib.rs` | `LiveContent` holds packs instead of one content |
| `server/src/session.rs` | The list, `Want`/`Have`, the gates, the order of downloads |
| `client/src/packs.rs` (new) | What the client holds and lacks of a list; no IO |
| `client/src/shelf/{mod,disk,page}.rs` (new) | Where packs stay between connections |
| `client/src/lib.rs`, `client/src/driver.rs`, `client/src/view.rs` | Messages, the loading screen, the shelf in the loop |
| `app/src/ui/…`, `app/src/e2e.rs`, `app/src/game.rs`, `app/src/web.rs`, `bot/src/main.rs` | The loading screen, the shelves of each program |
| `xtask/src/weight.rs`, `xtask/src/main.rs`, `size` | The two limits and the rows of `./size why` |

---

### Task 1: Packs – cutting content and putting it back

**Files:**
- Create: `protocol/src/packs.rs`
- Modify: `protocol/src/lib.rs` (`mod packs; pub use`), `protocol/Cargo.toml` (`sha2`, `default-features = false`), `mac/about.toml` if the licence is not there yet
- Test: unit tests in `protocol/src/packs.rs`

**Interfaces:**
- Produces:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PackHash(pub [u8; 32]);
impl PackHash { pub fn of(packed: &[u8]) -> Self; }   // SHA-256
impl fmt::Display for PackHash                         // 64 lowercase hex digits, for logs and file names

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PackKind { Numbers, Common, Map(String) }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackInfo { pub kind: PackKind, pub hash: PackHash, pub bytes: u32 }  // bytes: packed

pub const MAX_PACKS: usize = MAX_GROUNDS + 2;

/// A pack as it goes over the wire and lies on a shelf: `parts::pack` of its postcard bytes.
pub struct Pack { pub info: PackInfo, pub packed: Vec<u8> }

/// Numbers first, then Common, then the maps by name.
pub fn cut(bundle: &Bundle) -> Result<Vec<Pack>, PartError>;

/// What a client has of one list.
pub struct Held { /* private */ }
impl Held {
    /// Err if the list is longer than MAX_PACKS, names a kind twice, has no Numbers or no Common,
    /// or its bytes together are over MAX_CONTENT.
    pub fn new(list: Vec<PackInfo>) -> Result<Self, PackError>;
    pub fn list(&self) -> &[PackInfo];
    pub fn has(&self, kind: &PackKind) -> bool;
    /// `packed` must be a pack of the list: its hash and length are checked before it is unpacked,
    /// then its content against the numbers (see Step 3). Numbers must be added first.
    pub fn add(&mut self, packed: &[u8]) -> Result<PackKind, PackError>;
    /// The bundle with what is there. `None` before Numbers and Common. A map whose pack is missing
    /// is not in `maps` and `grounds`, and its pages have no strips.
    pub fn bundle(&self) -> Option<Bundle>;
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PackError { BadList, NotListed, WrongHash, TooEarly, Unpacked, Unsound(&'static str) }
```

- Consumes: `parts::pack`/`unpack` (make them `pub(crate)`), the checks of `sound_bundle` in `protocol/src/lib.rs`.

- [ ] **Step 1: Write the failing tests** in `protocol/src/packs.rs`, with `crate::tests::{bundle, single, webp}` as `parts.rs` uses them; give the test bundle a second map `"attic"` with one page `map: Some("attic")`:

```rust
#[test] fn the_packs_make_up_the_bundle_again()            // cut, add all in order, bundle() == original
#[test] fn without_a_map_its_pages_are_empty()             // add Numbers+Common+town: maps has no "attic", its page has no strips, sprites are all there
#[test] fn the_numbers_come_first()                        // add(Common) before Numbers == Err(TooEarly)
#[test] fn a_pack_that_is_not_listed_is_refused()          // Err(NotListed)
#[test] fn a_changed_pack_is_refused()                     // flip one byte: Err(WrongHash), and nothing is unpacked
#[test] fn a_new_page_of_one_map_changes_only_its_pack_and_the_numbers()
                                                           // add a page to "attic": hashes of Common and Map("town") stay
#[test] fn other_numbers_change_only_the_numbers()         // change content.classes: only the Numbers hash differs
#[test] fn a_list_must_be_short_and_whole()                // MAX_PACKS + 1 entries, a kind twice, no Common, sum over MAX_CONTENT: Err(BadList)
#[test] fn a_page_of_another_size_than_the_numbers_say_is_refused()   // Err(Unsound(_))
```

- [ ] **Step 2: Run** `cargo test -p protocol packs` – FAIL, the module is missing.

- [ ] **Step 3: Implement.** The pack bodies are private serde types:

```rust
struct Numbers { content: Content, sprites: BTreeMap<String, Sprite>, pages: Vec<Slot> }
struct Slot { size: [u32; 2], kind: PackKind /* Common or Map */, at: u8 /* position in that pack */ }
struct Common { pages: Vec<Page> }
struct MapPack { map: Map, ground: Option<Ground>, pages: Vec<Page> }
```

  The slots keep the order of `Bundle::pages`; a pack lists its pages in the order of their slots. Checks on `add`, with the texts of `sound_bundle`: Numbers – at most `MAX_PAGES` slots, sides within `MAX_PAGE_SIDE`, pixels together within `MAX_PAGE_PIXELS`, every sprite `is_sound` against the slot sizes, every slot points into a pack of the list; Common and Map – as many pages as slots, each `Page::size` equal to its slot, `has_all_tiles` and `has_sorted_pictures` for the map, a map only uses sprites of common pages or its own (`every_map_has_its_pages` on the assembled part). Move the shared checks out of `sound_bundle` into functions both can call; `sound_bundle` itself goes in Task 2.

- [ ] **Step 4: Run** `cargo test -p protocol` – PASS.
- [ ] **Step 5: Commit** `feat(protocol): the content is cut into packs that know their hash`.

---

### Task 2: Messages and parts of a pack

**Files:**
- Modify: `protocol/src/lib.rs`, `protocol/src/parts.rs`
- Modify (to compile only, behaviour in later tasks): every user of `ServerMsg::Content`, `ContentPart`, `ContentParts` – `server/src/lib.rs`, `client/src/lib.rs`, `xtask/src/weight.rs`, tests in `app`, `bot`, `client`
- Test: unit tests in `protocol/src/parts.rs` and `protocol/src/lib.rs`

**Interfaces:**
- Consumes: `PackHash`, `PackInfo`, `MAX_PACKS` from Task 1.
- Produces:

```rust
pub const PROTOCOL_VERSION: u32 = 21;

// ClientMsg, new:
Want(PackHash),
Have(PackHash),

// ServerMsg: `Content` is removed; new and changed:
Packs(#[serde(deserialize_with = "at_most::<MAX_PACKS, _, _>")] Vec<PackInfo>),
Part(PackPart),
/// The character is on its way to this map and the server waits for `Have` of its pack.
Awaited { map: String },

pub struct PackPart { pub pack: PackHash, pub total: u32, pub start: u32, pub bytes: Vec<u8> }
impl PackPart { pub fn split(pack: &Pack) -> Vec<Self>; }   // chunks of MAX_PART

/// Puts the parts of one pack together. One pack at a time.
#[derive(Default)]
pub struct PackParts { /* private */ }
impl PackParts {
    pub fn is_underway(&self) -> bool;
    /// How many bytes of how many, while underway.
    pub fn progress(&self) -> Option<(u32, u32)>;
    /// The packed pack with its last part, its hash checked. A part with `start == 0` begins a new
    /// pack, whatever is missing of the last one. A part of another pack in between is an error.
    pub fn add(&mut self, part: PackPart) -> Result<Option<(PackHash, Vec<u8>)>, DecodeError>;
}
```

  `DecodeError::WholeContent` and `PartError::NoContent` go; `PartError` gets `WrongHash` and `OtherPack`.

- [ ] **Step 1: Rewrite the tests of `parts.rs`** for `PackPart`/`PackParts`, keeping every case that is there (order, size, total, beyond the end), and add:

```rust
#[test] fn the_hash_of_the_whole_is_checked()          // last part of other bytes: Err(PartError::WrongHash)
#[test] fn a_part_of_another_pack_does_not_fit()       // Err(PartError::OtherPack)
#[test] fn the_progress_counts_bytes()                 // after 2 of 4 parts: Some((2 * MAX_PART as u32, total))
```

  In `protocol/src/lib.rs` tests: `a_list_of_packs_is_never_longer_than_allowed` (decode of `MAX_PACKS + 1` fails), and the round trip of the new messages next to the existing ones.

- [ ] **Step 2: Run** `cargo test -p protocol` – FAIL.
- [ ] **Step 3: Implement**, then make the workspace compile: where a crate still needs the whole content in one go, use `cut` + `Held` for now (a helper `protocol::tests`-style function is fine in test code; product code is replaced in Tasks 3, 5 and 8).
- [ ] **Step 4: Run** `cargo test -p protocol && cargo check --workspace --all-targets` – PASS.
- [ ] **Step 5: Commit** `feat(protocol)!: packs are listed, asked for and confirmed`.

---

### Task 3: Server – the list, `Want`, `Have`, and no characters before the first packs

**Files:**
- Modify: `sim/src/world.rs`, `server/src/lib.rs`, `server/src/session.rs`, `server/src/world_thread.rs`
- Test: `server/src/session/tests.rs`, unit tests in `server/src/lib.rs`

**Interfaces:**
- Consumes: Tasks 1–2.
- Produces:

```rust
// sim/src/world.rs
impl WorldKind { pub const fn map(self) -> &'static str; }   // "town", "arena", "attic"; LiveContent::map_name goes

// server/src/lib.rs
pub(crate) struct LiveContent {
    /* version, rules, town, arena, attic as before */
    pub list: Bytes,                                  // the encoded ServerMsg::Packs
    pub packs: Vec<(PackInfo, Vec<Bytes>)>,           // the encoded ServerMsg::Part of each
}
impl LiveContent { pub fn pack(&self, kind: &PackKind) -> Option<&PackInfo>; }

// server/src/session.rs
pub(crate) enum Parcel {
    Message(Bytes),
    /// A new list. Whatever was being downloaded is dropped.
    List(Bytes),
    Pack { hash: PackHash, parts: Vec<Bytes>, urgent: bool },
    /// Whether packs that are not urgent may go on.
    Background(bool),
}
impl Outgoing {
    pub fn send_content(&self, content: &LiveContent);   // sends the list once per version
    pub fn send_pack(&self, hash: PackHash, parts: Vec<Bytes>, urgent: bool);
    pub fn allow_background(&self, allowed: bool);
}
```

  The writer (`write`) keeps a queue of packs: an urgent one goes before the others, a pack that was in flight keeps its place and continues from its next part. While background is not allowed, only urgent packs move. Pings and `Parcel::Message` still go between parts.

  The session keeps `have: BTreeSet<PackHash>` for the current list. Rules:
  - `Want(hash)`: unknown to the current content – `Refusal::Malformed` and the connection ends, as for any malformed message. Known – `send_pack`, urgent if the pack is Numbers, Common, the town, the map of the world the character is in, or the awaited one (Task 4).
  - `Have(hash)`: remembered if it is of the current list, ignored otherwise (an old list).
  - `greet` sends the list and no longer the characters. Every `Welcome` (after `greet`, `ToMenu`, `Create`, a death) is held back until Numbers, Common and `WorldKind::Town.map()` of the current list are all in `have`, and goes out as soon as they are.
  - New content (`content.changed()`): the list goes out, `have` is cleared.
  - `Create` and `Play` before the first `Welcome` of the connection end the connection as malformed.

- [ ] **Step 1: Write the failing tests** in `server/src/session/tests.rs`, with the helpers that are there for a connected test client:

```rust
#[tokio::test] async fn the_list_comes_first_and_no_characters()      // after Hello: Packs, and no Welcome within 200 ms
#[tokio::test] async fn the_characters_come_after_the_first_packs()   // Have of numbers, common, town: Welcome
#[tokio::test] async fn a_pack_comes_in_parts_when_it_is_wanted()     // Want(town): parts whose bytes hash to it
#[tokio::test] async fn an_unknown_pack_is_refused()                  // Want([7; 32]): Refused(Malformed), then closed
#[tokio::test] async fn nobody_plays_before_the_first_packs()         // Play before Welcome: closed
#[tokio::test] async fn an_urgent_pack_goes_before_one_of_the_background()
        // Want(attic) then, mid-way, Want(town): all parts of town arrive before the rest of attic, and attic ends whole
#[tokio::test] async fn new_content_asks_for_the_packs_again()        // after SetContent: a new Packs, Have of the old list counts for nothing
```

  And in `server/src/lib.rs`: `the_content_is_kept_as_packs` (the list names Numbers, Common and the three maps; every pack is within `limit`).

- [ ] **Step 2: Run** `cargo test -p server` – FAIL.
- [ ] **Step 3: Implement.** `world_thread.rs` keeps calling `send_content` on `Join` and `SetContent`; it now only makes sure the list of that version is out.
- [ ] **Step 4: Run** `cargo test -p server -p sim` – PASS.
- [ ] **Step 5: Commit** `feat(server): packs go out when a client asks, and characters after the first ones`.

---

### Task 4: Server – no world without its map, and no background download outside the town

**Files:**
- Modify: `server/src/session.rs`
- Test: `server/src/session/tests.rs`

**Interfaces:**
- Consumes: Task 3 (`have`, `Outgoing::allow_background`, `LiveContent::pack`), `ServerMsg::Awaited`.
- Produces: behaviour only.

  A character is between worlds while its save is written (`move_on`). The same place now also waits for the pack: `move_on` and `start` enter world `to` only when `have` holds the pack of `to.map()`. Until then the session sends `ServerMsg::Awaited { map }` once, and `Have` of that pack calls `move_on` again. A `Want` for it is urgent. The character is in no world meanwhile, so nothing can hurt it. (The spec said the player stays in place; this is the change recorded in its section «Порядок входа».)

  `allow_background(true)` when the character enters the town, `false` when it enters any other world; before the first world it is allowed.

- [ ] **Step 1: Write the failing tests:**

```rust
#[tokio::test] async fn a_character_waits_between_worlds_for_the_map()
        // in town, no Have(arena); EnterPortal at the rug door: Awaited { map: "arena" }, no Enter; then Have(arena): Enter { world: Arena, .. }
#[tokio::test] async fn whoever_has_the_map_does_not_wait()            // Have(arena) before: Enter and no Awaited
#[tokio::test] async fn the_wait_ends_in_town_when_the_link_is_lost()  // close while awaited: the character is saved and in town at the next Play
#[tokio::test] async fn outside_the_town_the_background_stands_still()
        // Want(attic), enter the arena mid-way: no further part of attic within 300 ms; back in town: the rest comes
```

- [ ] **Step 2: Run** `cargo test -p server session` – FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p server` – PASS.
- [ ] **Step 5: Commit** `feat(server): a character enters a world only when its client has the map`.

---

### Task 5: Client – what it holds, what it asks for, and the loading screen

**Files:**
- Create: `client/src/packs.rs`
- Modify: `client/src/lib.rs`, `client/src/view.rs`
- Test: `client/tests/client.rs`, unit tests in `client/src/packs.rs`

**Interfaces:**
- Consumes: `Held`, `PackParts`, the messages.
- Produces:

```rust
// client/src/view.rs
pub enum Screen { /* as before */, Loading { map: String, percent: u8 } }

// client/src/lib.rs – the client does no IO; the driver carries these out (Task 6)
pub enum ShelfAsk {
    Look(PackHash),
    Put(PackHash, Vec<u8>),
    /// Forget everything else of this server.
    Keep(Vec<PackHash>),
}
impl Client {
    pub fn shelf_asks(&mut self) -> Vec<ShelfAsk>;                       // drains
    pub fn on_shelf(&mut self, hash: PackHash, packed: Option<Vec<u8>>); // the answer to Look
    /// How many packs this connection has asked the server for.
    pub fn wanted(&self) -> u32;
}
```

  `frame` also returns the `Want`/`Have` that `on_message` and `on_shelf` have queued.

  Rules (module `packs` holds the state, `lib.rs` only passes messages through):
  - `Packs(list)`: a new `Held`; `Keep(all hashes)`; `Look` for every pack; nothing is wanted before the shelf has answered for that pack.
  - Shelf says `Some(packed)`: `Held::add`; on `Ok` queue `Have`; on `Err` log it, and treat the pack as missing (the next `Keep` will drop it; queue a `Put` only for what the server sent).
  - Missing packs are wanted one at a time, in this order: Numbers, Common, the awaited map, the map the character stands in, the town, then the rest in list order – the rest only while the character is in town or not in a world yet.
  - A pack arrives whole (`PackParts::add` returns it): `Held::add`; `Ok` – `Put`, `Have`, and a new `Arc<Bundle>` for `Client::bundle()`; `Err` – the error of the connection (`DecodeError`), as any unreadable message.
  - A part of a pack that was not wanted: `DecodeError` (`PartError::OtherPack`).
  - `up_to_date` is true when Numbers, Common and the town are held, and the map of the current world if there is one. Until then the existing rule applies: no new events are confirmed.
  - `Awaited { map }`: `Screen::Loading { map, percent }`, percent from `PackParts::progress` of that pack, 0 before its first part, and the screen stays until `Enter`.
  - `on_open`: parts underway are forgotten; `Held` of the last connection stays until the new list says otherwise, so that an unchanged pack needs neither shelf nor server.

- [ ] **Step 1: Write the failing tests** in `client/tests/client.rs` (helpers there build a bundle and feed messages; add one that answers every `Look` with `None`, and one that plays a server: answers `Want` with the parts):

```rust
#[test] fn the_first_packs_are_wanted_one_after_another()      // Numbers, Common, town, each after the Have of the one before
#[test] fn the_characters_show_when_the_first_packs_are_there()
#[test] fn what_the_shelf_has_is_not_wanted()                  // every Look answered with the pack: wanted() == 0, three Have, Screen::Characters
#[test] fn a_damaged_pack_of_the_shelf_is_wanted_again()       // Look answered with changed bytes: one Want for it, no Have before the server's pack
#[test] fn a_pack_from_the_server_goes_to_the_shelf()          // ShelfAsk::Put(hash, bytes) with the bytes that hash to it
#[test] fn the_other_maps_come_in_the_background_in_town()     // after Enter { world: Town }: Want(arena), then Want(attic)
#[test] fn outside_the_town_nothing_is_wanted_in_the_background()
#[test] fn an_awaited_map_is_wanted_first_and_shows_its_progress()
        // Awaited { map: "attic" } while arena is wanted: next Want is attic; after half of its parts Screen::Loading { percent: 50, .. }
#[test] fn after_one_map_has_changed_only_it_and_the_numbers_are_wanted()
#[test] fn a_part_nobody_asked_for_ends_the_connection()
#[test] fn half_a_pack_is_forgotten_with_its_connection()      // on_close, on_open, same list: the pack is wanted from its start, no Put of the half
#[test] fn a_pack_of_an_old_list_does_not_reach_the_bundle()   // new Packs mid-download: the old pack's last part is not added, no Have for it
```

- [ ] **Step 2: Run** `cargo test -p client` – FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p client` – PASS.
- [ ] **Step 5: Commit** `feat(client): packs are asked for when they are missing, and a map may be waited for`.

---

### Task 6: Shelves for the app and the bot

**Files:**
- Create: `client/src/shelf/mod.rs`, `client/src/shelf/disk.rs`
- Modify: `client/src/driver.rs`, `client/Cargo.toml` (`directories = "6"` for not-wasm), `app/src/game.rs` (native), `bot/src/main.rs`, `bot/src/harness.rs`
- Test: unit tests in `client/src/shelf/disk.rs`, `client/tests/socket.rs`

**Interfaces:**
- Consumes: `ShelfAsk`, `Client::shelf_asks`, `Client::on_shelf`.
- Produces:

```rust
// client/src/shelf/mod.rs
pub trait Shelf {
    fn look(&mut self, hash: PackHash);
    fn put(&mut self, hash: PackHash, packed: Vec<u8>);
    fn keep(&mut self, hashes: &[PackHash]);
    /// The next answer to `look`, if one is there.
    fn poll(&mut self) -> Option<(PackHash, Option<Vec<u8>>)>;
}
/// Remembers nothing.
pub struct NoShelf { /* answers every look with None */ }

// client/src/shelf/disk.rs, not for wasm
pub struct DiskShelf { /* dir */ }
impl DiskShelf {
    /// `dir` is the folder of one server. It is made when the first pack is put.
    pub fn new(dir: PathBuf) -> Self;
    /// `<cache dir of ProjectDirs::from("", "", "forgotten-toys")>/packs/<host>_<port>`.
    pub fn of_server(url: &str) -> Option<Self>;
}

// client/src/driver.rs
impl Driver {
    pub fn new(profile: String, connect: Box<dyn FnMut() -> Box<dyn Socket>>, shelf: Box<dyn Shelf>) -> Self;
}
```

  `pump` carries out `shelf_asks` and hands every `poll` answer to `on_shelf`. `DiskShelf`: one file per pack, named by `PackHash`'s `Display`; written to a temporary name and renamed; `put` removes the oldest files first if the folder would hold more than `MAX_CONTENT` bytes; `look` never reads a file larger than `MAX_CONTENT`; every failure is logged once per shelf (`log::warn!`) and answered as «not there». The app uses `DiskShelf::of_server`, falling back to `NoShelf`. The bot takes `--shelf <dir>` and uses `NoShelf` without it; the harness gets a way to pass a folder.

- [ ] **Step 1: Write the failing tests:**

```rust
// disk.rs, with tempfile
#[test] fn a_pack_comes_back_as_it_was_put()
#[test] fn what_is_not_kept_is_forgotten()                 // put a, b; keep(&[a]); look(b) -> None; the file is gone
#[test] fn the_shelf_of_a_server_never_holds_more_than_allowed()   // with a limit passed to a test constructor: the oldest goes
#[test] fn a_folder_that_cannot_be_written_is_no_shelf()   // dir is a file: put does not panic, look -> None
#[test] fn a_file_that_is_too_long_is_not_read()
// client/tests/socket.rs, against a real server as the tests there do
#[test] fn the_second_connection_wants_nothing()           // first Driver with DiskShelf(temp) until Characters; second Driver, same folder: client.wanted() == 0
```

- [ ] **Step 2: Run** `cargo test -p client` – FAIL.
- [ ] **Step 3: Implement.** The app already uses `directories`, so `mac/about.toml` should need no change; confirm that the licence step of `mac/pack` still passes.
- [ ] **Step 4: Run** `cargo test -p client -p bot && cargo check -p app` – PASS.
- [ ] **Step 5: Commit** `feat(client): packs stay in a folder between connections`.

---

### Task 7: The shelf of the browser

**Files:**
- Create: `client/src/shelf/page.rs` (wasm only)
- Modify: `client/Cargo.toml` (wasm: `wasm-bindgen-futures`, `web-sys` features `Cache`, `CacheStorage`, `Request`, `Response`, `Window`), `app/src/web.rs` or `app/src/game.rs` where the wasm `Driver` is made, `app/src/e2e.rs`
- Test: `test-automation` (read its `AGENTS.md` and `AGENTS.project.md` first)

**Interfaces:**
- Consumes: `Shelf`.
- Produces:

```rust
pub struct PageShelf { /* Rc<RefCell<VecDeque<(PackHash, Option<Vec<u8>>)>>> of answers */ }
impl PageShelf { pub fn new() -> Self; }   // the cache named "packs" of the page's origin
```

  `look`, `put` and `keep` start a `spawn_local` future each; answers land in the queue that `poll` drains. Keys are `/packs/<hash>`. Before docs.rs is consulted for the exact `web-sys` 0.3 signatures of `CacheStorage::open`, `Cache::match_with_str`, `Cache::put_with_str`, `Cache::keys`, `Cache::delete_with_str`, nothing is written. If `window.caches()` fails or any promise rejects (private mode): one `log::warn!`, and every `look` is answered `None`.

  `app/src/e2e.rs`: the state gets `"packs_wanted": client.wanted()`; the screen name of `Screen::Loading` is `"loading"`.

- [ ] **Step 1: Write the failing browser test** in `test-automation`, in the style of the tests there: open the game, wait for the town, read `packs_wanted` (> 0), reload the page, wait for the town, assert `packs_wanted == 0`.
- [ ] **Step 2: Run** `./e2e` – the new test FAILS (`packs_wanted` is missing).
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `./e2e` – PASS, and the existing check that the player's page has no `window.__toys` still passes. `cargo check -p app --target wasm32-unknown-unknown` is clean.
- [ ] **Step 5: Commit** `feat(client): a browser keeps the packs in its cache`.

---

### Task 8: The loading screen

**Files:**
- Modify: the module of `app/src/ui/` that draws `Screen::Connecting` (find it by that name), `app/src/game.rs`
- Test: `app/src/ui/tests.rs`

**Interfaces:**
- Consumes: `Screen::Loading { map, percent }`.
- Produces: the text `Загрузка: {percent} %` on the panel that `Screen::Connecting` uses, nothing else on the screen; input does nothing but the keys that work on `Connecting`.

- [ ] **Step 1: Write the failing test** `the_loading_screen_tells_how_far_it_is` in `app/src/ui/tests.rs`, as the test of the connecting screen there does: `Screen::Loading { map: "attic".into(), percent: 42 }` shows `Загрузка: 42 %`.
- [ ] **Step 2: Run** `cargo test -p app loading` – FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p app` – PASS.
- [ ] **Step 5: Commit** `feat(app): a map that is still coming shows how far it is`.

---

### Task 9: The bot plays through it

**Files:**
- Modify: `bot/tests/e2e.rs` or a new `bot/tests/packs.rs`, `bot/tests/common`
- Test: the same

**Interfaces:**
- Consumes: the bot's `--shelf`, `Client::wanted`, test hooks of the server (`server/src/test_hooks.rs`) for a slow link if one is there; otherwise `FakeLag` of `client::socket`.

- [ ] **Step 1: Write the tests:**

```rust
#[test] fn a_bot_with_an_empty_shelf_reaches_the_town_with_three_packs()   // wanted() == 3 at the first Screen::World
#[test] fn a_bot_with_a_full_shelf_wants_nothing()                         // second run, same folder
#[test] fn a_bot_that_runs_for_the_door_waits_for_the_map_and_is_whole()
        // straight to the rug door before the background is done: Screen::Loading is seen, then the arena, and hp is what it was
#[test] fn in_the_arena_no_part_of_another_map_arrives()                   // attic not held on entering the arena: still not held after 2 s there, held soon after the return to town
```

- [ ] **Step 2: Run** `cargo test -p bot packs` – they fail where Tasks 3–6 left a gap; fix the gap in the crate that owns it, with a unit test there.
- [ ] **Step 3: Run** `cargo test -p bot` – PASS, every older bot test included.
- [ ] **Step 4: Commit** `test(bot): packs from the first connection to a door taken early`.

---

### Task 10: `./size`, `./size why`, and the documents

**Files:**
- Modify: `xtask/src/weight.rs`, `xtask/src/main.rs`, `size`, `AGENTS.md`, `docs/progress.md`
- Test: unit tests in `xtask/src/weight.rs`

**Interfaces:**
- Consumes: `cut`, `PackPart::split`, `WorldKind::Town.map()`.
- Produces:

```rust
pub struct ContentSize { pub first: usize, pub heaviest: (String, usize) }
/// `first`: all messages with Numbers, Common and the town, and the list. `heaviest`: the largest other pack and its map.
pub fn content_size(bundle: &Bundle) -> ContentSize;
```

  `xtask content-size` prints `<first> <heaviest bytes> <heaviest map>`. `size`: `LIMIT=10000000` for page + first, `PACK_LIMIT=2000000` for the heaviest; both failures name the number and by how much it is too large; the normal line becomes `download: <total> of 10000000 bytes (page …, content …); heaviest map: <name> <bytes> of 2000000`. `./size why`: under «контент» one row per pack (`числа`, `общие листы`, each map by name) with the first-entry ones marked; `--with <path>` says which pack the files would land in and checks that pack's limit.

- [ ] **Step 1: Write the failing tests** in `xtask/src/weight.rs`: `the_first_entry_is_the_numbers_the_common_pages_and_the_town` and `the_heaviest_other_map_is_named`, on a small bundle with two maps.
- [ ] **Step 2: Run** `cargo test -p xtask weight` – FAIL.
- [ ] **Step 3: Implement**, then run `./size` and `./size why`.
- [ ] **Step 4: Update the documents** with the numbers just measured: in `AGENTS.md` the paragraph about `./size` (what is counted, the second limit); in `docs/progress.md` the section of the browser (first entry, every pack, what SHA-256 added to the wasm from `./size why` before and after), task 13a, and point 5 of «До игры через интернет» (what is done, what is left: compressed page, HTTP). In the spec, nothing.
- [ ] **Step 5: Run** `./check` – green to its last step.
- [ ] **Step 6: Commit** `feat(size): the limit counts the first entry, and every other map has its own`, then push, open the pull request (title for the release notes, body with a test plan, `Closes #90`, the item of #88 named), and `gh pr merge --auto --merge`.
