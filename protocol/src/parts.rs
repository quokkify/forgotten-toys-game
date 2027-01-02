//! The way of a pack to a client. Packs are by far the largest thing there is to tell, so they go in
//! parts, and everything else goes between them.

use std::iter;

use miniz_oxide::deflate::compress_to_vec;
use miniz_oxide::inflate::decompress_slice_iter_to_slice;
use serde::{Deserialize, Serialize};

use crate::DecodeError;
use crate::packs::{Pack, PackHash};

/// The most bytes of all packs together, packed and not. In memory, their lists can take 48 times
/// that, 0.8 GB, and about half as much in a browser, where an address has 32 bits instead of 64. A
/// client has all of it twice, in `Held` and in the bundle that is made of it, which is up to 1.6 GB,
/// and 2.4 GB for the moment in which a new bundle takes the place of the last one. The game needs
/// much less, see `./size why`.
pub const MAX_CONTENT: usize = 16 << 20;
/// The most bytes of one part: half a second of a link with 1 Mbit/s.
pub const MAX_PART: usize = 64 << 10;
/// How many bytes at the start of packed content say how long it is without packing.
const LENGTH: usize = 4;
/// Of 10. The most of it takes a third longer and saves a thousand bytes of four million.
const EFFORT: u8 = 6;

/// A piece of a pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackPart {
    pub pack: PackHash,
    /// How many bytes all parts have together.
    pub total: u32,
    /// How many of them come before this part. With the first part, 0, a new pack begins, whatever is
    /// still missing of the last one.
    pub start: u32,
    pub bytes: Vec<u8>,
}

impl PackPart {
    pub fn split(pack: &Pack) -> Vec<Self> {
        let parts = (0..).step_by(MAX_PART).zip(pack.packed.chunks(MAX_PART));
        let parts = parts.map(|(start, bytes)| Self {
            pack: pack.info.hash,
            total: pack.info.bytes,
            start,
            bytes: bytes.to_vec(),
        });
        parts.collect()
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
    #[error("the part is one of another pack")]
    OtherPack,
    #[error("the part is one of {total} bytes, but the first one was of {first}")]
    OtherTotal { total: u32, first: u32 },
    #[error("the part is one of {total} bytes, but the list says {listed}")]
    NotAsListed { total: u32, listed: u32 },
    #[error("the part begins at byte {start}, but {known} bytes are there")]
    OutOfOrder { start: u32, known: usize },
    #[error("the part goes beyond the {0} bytes of the pack")]
    BeyondTheEnd(u32),
    #[error("the parts make up something else than the pack that they name")]
    WrongHash,
    #[error("the content cannot be unpacked, or is not as long as it says")]
    Unpacked,
}

/// Puts the parts of one pack together. One pack at a time.
#[derive(Default)]
pub struct PackParts {
    /// The parts so far as a single one. `None` before the first part and after the last one.
    known: Option<PackPart>,
}

impl PackParts {
    /// Whether some parts are there, but not all.
    pub fn is_underway(&self) -> bool {
        self.known.is_some()
    }

    /// How many bytes are there, and of how many, while it is underway.
    pub fn progress(&self) -> Option<(u32, u32)> {
        let known = self.known.as_ref()?;
        Some((known.bytes.len() as u32, known.total))
    }

    /// Returns the pack with its last part. Its bytes are those that its hash names. After an error, no
    /// part fits any more but a first one.
    pub fn add(&mut self, part: PackPart) -> Result<Option<(PackHash, Vec<u8>)>, DecodeError> {
        let PackPart {
            pack,
            total,
            start,
            bytes,
        } = part;
        let known = self.known.take().filter(|_| start > 0);
        let mut whole = known.unwrap_or(PackPart {
            pack,
            total,
            start: 0,
            bytes: Vec::new(),
        });
        let known = whole.bytes.len();
        if whole.total as usize > MAX_CONTENT {
            return Err(PartError::ContentTooLarge(whole.total).into());
        }
        if bytes.is_empty() || bytes.len() > MAX_PART {
            return Err(PartError::WrongSize(bytes.len()).into());
        }
        if pack != whole.pack {
            return Err(PartError::OtherPack.into());
        }
        if total != whole.total {
            let first = whole.total;
            return Err(PartError::OtherTotal { total, first }.into());
        }
        if start as usize != known {
            return Err(PartError::OutOfOrder { start, known }.into());
        }
        whole.bytes.extend_from_slice(&bytes);
        if whole.bytes.len() > total as usize {
            return Err(PartError::BeyondTheEnd(total).into());
        }
        if whole.bytes.len() < total as usize {
            self.known = Some(whole);
            return Ok(None);
        }
        if PackHash::of(&whole.bytes) != pack {
            return Err(PartError::WrongHash.into());
        }
        Ok(Some((pack, whole.bytes)))
    }
}

#[cfg(test)]
mod tests {
    use std::iter;

