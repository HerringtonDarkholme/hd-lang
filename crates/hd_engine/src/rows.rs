//! The tables of an image that only a panic or a profile reads: rows as differences in
//! as few bytes as they need, with the place of every so many of them in an index
//! (`selfhost/src/native/rows.hd`, which says the form). A lookup makes nothing, so a
//! profile does one where a signal stops the code.

use crate::compile::{FRAMED, INLINED, NO_LOC};

/// A row of the index: the first number of a row, and where its bytes start.
pub type Start = [[u8; 4]; 2];

pub struct Rows<'a> {
    pub index: &'a [Start],
    pub bytes: &'a [u8],
}

/// What is next in a table.
pub struct Cursor<'a> {
    bytes: &'a [u8],
    first: u32,
    /// What the next location is from.
    body: u32,
    inlined: u32,
    framed: u32,
}

impl Cursor<'_> {
    /// A number in LEB128. What is cut ends there.
    fn leb(&mut self) -> u64 {
        let mut n = 0;
        let mut shift = 0;
        while let Some((&byte, rest)) = self.bytes.split_first() {
            self.bytes = rest;
            n |= u64::from(byte & 0x7F).unbounded_shl(shift);
            shift += 7;
            if byte < 0x80 {
                break;
            }
        }
        n
    }

    #[expect(clippy::cast_possible_truncation, reason = "the link wrote 32 bits")]
    pub fn number(&mut self) -> u32 {
        self.leb() as u32
    }

    /// A location, with [`FRAMED`].
    pub fn location(&mut self) -> u32 {
        let mut head = self.leb();
        if head == 3 {
            self.framed ^= FRAMED;
            head = self.leb();
        }
        let last = match head & 3 {
            0 => &mut self.body,
            1 => &mut self.inlined,
            _ => return NO_LOC | self.framed,
        };
        let far = head >> 3;
        #[expect(clippy::cast_possible_truncation, reason = "the link wrote 32 bits")]
        let far = if head & 4 == 0 { far } else { !far } as u32;
        *last = last.wrapping_add(far);
        *last | self.framed
    }

    /// Has the next location in place of a call count from the row's first number.
    pub fn near(&mut self) {
        self.inlined = self.first;
    }
}

