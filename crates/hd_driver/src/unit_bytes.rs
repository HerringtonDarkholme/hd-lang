//! The bytes of all the units of a link, by their place among them, as the job
//! names them (`pkg.link.host`). They are most of what a link reads, so this
//! holds what the store gave and what the emitter made, and copies none: rustc
//! hands its linker the maps of its object files so.
//!
//! Cost: a row for each piece, and a binary search for each read.

use super::CacheSection;

enum Piece {
    Stored(CacheSection),
    Made(Vec<u8>),
}

impl Piece {
    fn bytes(&self) -> &[u8] {
        match self {
            Piece::Stored(section) => section,
            Piece::Made(bytes) => bytes,
        }
    }
}

#[derive(Default)]
pub(crate) struct UnitBytes {
    /// Each with where it starts, in order. What lies between them, the
    /// lengths in an answer, no job names.
    pieces: Vec<(usize, Piece)>,
    /// Where the next answer starts.
    len: usize,
}

impl UnitBytes {
    /// Adds what the store has, whose last byte is before `end` in the answer
    /// that is written now.
    pub(crate) fn stored(&mut self, end: usize, section: CacheSection) {
        self.add(end, Piece::Stored(section));
    }

    /// The same, of what an instance made.
    pub(crate) fn made(&mut self, end: usize, bytes: Vec<u8>) {
        self.add(end, Piece::Made(bytes));
    }

    fn add(&mut self, end: usize, piece: Piece) {
        let start = self.len + end - piece.bytes().len();
        self.pieces.push((start, piece));
    }

    /// Ends an answer of `len` bytes.
    pub(crate) fn end(&mut self, len: usize) {
        self.len += len;
    }

    /// The `len` bytes from `from` on, which are of one piece; none at all are
    /// of no piece, wherever they are said to be.
    pub(crate) fn get(&self, from: usize, len: usize) -> Option<&[u8]> {
        if len == 0 {
            return Some(&[]);
        }
        let after = self.pieces.partition_point(|(start, _)| *start <= from);
        let (start, piece) = self.pieces.get(after.checked_sub(1)?)?;
        let at = from - start;
        piece.bytes().get(at..at.checked_add(len)?)
    }
}

#[cfg(test)]
mod tests {
    use super::UnitBytes;

    #[test]
    fn a_range_is_read_from_the_piece_that_holds_it() {
        let mut units = UnitBytes::default();
        // An answer of a length, three bytes, an empty blob and two bytes.
        units.made(7, b"abc".to_vec());
        units.made(11, Vec::new());
        units.made(17, b"de".to_vec());
        units.end(17);
        units.made(3, b"fgh".to_vec());
        units.end(3);
        assert_eq!(units.get(4, 3), Some(&b"abc"[..]));
        assert_eq!(units.get(5, 1), Some(&b"b"[..]));
        assert_eq!(units.get(15, 2), Some(&b"de"[..]));
        assert_eq!(units.get(18, 2), Some(&b"gh"[..]));
        assert_eq!(units.get(0, 0), Some(&b""[..]));
        for (from, len) in [(0, 1), (5, 3), (16, 2), (20, 1), (4, usize::MAX)] {
            assert_eq!(units.get(from, len), None, "{from} {len}");
        }
    }
}