    use glam::uvec2;

    use super::*;
    use crate::tests::{bundle, noise};
    use crate::{PackInfo, PackKind, cut, encode};

    /// A pack that needs a little more than three parts, and those parts. It is as pictures are:
    /// nothing that packing makes smaller.
    fn large(first: u8) -> (Pack, Vec<PackPart>) {
        let packed: Vec<u8> = iter::once(first)
            .chain(noise().take(3 * MAX_PART))
            .collect();
        let info = PackInfo {
            kind: PackKind::Common,
            hash: PackHash::of(&packed),
            bytes: packed.len() as u32,
        };
        let pack = Pack { info, packed };
        let parts = PackPart::split(&pack);
        assert_eq!(parts.len(), 4);
        (pack, parts)
    }

    /// What says to be `length` bytes once it is unpacked, and is `packed` before that.
    fn said(length: u32, packed: &[u8]) -> Vec<u8> {
        [&length.to_le_bytes()[..], packed].concat()
    }

    /// What `add` returns with the last part of `pack`.
    fn whole(pack: &Pack) -> Result<Option<(PackHash, Vec<u8>)>, DecodeError> {
        Ok(Some((pack.info.hash, pack.packed.clone())))
    }

    /// What becomes of `part` after the first two of `parts`.
    fn refused(parts: &[PackPart], part: PackPart) -> PartError {
        let mut together = PackParts::default();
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
    }

    #[test]
    fn the_parts_make_up_the_pack_again() {
        let (pack, parts) = large(0);
        let mut together = PackParts::default();
        let (last, first) = parts.split_last().unwrap();
        // And once more.
        for _ in 0..2 {
            for part in first {
                assert_eq!(part.bytes.len(), MAX_PART);
                assert_eq!(together.add(part.clone()), Ok(None));
                assert!(together.is_underway());
            }
            assert!(together.add(last.clone()) == whole(&pack));
            assert!(!together.is_underway());
        }
    }

    #[test]
    fn another_pack_takes_the_place_of_what_has_not_come_yet() {
        let (_, old) = large(0);
        let (pack, new) = large(1);
        let mut together = PackParts::default();
        for part in old[..2].iter().chain(&new[..3]) {
            assert_eq!(together.add(part.clone()), Ok(None));
        }
        assert!(together.add(new[3].clone()) == whole(&pack));
    }

    #[test]
    fn a_part_that_does_not_fit_is_refused() {
        let (_, parts) = large(0);
        let known = 2 * MAX_PART;
        let refused = |part| refused(&parts, part);
        let third = || parts[2].clone();
        // One is missing, or one comes twice.
        for wrong in [1, 3] {
            let start = parts[wrong].start;
            assert_eq!(
                refused(parts[wrong].clone()),
                PartError::OutOfOrder { start, known }
            );
        }
        // It says something else of the whole, whether it would fit there or not.
        let first = third().total;
        let total = first + 1;
        for part in &parts[2..] {
            let part = PackPart {
                total,
                ..part.clone()
            };
            assert_eq!(refused(part), PartError::OtherTotal { total, first });
        }
        // Without a first part, there is nothing to differ from.
        let (start, known) = (third().start, 0);
        let alone = PackParts::default().add(third());
        assert_eq!(alone, Err(PartError::OutOfOrder { start, known }.into()));
        for size in [0, MAX_PART + 1] {
            let bytes = vec![0; size];
            assert_eq!(
                refused(PackPart { bytes, ..third() }),
                PartError::WrongSize(size)
            );
        }
        let first = |total, bytes| PackPart {
            total,
            start: 0,
            bytes,
            ..third()
        };
        assert_eq!(refused(first(2, vec![0; 3])), PartError::BeyondTheEnd(2));
        let most = MAX_CONTENT as u32;
        assert_eq!(
            refused(first(most + 1, vec![0; 3])),
            PartError::ContentTooLarge(most + 1)
        );
        let mut together = PackParts::default();
        assert_eq!(together.add(first(most, vec![0; 3])), Ok(None));
    }