impl<'a> Rows<'a> {
    /// The rows from the one that the index has at `at` up to the next that it has.
    fn block(&self, at: usize) -> Option<Cursor<'a>> {
        let [first, from] = self.index.get(at)?.map(u32::from_le_bytes);
        let to = match self.index.get(at + 1) {
            Some([_, to]) => u32::from_le_bytes(*to) as usize,
            None => self.bytes.len(),
        };
        Some(Cursor {
            bytes: self.bytes.get(from as usize..to)?,
            first,
            body: 0,
            inlined: INLINED,
            framed: 0,
        })
    }

    /// The last row that starts at or before `place`: where that is, and what `read`
    /// has of it, which reads all of a row.
    ///
    /// cost: the logarithm of how many there are, and the rows of one block.
    pub fn last_at<T>(&self, place: u32, read: impl Fn(&mut Cursor<'a>) -> T) -> Option<(u32, T)> {
        let after = (self.index).partition_point(|[first, _]| u32::from_le_bytes(*first) <= place);
        let mut of = self.block(after.checked_sub(1)?)?;
        let mut found = None;
        while !of.bytes.is_empty() {
            of.first = of.first.wrapping_add(of.number());
            if of.first > place {
                break;
            }
            let first = of.first;
            found = Some((first, read(&mut of)));
        }
        found
    }

    /// Each row, whose numbers `read` has.
    #[cfg(feature = "compiler")]
    pub fn each<T>(&self, read: impl Fn(&mut Cursor<'a>) -> T) -> Vec<(u32, T)> {
        let mut out = Vec::new();
        for mut of in (0..self.index.len()).filter_map(|at| self.block(at)) {
            while !of.bytes.is_empty() {
                of.first = of.first.wrapping_add(of.number());
                let first = of.first;
                out.push((first, read(&mut of)));
            }
        }
        out
    }
}

/// How many rows are read without the index (`BLOCK` of `selfhost/src/native/rows.hd`).
#[cfg(feature = "compiler")]
const BLOCK: usize = 128;

/// The rows of a table while they are made.
#[cfg(feature = "compiler")]
pub struct Writer {
    pub index: Vec<u8>,
    pub bytes: Vec<u8>,
    count: usize,
    first: u32,
    body: u32,
    inlined: u32,
    framed: u32,
}

#[cfg(feature = "compiler")]
impl Writer {
    pub fn new() -> Writer {
        Writer {
            index: Vec::new(),
            bytes: Vec::new(),
            count: 0,
            first: 0,
            body: 0,
            inlined: INLINED,
            framed: 0,
        }
    }

    /// Starts a row of `first`, which no row before it exceeds.
    pub fn row(&mut self, first: u32) -> crate::Result<&mut Writer> {
        if self.count.is_multiple_of(BLOCK) {
            self.index.extend(first.to_le_bytes());
            self.index
                .extend(u32::try_from(self.bytes.len())?.to_le_bytes());
            (self.first, self.body, self.inlined, self.framed) = (first, 0, INLINED, 0);
        }
        self.count += 1;
        self.leb(u64::from(first - self.first));
        self.first = first;
        Ok(self)
    }

    pub fn number(&mut self, n: u32) -> &mut Writer {
        self.leb(u64::from(n));
        self
    }

    pub fn location(&mut self, at: u32) {
        let plain = at & !FRAMED;
        if at & FRAMED != self.framed {
            self.framed ^= FRAMED;
            self.bytes.push(3);
        }
        if plain == NO_LOC {
            self.bytes.push(2);
            return;
        }
        let (last, of) = match plain {
            0..INLINED => (&mut self.body, 0),
            _ => (&mut self.inlined, 1),
        };
        let far = i64::from(plain) - i64::from(*last);
        *last = plain;
        self.leb(((far << 1) ^ (far >> 63)).cast_unsigned() << 2 | of);
    }

    /// Has the next location in place of a call count from the row's first number.
    pub fn near(&mut self) -> &mut Writer {
        self.inlined = self.first;
        self
    }

    fn leb(&mut self, mut n: u64) {
        while n >= 0x80 {
            self.bytes.push(n.to_le_bytes()[0] | 0x80);
            n >>= 7;
        }
        self.bytes.push(n.to_le_bytes()[0]);
    }
}

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::*;

    fn read(of: &Writer) -> Rows<'_> {
        Rows {
            index: of.index.as_chunks().0.as_chunks().0,
            bytes: &of.bytes,
        }
    }

    // The bytes of `a row is how far it is from the one before it` in
    // `selfhost/src/native/rows.hd`.
    #[test]
    fn a_row_is_how_far_it_is_from_the_one_before_it() {
        let mut rows = Writer::new();
        rows.row(300).unwrap().location(5);
        rows.row(301).unwrap().location((INLINED + 2) | FRAMED);
        rows.row(301).unwrap().location(4 | FRAMED);
        rows.row(304).unwrap().location(NO_LOC);
        assert_eq!(rows.index, [44, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(rows.bytes, [0, 40, 1, 3, 17, 0, 4, 3, 3, 2]);
    }

    #[test]
    fn a_place_is_of_the_last_row_at_or_before_it() {
        let places = [1, 1, 5, 90, 2000, 2000, 2001, 1 << 30];
        let locations = [
            7,
            FRAMED | (INLINED + 900),
            NO_LOC,
            3 | FRAMED,
            NO_LOC | FRAMED,
            INLINED,
            NO_LOC - 1,
            12,
        ];
        let all: Vec<(u32, (u32, u32))> = (0..3 * BLOCK as u32)
            .flat_map(|k| {
                let rows = places.iter().zip(locations);
                rows.map(move |(place, at)| (place.min(&(1 << 20)) + (k << 21), (k * 7, at)))
            })
            .collect();
        let mut rows = Writer::new();
        for (place, (number, at)) in &all {
            rows.row(*place).unwrap().number(*number).location(*at);
        }
        let rows = read(&rows);
        let of = |at: &mut Cursor<'_>| (at.number(), at.location());
        assert_eq!(rows.each(of), all);
        for (place, _) in &all {
            for at in [place - 1, *place, place + 1] {
                let want = all.iter().rfind(|(first, _)| *first <= at).copied();
                assert_eq!(rows.last_at(at, of), want, "{at}");
            }
        }
        assert_eq!(rows.last_at(0, of), None);
    }

    #[test]
    fn a_call_is_near_the_body_that_is_in_its_place() {
        let mut rows = Writer::new();
        let site = [INLINED + 300, 9, INLINED + 298];
        (rows.row(site[0]).unwrap().number(site[1]).near()).location(site[2]);
        assert_eq!(rows.bytes, [0, 9, 13]);
        let of = |at: &mut Cursor<'_>| {
            let func = at.number();
            at.near();
            [func, at.location()]
        };
        let found = read(&rows).last_at(site[0] + 5, of);
        assert_eq!(found, Some((site[0], [site[1], site[2]])));
    }

    #[test]
    fn no_rows_have_none() {
        assert_eq!(read(&Writer::new()).last_at(7, Cursor::number), None);
    }
}
