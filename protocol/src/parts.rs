//! The way of the content to a client. It is by far the largest thing there is to tell, so it goes
//! packed and in parts, and everything else goes between them.

use std::{iter, mem};

use miniz_oxide::deflate::compress_to_vec;
use miniz_oxide::inflate::decompress_slice_iter_to_slice;
use serde::{Deserialize, Serialize};
use sim::defs::Bundle;

use crate::{DecodeError, ServerMsg, decode};

/// The most bytes of the whole content, packed and not. In memory, its lists can take 48 times that,
/// 0.8 GB, and about half as much in a browser, where an address has 32 bits instead of 64. The game
/// never needs more: all that a browser downloads has to stay below 10 MB, see `./size`.
pub const MAX_CONTENT: usize = 16 << 20;
/// The most bytes of one part: half a second of a link with 1 Mbit/s.
pub const MAX_PART: usize = 64 << 10;
/// How many bytes at the start of packed content say how long it is without packing.
const LENGTH: usize = 4;
/// Of 10. The most of it takes a third longer and saves a thousand bytes of four million.
const EFFORT: u8 = 6;

/// A piece of a packed `ServerMsg::Content`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentPart {
    /// How many bytes all parts have together.
    pub total: u32,
    /// How many of them come before this part. With the first part, 0, new content begins, whatever
    /// is still missing of the last one.
    pub start: u32,
    pub bytes: Vec<u8>,
}

impl ContentPart {
    /// `content` is an encoded `ServerMsg::Content`. The parts carry it packed: the maps are long
    /// rows of the same few numbers. No client takes more than `MAX_CONTENT` bytes, packed or not,
    /// and pictures alone get a little larger by packing.
    pub fn split(content: &[u8]) -> Result<Vec<Self>, PartError> {
        let too_large =
            |bytes: usize| PartError::ContentTooLarge(bytes.try_into().unwrap_or(u32::MAX));
        if content.len() > MAX_CONTENT {
            return Err(too_large(content.len()));
        }
        let packed = pack(content);
        if packed.len() > MAX_CONTENT {
            return Err(too_large(packed.len()));
        }
        let total = packed.len() as u32;
        let parts = (0..).step_by(MAX_PART).zip(packed.chunks(MAX_PART));
        let parts = parts.map(|(start, bytes)| Self {
            total,
            start,
            bytes: bytes.to_vec(),
        });
        Ok(parts.collect())
    }
}

/// The length of `content`, which is at most `MAX_CONTENT`, and then its bytes as DEFLATE writes
/// them.
pub(crate) fn pack(content: &[u8]) -> Vec<u8> {
    let length = content.len() as u32;
    let mut packed = length.to_le_bytes().to_vec();
    packed.extend(compress_to_vec(content, EFFORT));
    packed
}

/// What `pack` was given. Whoever sent `packed` may have made it anything: memory is taken only for
/// as many bytes as it says, and never for more than `MAX_CONTENT`.
pub(crate) fn unpack(packed: &[u8]) -> Result<Vec<u8>, PartError> {
    let (length, stream) = packed.split_first_chunk().ok_or(PartError::Unpacked)?;
    let length: [u8; LENGTH] = *length;
    let length = u32::from_le_bytes(length);
    if length as usize > MAX_CONTENT {
        return Err(PartError::ContentTooLarge(length));
    }
    let mut content = vec![0; length as usize];
    let written = decompress_slice_iter_to_slice(&mut content, iter::once(stream), false, true);
    match written {
        Ok(written) if written == content.len() => Ok(content),
        _ => Err(PartError::Unpacked),
    }
}

/// Why a part cannot be put to the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PartError {
    #[error("the content has {0} bytes, and {MAX_CONTENT} is the most")]
    ContentTooLarge(u32),
    #[error("the part has {0} bytes, and 1 to {MAX_PART} are allowed")]
    WrongSize(usize),
    #[error("the part is one of {total} bytes of content, but the first one was of {first}")]
    OtherTotal { total: u32, first: u32 },
    #[error("the part begins at byte {start}, but {known} bytes are there")]
    OutOfOrder { start: u32, known: usize },
    #[error("the part goes beyond the {0} bytes of the content")]
    BeyondTheEnd(u32),
    #[error("the content cannot be unpacked, or is not as long as it says")]
    Unpacked,
    #[error("the parts make up something else than content")]
    NoContent,
}