    #[test]
    fn a_part_of_another_pack_does_not_fit() {
        let (_, parts) = large(0);
        let (_, others) = large(1);
        // Whether it would fit there or not.
        for part in &others[2..] {
            assert_eq!(refused(&parts, part.clone()), PartError::OtherPack);
        }
    }

    #[test]
    fn the_hash_of_the_whole_is_checked() {
        let (_, parts) = large(0);
        // As long as it should be, and in the right order.
        for changed in 0..parts.len() {
            let mut together = PackParts::default();
            let mut parts = parts.clone();
            parts[changed].bytes[0] ^= 1;
            let (last, first) = parts.split_last().unwrap();
            for part in first {
                assert_eq!(together.add(part.clone()), Ok(None));
            }
            let wrong = Err(PartError::WrongHash.into());
            assert_eq!(together.add(last.clone()), wrong, "part {changed}");
            assert!(!together.is_underway());
        }
    }

    #[test]
    fn the_progress_counts_bytes() {
        let (pack, parts) = large(0);
        let mut together = PackParts::default();
        assert_eq!(together.progress(), None);
        for (count, part) in (1..).zip(&parts[..3]) {
            together.add(part.clone()).unwrap();
            let known = count * MAX_PART as u32;
            assert_eq!(together.progress(), Some((known, pack.info.bytes)));
        }
        together.add(parts[3].clone()).unwrap();
        assert_eq!(together.progress(), None);
    }

    #[test]
    fn a_large_map_takes_few_bytes_on_its_way() {
        let side = 512;
        let tiles = side * side;
        let bundle = bundle(uvec2(side as u32, side as u32), tiles, tiles);
        assert!(encode(&bundle).len() > 2 * tiles);
        let packs = cut(&bundle).unwrap();
        let parts: Vec<_> = packs.iter().flat_map(PackPart::split).collect();
        let bytes: usize = parts.iter().map(|part| part.bytes.len()).sum();
        assert!(bytes < tiles / 100, "{bytes}");
        // Each of them is so short that it goes in one part.
        assert_eq!(parts.len(), packs.len());
        let mut together = PackParts::default();
        for (part, pack) in parts.into_iter().zip(&packs) {
            assert_eq!(part.total, pack.info.bytes);
            assert!(together.add(part) == whole(pack));
        }
    }

    /// What pictures are made of gets no smaller, and should get hardly any larger.
    #[test]
    fn what_cannot_be_packed_hardly_grows() {
        let bytes: Vec<u8> = noise().take(1 << 20).collect();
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
        assert_eq!(unpack(&packed), Ok(message));

        // It is longer or shorter than it says.
        for wrong in [length - 1, length + 1, 0] {
            assert_eq!(unpack(&said(wrong, stream)), Err(PartError::Unpacked));
        }
        // It breaks off, or is nothing that was ever packed.
        for end in [0, 1, stream.len() / 2, stream.len() - 1] {
            let broken = said(length, &stream[..end]);
            assert_eq!(unpack(&broken), Err(PartError::Unpacked));
        }
        let nonsense = said(length, &[0xff; 64]);
        assert_eq!(unpack(&nonsense), Err(PartError::Unpacked));
        // There is no room for its length.
        for short in 0..LENGTH {
            assert_eq!(unpack(&packed[..short]), Err(PartError::Unpacked));
        }
        let most = MAX_CONTENT as u32;
        for large in [most + 1, u32::MAX] {
            assert_eq!(
                unpack(&said(large, stream)),
                Err(PartError::ContentTooLarge(large))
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
        let too_large = PartError::ContentTooLarge(most as u32 + 1);
        assert_eq!(unpack(&bomb), Err(too_large));
        for less in [most as u32, 1 << 10, 1] {
            assert_eq!(unpack(&said(less, stream)), Err(PartError::Unpacked));
        }
        let allowed = vec![0; most];
        assert!(unpack(&pack(&allowed)) == Ok(allowed));
    }
}
