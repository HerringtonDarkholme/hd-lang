//! A linked program as the compiler's link and its stage for QBE make it: what
//! the code can name, in tables whose rows have a fixed width, then the code
//! (`selfhost/src/low/program.hd`, which says what the words of a row are).
//!
//! cost: a row is read where it is.

use crate::{Error, Result};

const MAGIC: [u8; 4] = *b"hdp1";
const MAGIC_NATIVE: [u8; 4] = *b"hdp2";

/// The module of the imports that are C's functions, which the system has and no
/// host gives.
pub const C_MODULE: &str = "hd:c";

/// The parts, by number.
pub const KNOWN: usize = 0;
pub const IMPORTS: usize = 1;
pub const TABLES: usize = 2;
pub const MEMORIES: usize = 3;
pub const GLOBALS: usize = 4;
pub const STEPS: usize = 5;
pub const ELEMENTS: usize = 6;
pub const ITEMS: usize = 7;
pub const DATA: usize = 8;
pub const EXPORTS: usize = 9;
pub const TEXT: usize = 10;
pub const BYTES: usize = 11;
/// What the section of names of the module's file has.
pub const NAMES: usize = 12;
/// The parts after it are for the translation alone.
pub const CODES: usize = 16;
pub const REFERS: usize = 17;
pub const CODE: usize = 18;
const PARTS: usize = 19;

/// Where the sizes of the parts are, after which the parts come.
const SIZES: usize = 12;
const HEAD: usize = SIZES + 4 * PARTS;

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
        if bytes.starts_with(&MAGIC) || bytes.starts_with(&MAGIC_NATIVE) {
            Ok(Program(bytes))
        } else {
            Err(Error::msg("not a linked program"))
        }
    }

    /// Whether this linked program uses direct 64-bit native OS pointers (`hdp2`).
    pub fn is_native_mem(self) -> bool {
        self.0.starts_with(&MAGIC_NATIVE)
    }

    /// The function that runs as an instance starts, if one does.
    pub fn start(self) -> Result<Option<u32>> {
        Ok(Some(word(self.0, 4)?).filter(|start| *start != u32::MAX))
    }

    /// How many functions it has, the imports included.
    pub fn functions(self) -> Result<u32> {
        word(self.0, 8)
    }

    /// Where a part is: after those before it, each up to a whole word.
    pub fn place(self, part: usize) -> Result<std::ops::Range<usize>> {
        let mut at = HEAD;
        for before in 0..part {
            let size = word(self.0, SIZES + 4 * before)? as usize;
            at += size.next_multiple_of(4);
        }
        Ok(at..at + word(self.0, SIZES + 4 * part)? as usize)
    }

    pub(crate) fn part(self, part: usize) -> Result<&'a [u8]> {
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

    pub fn names(self) -> Result<&'a [u8]> {
        self.part(NAMES)
    }

    /// How far a part's start is from the end of all, as a negative number: the code
    /// of an image comes there, and names the static data so.
    #[cfg(feature = "compiler")]
    pub fn before_end(self, part: usize) -> Result<i64> {
        Ok(i64::try_from(self.place(part)?.start)? - i64::try_from(self.0.len())?)
    }

    /// The program without what only the translation reads, which its last
    /// parts are, and with `names`. Its [`BYTES`] are a multiple of 16 before its end,
    /// as the static data in them is where the code starts at one.
    pub fn without_code(self, names: &[u8]) -> Result<Vec<u8>> {
        let kept = self.place(NAMES)?.start;
        let mut out = self.0.get(..kept).ok_or_else(cut)?.to_vec();
        let sizes = out.get_mut(SIZES + 4 * NAMES..HEAD).ok_or_else(cut)?;
        sizes.fill(0);
        sizes[..4].copy_from_slice(&u32::try_from(names.len())?.to_le_bytes());
        out.extend(names);
        let bytes = self.place(BYTES)?.start;
        out.resize(bytes + (out.len() - bytes).next_multiple_of(16), 0);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program whose parts have these sizes, all of zeros.
    fn program(sizes: [u32; PARTS]) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend([u32::MAX, 0].map(u32::to_le_bytes).as_flattened());
        out.extend(sizes.map(u32::to_le_bytes).as_flattened());
        let all: u32 = sizes.iter().map(|size| size.next_multiple_of(4)).sum();
        out.resize(out.len() + all as usize, 0);
        out
    }

    #[test]
    fn a_program_that_is_cut_is_an_error() {
        let mut sizes = [0; PARTS];
        (sizes[TEXT], sizes[BYTES], sizes[CODES]) = (3, 5, 12);
        let whole = program(sizes);
        let of = Program::of(&whole).unwrap();
        assert_eq!(of.place(CODES).unwrap(), HEAD + 12..HEAD + 24);
        let kept = of.without_code(b"names").unwrap();
        assert_eq!(kept.len(), HEAD + 4 + 16);
        let kept = Program::of(&kept).unwrap();
        assert_eq!(kept.names().unwrap(), b"names");
        assert_eq!(kept.rows::<3>(CODES).unwrap().len(), 0);
        for length in MAGIC.len()..HEAD + 12 {
            let cut = Program::of(&whole[..length]).unwrap();
            assert!(cut.without_code(b"").is_err(), "{length} bytes");
        }
        // A size that is past the end of all.
        let mut wrong = whole;
        wrong[SIZES..SIZES + 4].fill(0xFF);
        assert!(Program::of(&wrong).unwrap().without_code(b"").is_err());
    }
}
