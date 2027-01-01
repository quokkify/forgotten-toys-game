//! The way of the content to a client. It is by far the largest thing there is to tell, so it goes in
//! parts, and everything else goes between them.

use std::mem;

use serde::{Deserialize, Serialize};
use sim::defs::Bundle;

use crate::{DecodeError, ServerMsg, decode};

/// The most bytes of the whole content. In memory, its lists can take 48 times that, 0.8 GB, and about
/// half as much in a browser, where an address has 32 bits instead of 64. The game never needs more:
/// all that a browser downloads has to stay below 10 MB, see `./size`.
pub const MAX_CONTENT: usize = 16 << 20;
/// The most bytes of one part: half a second of a link with 1 Mbit/s.
pub const MAX_PART: usize = 64 << 10;

/// A piece of an encoded `ServerMsg::Content`.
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
    /// `content` is an encoded `ServerMsg::Content` of at most `MAX_CONTENT` bytes.
    pub fn split(content: &[u8]) -> impl Iterator<Item = Self> {
        let starts = (0..).step_by(MAX_PART);
        starts
            .zip(content.chunks(MAX_PART))
            .map(|(start, bytes)| Self {
                total: content.len() as u32,
                start,
                bytes: bytes.to_vec(),
            })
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
        match decode(&bytes)? {
            ServerMsg::Content(bundle) => Ok(Some(bundle)),
            _ => Err(PartError::NoContent.into()),
        }
    }
}

#[cfg(test)]
mod tests {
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
        // What comes after the end of a WebP file does not make it another picture.
        page.resize(3 * MAX_PART, 7);
        bundle.pages.push(single(page));
        let wood = bundle.sprites["wood"];
        bundle.sprites.insert(sprite.to_owned(), wood);
        let whole = encode(&ServerMsg::Content(bundle));
        let parts: Vec<_> = ContentPart::split(&whole).collect();
        assert_eq!(parts.len(), 4);
        (whole, parts)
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
        let add = |bytes: Vec<u8>| {
            let total = bytes.len() as u32;
            let start = 0;
            ContentParts::default().add(ContentPart {
                total,
                start,
                bytes,
            })
        };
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
}
