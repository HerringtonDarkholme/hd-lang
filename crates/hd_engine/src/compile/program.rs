//! A linked program as the compiler's link and its stage for QBE make it: what
//! the code can name, in tables whose rows have a fixed width, then the code
//! (`selfhost/src/low/program.hd`, which says what the words of a row are).
//!
//! cost: a row is read where it is.

use crate::{Error, Result};

const MAGIC: [u8; 4] = *b"hdp1";

/// The parts, by number.
pub const SIGNATURES: usize = 0;
pub const FUNCTIONS: usize = 1;
pub const IMPORTS: usize = 2;
pub const TABLES: usize = 3;
pub const MEMORIES: usize = 4;
pub const GLOBALS: usize = 5;
pub const STEPS: usize = 6;
pub const ELEMENTS: usize = 7;
pub const ITEMS: usize = 8;
pub const DATA: usize = 9;
pub const EXPORTS: usize = 10;
pub const NAMES: usize = 11;
pub const TEXT: usize = 12;
pub const BYTES: usize = 13;
/// This part and those after it are for the translation alone.
const COUNTS: usize = 14;
pub const CODES: usize = 15;
const PARTS: usize = 17;

/// Where the places of the parts start.
const PLACES: usize = 8;

pub fn cut() -> Error {
    Error::msg("the program is cut")
}

#[derive(Clone, Copy)]
pub struct Program<'a>(&'a [u8]);

fn word(bytes: &[u8], at: usize) -> Result<u32> {
    let word = bytes.get(at..).and_then(<[u8]>::first_chunk);
    word.map(|word| u32::from_le_bytes(*word)).ok_or_else(cut)
}

impl<'a> Program<'a> {
    pub fn of(bytes: &'a [u8]) -> Result<Program<'a>> {
        if bytes.starts_with(&MAGIC) {
            Ok(Program(bytes))
        } else {
            Err(Error::msg("not a linked program"))
        }
    }

    /// The function that runs as an instance starts, if one does.
    pub fn start(self) -> Result<Option<u32>> {
        Ok(Some(word(self.0, 4)?).filter(|start| *start != u32::MAX))
    }

    /// Where a part is.
    pub fn place(self, part: usize) -> Result<std::ops::Range<usize>> {
        let at = word(self.0, PLACES + 8 * part)? as usize;
        Ok(at..at + word(self.0, PLACES + 8 * part + 4)? as usize)
    }

    fn part(self, part: usize) -> Result<&'a [u8]> {
        self.0.get(self.place(part)?).ok_or_else(cut)
    }

    /// The rows of a table, of `N` words each.
    pub fn rows<const N: usize>(
        self,
        part: usize,
    ) -> Result<impl ExactSizeIterator<Item = [u32; N]> + 'a> {
        let (words, _) = self.part(part)?.as_chunks::<4>();
        let (rows, _) = words.as_chunks::<N>();
        Ok(rows.iter().map(|row| row.map(u32::from_le_bytes)))
    }

    /// Some bytes of a part.
    pub fn slice(self, part: usize, at: u32, size: u32) -> Result<&'a [u8]> {
        let bytes = self.part(part)?.get(at as usize..);
        let bytes = bytes.and_then(|bytes| bytes.get(..size as usize));
        bytes.ok_or_else(cut)
    }

    pub fn text(self, at: u32, size: u32) -> Result<&'a str> {
        Ok(std::str::from_utf8(self.slice(TEXT, at, size)?)?)
    }

    /// The program without what only the translation reads, which its last
    /// parts are.
    pub fn without_code(self) -> Result<Vec<u8>> {
        let kept = self.0.get(..self.place(COUNTS)?.start);
        let mut out = kept.ok_or_else(cut)?.to_vec();
        for part in COUNTS..PARTS {
            out[PLACES + 8 * part + 4..][..4].fill(0);
        }
        Ok(out)
    }
}