/// Puts the parts together again.
#[derive(Default)]
pub struct ContentParts {
    total: u32,
    /// Empty before the first part and after the last one.
    bytes: Vec<u8>,
}

impl ContentParts {
    /// Whether some parts are there, but not all.
    pub fn is_underway(&self) -> bool {
        !self.bytes.is_empty()
    }

    /// Returns the content with its last part. After an error, no part fits any more but a first one.
    pub fn add(&mut self, part: ContentPart) -> Result<Option<Box<Bundle>>, DecodeError> {
        let mut bytes = mem::take(&mut self.bytes);
        if part.start == 0 {
            bytes.clear();
            self.total = part.total;
        }
        let known = bytes.len();
        if self.total as usize > MAX_CONTENT {
            return Err(PartError::ContentTooLarge(self.total).into());
        }
        if part.bytes.is_empty() || part.bytes.len() > MAX_PART {
            return Err(PartError::WrongSize(part.bytes.len()).into());
        }
        if known > 0 && part.total != self.total {
            let (total, first) = (part.total, self.total);
            return Err(PartError::OtherTotal { total, first }.into());
        }
        if part.start as usize != known {
            let start = part.start;
            return Err(PartError::OutOfOrder { start, known }.into());
        }
        bytes.extend_from_slice(&part.bytes);
        if bytes.len() > self.total as usize {
            return Err(PartError::BeyondTheEnd(self.total).into());
        }
        if bytes.len() < self.total as usize {
            self.bytes = bytes;
            return Ok(None);
        }
        let content = unpack(&bytes)?;
        // Not three at once, packed, unpacked and read: a browser never gives memory back.
        drop(bytes);
        match decode(&content)? {
            ServerMsg::Content(bundle) => Ok(Some(bundle)),
            _ => Err(PartError::NoContent.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::iter;

    use glam::uvec2;

    use super::*;
    use crate::encode;
    use crate::tests::{bundle, single, webp};

    /// Content that needs a little more than three parts, encoded, and those parts.
    fn content(sprite: &str) -> (Vec<u8>, Vec<ContentPart>) {
        let ServerMsg::Content(mut bundle) = bundle(uvec2(2, 3), 6, 6) else {
            unreachable!();
        };
        let mut page = webp(8, 8);
        // What comes after the end of a WebP file does not make it another picture. It is as a
        // picture is: nothing that packing makes smaller.
        page.extend(noise(3 * MAX_PART - page.len()));
        bundle.pages.push(single(page));
        let wood = bundle.sprites["wood"];
        bundle.sprites.insert(sprite.to_owned(), wood);
        let whole = encode(&ServerMsg::Content(bundle));
        let parts = ContentPart::split(&whole).unwrap();
        assert_eq!(parts.len(), 4);
        (whole, parts)
    }

    /// Bytes that do not repeat.
    fn noise(len: usize) -> impl Iterator<Item = u8> {
        let mut state = 0x9e37_79b9_u32;
        let next = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 24) as u8
        };
        iter::repeat_with(next).take(len)
    }

    /// `bytes` as the only part of something.
    fn alone(bytes: Vec<u8>) -> Result<Option<Box<Bundle>>, DecodeError> {
        ContentParts::default().add(ContentPart {
            total: bytes.len() as u32,
            start: 0,
            bytes,
        })
    }

    /// What says to be `length` bytes once it is unpacked, and is `packed` before that.
    fn said(length: u32, packed: &[u8]) -> Vec<u8> {
        [&length.to_le_bytes()[..], packed].concat()
    }

    fn whole(bundle: Option<Box<Bundle>>) -> Vec<u8> {
        encode(&ServerMsg::Content(bundle.expect("something is missing")))
    }

    #[test]
    fn the_parts_make_up_the_content_again() {
        let (sent, parts) = content("a");
        let mut together = ContentParts::default();
        let (last, first) = parts.split_last().unwrap();
        for part in first {
            assert_eq!(part.bytes.len(), MAX_PART);
            assert_eq!(together.add(part.clone()), Ok(None));
            assert!(together.is_underway());
        }
        assert!(whole(together.add(last.clone()).unwrap()) == sent);
        assert!(!together.is_underway());
        // And once more.
        for part in first {
            assert_eq!(together.add(part.clone()), Ok(None));
        }
        assert!(whole(together.add(last.clone()).unwrap()) == sent);
    }

    #[test]
    fn newer_content_takes_the_place_of_what_has_not_come_yet() {
        let (_, old) = content("a");
        let (sent, new) = content("b");
        let mut together = ContentParts::default();
        for part in &old[..2] {
            assert_eq!(together.add(part.clone()), Ok(None));
        }
        for part in &new[..3] {
            assert_eq!(together.add(part.clone()), Ok(None));
        }
        assert!(whole(together.add(new[3].clone()).unwrap()) == sent);
    }

    #[test]
    fn a_part_that_does_not_fit_is_refused() {
        let (_, parts) = content("a");
        let known = 2 * MAX_PART;
        // What becomes of `part` after the first two.
        let refused = |part: ContentPart| {
            let mut together = ContentParts::default();
            for part in &parts[..2] {
                together.add(part.clone()).unwrap();
            }
            let refused = together.add(part);
            // There is no way on from here.
            assert!(!together.is_underway());
            assert!(together.add(parts[3].clone()).is_err());
            match refused {
                Err(DecodeError::Part(error)) => error,
                other => panic!("{other:?}"),
            }
        };
        let third = || parts[2].clone();
        // One is missing, or one comes twice.
        for wrong in [1, 3] {
            let start = parts[wrong].start;
            assert_eq!(
                refused(parts[wrong].clone()),
                PartError::OutOfOrder { start, known }
            );
        }
        // It is of other content, whether it would fit there or not.
        let first = third().total;
        let total = first + 1;
        for part in &parts[2..] {
            let part = ContentPart {
                total,
                ..part.clone()
            };
            assert_eq!(refused(part), PartError::OtherTotal { total, first });
        }
        // Without a first part, there is nothing to differ from.
        let (start, known) = (third().start, 0);
        let alone = ContentParts::default().add(third());
        assert_eq!(alone, Err(PartError::OutOfOrder { start, known }.into()));
        for size in [0, MAX_PART + 1] {
            let bytes = vec![0; size];
            assert_eq!(
                refused(ContentPart { bytes, ..third() }),
                PartError::WrongSize(size)
            );
        }
        let first = |total, bytes| ContentPart {
            total,
            start: 0,
            bytes,
        };
        assert_eq!(refused(first(2, vec![0; 3])), PartError::BeyondTheEnd(2));
        let most = MAX_CONTENT as u32;
        assert_eq!(
            refused(first(most + 1, vec![0; 3])),
            PartError::ContentTooLarge(most + 1)
        );
        let mut together = ContentParts::default();
        assert_eq!(together.add(first(most, vec![0; 3])), Ok(None));
    }

    #[test]
    fn nothing_but_content_comes_in_parts() {
        let add = |message: Vec<u8>| alone(pack(&message));
        let pong = add(encode(&ServerMsg::Pong(1)));
        assert_eq!(pong, Err(PartError::NoContent.into()));
        // Nor parts of parts.
        let (_, parts) = content("a");
        let nested = ContentPart {
            total: 3,
            bytes: vec![0; 3],
            ..parts[0].clone()
        };
        let nested = add(encode(&ServerMsg::Part(nested)));
        assert_eq!(nested, Err(PartError::NoContent.into()));
        assert!(matches!(add(vec![200; 9]), Err(DecodeError::Malformed(_))));
    }

    #[test]
    fn a_large_map_takes_few_bytes_on_its_way() {
        let side = 512;
        let tiles = side * side;
        let ServerMsg::Content(bundle) = bundle(uvec2(side as u32, side as u32), tiles, tiles)
        else {
            unreachable!();
        };
        let sent = encode(&ServerMsg::Content(bundle));
        assert!(sent.len() > 2 * tiles);
        let parts = ContentPart::split(&sent).unwrap();
        let bytes: usize = parts.iter().map(|part| part.bytes.len()).sum();
        assert!(bytes < tiles / 100, "{bytes}");
        assert!(parts.iter().all(|part| part.total as usize == bytes));
        let mut together = ContentParts::default();
        let (last, first) = parts.split_last().unwrap();
        for part in first {
            assert_eq!(together.add(part.clone()), Ok(None));
        }
        assert!(whole(together.add(last.clone()).unwrap()) == sent);
    }

    #[test]
    fn content_that_no_client_would_take_is_not_sent() {
        let most = MAX_CONTENT;
        let refused = |content: &[u8]| match ContentPart::split(content) {
            Err(PartError::ContentTooLarge(bytes)) => bytes as usize,
            other => panic!("{other:?}"),
        };
        assert_eq!(refused(&vec![0; most + 1]), most + 1);
        assert_eq!(ContentPart::split(&vec![0; most]).unwrap().len(), 1);
        // Short enough, but not any more once it is packed.
        let pictures: Vec<u8> = noise(most).collect();
        let packed = refused(&pictures);
        assert!((most + 1..most + most / 1000).contains(&packed), "{packed}");
    }

    /// What pictures are made of gets no smaller, and should get hardly any larger.
    #[test]
    fn what_cannot_be_packed_hardly_grows() {
        let bytes: Vec<u8> = noise(1 << 20).collect();
        let packed = pack(&bytes);
        assert!(
            packed.len() < bytes.len() + bytes.len() / 1000,
            "{}",
            packed.len()
        );
        assert_eq!(unpack(&packed), Ok(bytes));
    }

    #[test]
    fn what_is_packed_wrongly_is_refused() {
        let message = encode(&bundle(uvec2(2, 3), 6, 6));
        let length = message.len() as u32;
        let packed = pack(&message);
        let stream = &packed[LENGTH..];
        assert_eq!(packed, said(length, stream));
        assert!(alone(packed.clone()).unwrap().is_some());

        let refused = |bytes: Vec<u8>| match alone(bytes) {
            Err(DecodeError::Part(error)) => error,
            other => panic!("{other:?}"),
        };
        // It is longer or shorter than it says.
        for wrong in [length - 1, length + 1, 0] {
            assert_eq!(refused(said(wrong, stream)), PartError::Unpacked);
        }
        // It breaks off, or is nothing that was ever packed.
        for end in [0, 1, stream.len() / 2, stream.len() - 1] {
            assert_eq!(refused(said(length, &stream[..end])), PartError::Unpacked);
        }
        assert_eq!(refused(said(length, &[0xff; 64])), PartError::Unpacked);
        // There is no room for its length.
        for short in 1..LENGTH {
            assert_eq!(refused(packed[..short].to_vec()), PartError::Unpacked);
        }
        let most = MAX_CONTENT as u32;
        for large in [most + 1, u32::MAX] {
            assert_eq!(
                refused(said(large, stream)),
                PartError::ContentTooLarge(large)
            );
        }
    }

    /// A few bytes that stand for very many: memory is taken for no more than they say, and that is
    /// never more than a client takes anyway.
    #[test]
    fn what_unpacks_to_too_much_is_refused() {
        let most = MAX_CONTENT;
        let bomb = pack(&vec![0; most + 1]);
        assert!(bomb.len() < MAX_PART, "{}", bomb.len());
        let stream = &bomb[LENGTH..];
        assert_eq!(
            alone(bomb.clone()),
            Err(PartError::ContentTooLarge(most as u32 + 1).into())
        );
        for less in [most as u32, 1 << 10, 1] {
            let lying = said(less, stream);
            assert_eq!(alone(lying), Err(PartError::Unpacked.into()));
        }
        // As much as is allowed is no content either, but it is read.
        assert_eq!(alone(pack(&vec![0; most])), Err(DecodeError::TrailingBytes));
    }
}
