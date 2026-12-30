//! A linked program as the compiler's link and its stage for QBE make it: what
//! the code can name, in tables whose rows have a fixed width, then the code
//! (`selfhost/src/low/program.hd`, which says what the words of a row are).
//!
//! cost: a row is read where it is.

use hd_base::HashMap;

use crate::{Error, Result};

const MAGIC: [u8; 4] = *b"hdp1";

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
pub const NAMES: usize = 10;
pub const TEXT: usize = 11;
pub const BYTES: usize = 12;
/// This part and those after it are for the translation alone.
const COUNTS: usize = 13;
/// Rows of the types' place in `TEXT`, how many both are, and the number.
const SIGNATURES: usize = 14;
pub const CODES: usize = 16;
const PARTS: usize = 18;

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

    /// Checks that a call through a table knows a type by its number, which is a
    /// hash.
    pub fn has_numbers(self) -> Result<()> {
        let mut known: HashMap<u32, (u32, &[u8])> = HashMap::default();
        for [at, params, results, number] in self.rows(SIGNATURES)? {
            let all = params.checked_add(results).ok_or_else(cut)?;
            let ty = (params, self.slice(TEXT, at, all)?);
            if *known.entry(number).or_insert(ty) != ty {
                return Err(Error::msg("two types of functions have one number"));
            }
        }
        Ok(())
    }

    /// The program without what only the translation reads, which its last
    /// parts are.
    pub fn without_code(self) -> Result<Vec<u8>> {
        let kept = self.0.get(..self.place(COUNTS)?.start);
        let mut out = kept.ok_or_else(cut)?.to_vec();
        let sizes = out.get_mut(SIZES + 4 * COUNTS..HEAD);
        sizes.ok_or_else(cut)?.fill(0);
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
        let kept = of.without_code().unwrap();
        assert_eq!(kept.len(), HEAD + 12);
        assert_eq!(
            Program::of(&kept).unwrap().rows::<3>(CODES).unwrap().len(),
            0
        );
        for length in MAGIC.len()..HEAD + 12 {
            let cut = Program::of(&whole[..length]).unwrap();
            assert!(cut.without_code().is_err(), "{length} bytes");
        }
        // A size that is past the end of all.
        let mut wrong = whole;
        wrong[SIZES..SIZES + 4].fill(0xFF);
        assert!(Program::of(&wrong).unwrap().without_code().is_err());
    }

    #[test]
    fn two_types_of_one_number_are_refused() {
        // Two of nine parameters each, whose hash is the same.
        let first = [0x7F, 0x7F, 0x7C, 0x7F, 0x7C, 0x7F, 0x7C, 0x7D, 0x7C];
        let second = [0x7F, 0x7E, 0x7F, 0x7C, 0x7D, 0x7E, 0x7D, 0x7E, 0x7F];
        let number = 2_125_357_361;
        let of = |second: [u8; 9]| {
            let mut sizes = [0; PARTS];
            (sizes[TEXT], sizes[SIGNATURES]) = (18, 32);
            let mut out = program(sizes);
            out[HEAD..HEAD + 9].copy_from_slice(&first);
            out[HEAD + 9..HEAD + 18].copy_from_slice(&second);
            let rows = [0, 9, 0, number, 9, 9, 0, number].map(u32::to_le_bytes);
            out[HEAD + 20..].copy_from_slice(rows.as_flattened());
            out
        };
        assert!(Program::of(&of(first)).unwrap().has_numbers().is_ok());
        assert!(Program::of(&of(second)).unwrap().has_numbers().is_err());
        assert_eq!(number, hash(&first));
    }

    /// The number of a function's type with these parameters and no result.
    fn hash(params: &[u8]) -> u32 {
        let params = params
            .iter()
            .map(|ty| super::super::meta::value(*ty).unwrap());
        crate::FuncType::of(params.collect(), Box::default()).number()
    }
}
