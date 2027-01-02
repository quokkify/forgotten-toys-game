//! Where packs stay between connections, one interface for the app and the browser. A shelf only saves
//! downloads: whatever goes wrong with it, the client asks the server.

#[cfg(any(test, target_arch = "wasm32"))]
mod answers;
#[cfg(not(target_arch = "wasm32"))]
mod disk;
#[cfg(target_arch = "wasm32")]
mod page;

use std::collections::VecDeque;

use protocol::PackHash;

use crate::{Client, ShelfAsk};

#[cfg(not(target_arch = "wasm32"))]
pub use disk::DiskShelf;
#[cfg(target_arch = "wasm32")]
pub use page::PageShelf;

/// It is used between two frames, so nothing here may take long. What it gives need not be what was
/// put: the client checks that.
pub trait Shelf {
    /// `poll` has an answer to every one, at once or later, also if something is wrong: the client asks
    /// the server for nothing before that.
    fn look(&mut self, hash: PackHash);
    fn put(&mut self, hash: PackHash, packed: Vec<u8>);
    /// Forgets all others.
    fn keep(&mut self, hashes: &[PackHash]);
    /// The next answer to `look`, if one is there.
    fn poll(&mut self) -> Option<(PackHash, Option<Vec<u8>>)>;
}

/// Remembers nothing.
#[derive(Default)]
pub struct NoShelf {
    looks: VecDeque<PackHash>,
}

impl Shelf for NoShelf {
    fn look(&mut self, hash: PackHash) {
        self.looks.push_back(hash);
    }

    fn put(&mut self, _: PackHash, _: Vec<u8>) {}

    fn keep(&mut self, _: &[PackHash]) {}

    fn poll(&mut self) -> Option<(PackHash, Option<Vec<u8>>)> {
        Some((self.looks.pop_front()?, None))
    }
}

/// Does what the client wants done on its shelf, and tells it what is there.
pub fn use_shelf(client: &mut Client, shelf: &mut dyn Shelf) {
    for ask in client.shelf_asks() {
        match ask {
            ShelfAsk::Look(hash) => shelf.look(hash),
            ShelfAsk::Put(hash, packed) => shelf.put(hash, packed),
            ShelfAsk::Keep(hashes) => shelf.keep(&hashes),
        }
    }
    while let Some((hash, packed)) = shelf.poll() {
        client.on_shelf(hash, packed);
    }
}
