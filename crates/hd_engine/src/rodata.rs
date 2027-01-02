//! The static data of a program for the system's memory.
//!
//! What never changes stays in the mapping of the module's image, before the code,
//! which names it by how far it is from there. So all instances and threads share
//! one copy, and no code reads where it is. Its addresses are written once, as the
//! module is loaded: ELF's `RELATIVE` relocations in `.data.rel.ro` before `RELRO`.
//! What the program writes is in a mapping of each instance's own ([`Statics`]),
//! which its threads share, and code counts from `VmCtxLayout::rodata` to it.
//!
//! Cost: a step a fixup, and a copy of the writable bytes an instance.
#![allow(unsafe_code)]

use std::sync::Arc;

use crate::os::{Map, Segments};
use crate::{Error, Result};

/// Target of a load-time 64-bit pointer fixup inside a native-pointer module's
/// static data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FixupTarget {
    /// The address of the static data at this offset.
    Rodata(u32),
    /// The live 64-bit machine-code address of this function.
    Func(u32),
}

/// One 64-bit pointer fixup at byte offset `offset` within the static data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Fixup {
    pub offset: u32,
    pub target: FixupTarget,
}

/// Static data that no code writes, and its 64-bit pointer fixups, of a
/// [`crate::NativeModuleSpec`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rodata {
    pub bytes: Box<[u8]>,
    pub fixups: Box<[Fixup]>,
}

/// How a program's static data lies: an image has the bytes of the constant part,
/// then those of the `parts` of the writable one, which starts as zeros, as what the
/// program headers of an ELF file say (`p_filesz`, `p_memsz`). Offsets count through
/// both.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Shape {
    /// Where the writable part starts, a multiple of 16, and where all ends: where
    /// the constant part does if there is no other.
    writable: u32,
    size: u32,
    /// Where each part of the writable data starts, and its length.
    parts: Box<[(u32, u32)]>,
}

/// How many bytes an address is.
const ADDRESS: u32 = size_of::<u64>() as u32;

fn wrong<T>(what: &str) -> Result<T> {
    Err(Error::msg(format!("static data {what} out of bounds")))
}

impl Shape {
    /// Refuses what no image of hd's link has.
    pub fn new(writable: u32, size: u32, parts: Vec<(u32, u32)>) -> Result<Shape> {
        if writable > size || (writable < size && !writable.is_multiple_of(16)) {
            return wrong("with a writable part");
        }
        let within = |&(at, length): &(u32, u32)| {
            at >= writable && at.checked_add(length).is_some_and(|end| end <= size)
        };
        if !parts.iter().all(within) {
            return wrong("part");
        }
        Ok(Shape {
            writable,
            size,
            parts: parts.into(),
        })
    }

    /// Those of `fixups` that are in the constant part, or else the others. Each is
    /// checked as it is used, and none is listed: an image of a megabyte has thousands.
    fn fixups(
        &self,
        fixups: impl Iterator<Item = Fixup>,
        is_constant: bool,
    ) -> impl Iterator<Item = Result<Fixup>> {
        let Shape { writable, size, .. } = *self;
        // What is of no instance names nothing of one.
        let end = if is_constant { writable } else { size };
        (fixups.filter(move |fixup| (fixup.offset < writable) == is_constant)).map(move |fixup| {
            let known = match fixup.target {
                FixupTarget::Rodata(to) => to < end || to == end && end == size,
                FixupTarget::Func(_) => true,
            };
            if known && (fixup.offset.checked_add(ADDRESS)).is_some_and(|at| at <= end) {
                Ok(fixup)
            } else {
                wrong("fixup")
            }
        })
    }

    /// The shape of `data`.
    pub fn of(data: &Rodata) -> Result<Shape> {
        let size = u32::try_from(data.bytes.len())?;
        Shape::new(size, size, Vec::new())
    }

    /// How many bytes never change, which are the first.
    pub fn constant(&self) -> usize {
        self.writable as usize
    }

    /// How many bytes an image has.
    pub fn stored(&self) -> usize {
        let parts = self.parts.iter().map(|&(_, length)| length as usize);
        self.constant() + parts.sum::<usize>()
    }

    /// Writes the addresses into the constant part `data`, which is at `base`.
    pub fn settle(
        &self,
        data: &mut [u8],
        base: u64,
        fixups: impl Iterator<Item = Fixup>,
        function: impl Fn(u32) -> Result<u64>,
    ) -> Result<()> {
        for fixup in self.fixups(fixups, true) {
            let Fixup { offset, target } = fixup?;
            let address = match target {
                FixupTarget::Rodata(to) => base + u64::from(to),
                FixupTarget::Func(number) => function(number)?,
            };
            data[offset as usize..][..8].copy_from_slice(&address.to_le_bytes());
        }
        Ok(())
    }

    /// Takes the addresses out of `data` again, for an image that is the same in each
    /// process.
    #[cfg(feature = "compiler")]
    pub fn unsettle(&self, data: &mut [u8], fixups: impl Iterator<Item = Fixup>) -> Result<()> {
        for fixup in self.fixups(fixups, true) {
            let Fixup { offset, target } = fixup?;
            let (FixupTarget::Rodata(number) | FixupTarget::Func(number)) = target;
            data[offset as usize..][..8].copy_from_slice(&u64::from(number).to_le_bytes());
        }
        Ok(())
    }

    /// The data of a new instance of a module whose image has `bytes`, the first of
    /// them at `constant`.
    ///
    /// cost: only the pages of the writable part that hold bytes or an address are
    /// written.
    pub fn instantiate(
        &self,
        bytes: &[u8],
        constant: u64,
        fixups: impl Iterator<Item = Fixup>,
        function: impl Fn(u32) -> Result<u64>,
    ) -> Result<Statics> {
        let mut data = Statics {
            constant,
            base: constant,
            writable: u64::from(self.writable),
            map: None,
            segments: Arc::default(),
        };
        let length = (self.size - self.writable) as usize;
        if length == 0 {
            return Ok(data);
        }
        let map = Map::reserve_low(length)?;
        map.open(0, length)?;
        data.base = (map.first() as u64).wrapping_sub(data.writable);
        // SAFETY: the mapping has as many bytes, to read and write, and nothing else
        // has it yet.
        let to = unsafe { std::slice::from_raw_parts_mut(map.first(), length) };
        let at = |offset: u32| (offset - self.writable) as usize;
        let mut from = (bytes.get(self.constant()..)).ok_or_else(crate::compile::program::cut)?;
        for &(offset, size) in &self.parts {
            let part = from.split_off(..size as usize);
            let part = part.ok_or_else(crate::compile::program::cut)?;
            to[at(offset)..][..part.len()].copy_from_slice(part);
        }
        for fixup in self.fixups(fixups, false) {
            let Fixup { offset, target } = fixup?;
            let address = match target {
                FixupTarget::Rodata(to) => data.address(to),
                FixupTarget::Func(number) => function(number)?,
            };
            to[at(offset)..][..8].copy_from_slice(&address.to_le_bytes());
        }
        data.map = Some(map);
        Ok(data)
    }
}

/// The static data of an instance, which its threads share.
pub struct Statics {
    /// Where the constant part is, in the module's mapping.
    constant: u64,
    /// What an offset in the writable part adds to: the place of the constant part
    /// if there is no other.
    base: u64,
    writable: u64,
    /// The writable part.
    map: Option<Map>,
    /// The memory that the program has from the system, which its threads share
    /// too.
    pub(crate) segments: Arc<Segments>,
}

impl Statics {
    /// What code adds an offset in the writable part to, or in the constant one of
    /// a program that has no other.
    #[must_use]
    pub fn base(&self) -> u64 {
        self.base
    }

    /// The address of the data at `offset`.
    #[must_use]
    pub fn address(&self, offset: u32) -> u64 {
        let offset = u64::from(offset);
        let base = if offset < self.writable {
            self.constant
        } else {
            self.base
        };
        base.wrapping_add(offset)
    }

    /// Whether the program writes some of it.
    #[must_use]
    pub fn is_written(&self) -> bool {
        self.map.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixup(offset: u32, target: FixupTarget) -> Fixup {
        Fixup { offset, target }
    }

    /// The code of a function in these tests.
    #[expect(clippy::unnecessary_wraps, reason = "as `Inner::function_addr`")]
    fn function(number: u32) -> Result<u64> {
        Ok(u64::from(number) << 8)
    }

    #[test]
    fn an_instance_has_only_what_the_program_writes() -> Result<()> {
        let fixups = [
            fixup(8, FixupTarget::Rodata(3)),
            fixup(16, FixupTarget::Func(7)),
            fixup(64, FixupTarget::Rodata(4)),
            fixup(72, FixupTarget::Rodata(64)),
            fixup(80, FixupTarget::Func(5)),
            fixup(88, FixupTarget::Rodata(96)),
        ];
        let shape = Shape::new(32, 96, vec![(32, 1), (40, 3)])?;
        assert_eq!((shape.constant(), shape.stored()), (32, 36));
        let mut image = [1; 36];
        image[32..].copy_from_slice(b"abcd");
        let at = image.as_ptr() as u64;
        shape.settle(&mut image[..32], at, fixups.into_iter(), function)?;
        let mut constant = [1; 32];
        constant[8..16].copy_from_slice(&(at + 3).to_le_bytes());
        constant[16..24].copy_from_slice(&0x700_u64.to_le_bytes());
        assert_eq!(image[..32], constant);

        let data = shape.instantiate(&image, at, fixups.into_iter(), function)?;
        assert!(data.is_written());
        assert_eq!(data.address(31), at + 31);
        let first = data.address(32);
        assert_eq!(first, data.base().wrapping_add(32));
        // SAFETY: the writable part has as many bytes.
        let written = unsafe { std::slice::from_raw_parts_mut(first as *mut u8, 64) };
        let mut want = [0; 64];
        want[0] = b'a';
        want[8..11].copy_from_slice(b"bcd");
        let addresses = [at + 4, first + 32, 0x500, first + 64];
        want[32..].copy_from_slice(addresses.map(u64::to_le_bytes).as_flattened());
        assert_eq!(*written, want);
        written[63] = 1;
        Ok(())
    }

    #[test]
    fn data_without_a_writable_part_is_the_modules() -> Result<()> {
        let data = Rodata {
            bytes: Box::from([0; 16]),
            fixups: Box::from([fixup(8, FixupTarget::Rodata(16))]),
        };
        let fixups = data.fixups.iter().copied();
        let data = Shape::of(&data)?.instantiate(&data.bytes, 1 << 20, fixups, function)?;
        assert!(!data.is_written());
        assert_eq!((data.base(), data.address(16)), (1 << 20, (1 << 20) + 16));
        Ok(())
    }

    #[test]
    fn data_that_does_not_fit_is_refused() {
        let refused = |writable, size, part| {
            let shape = Shape::new(writable, size, Vec::from_iter(part));
            shape.expect_err("refused").to_string()
        };
        let what = |what: &str| format!("static data {what} out of bounds");
        let writable = what("with a writable part");
        assert_eq!(refused(32, 16, None), writable);
        assert_eq!(refused(24, 64, None), writable);
        let part = what("part");
        assert_eq!(refused(16, 64, Some((8, 8))), part);
        assert_eq!(refused(16, 64, Some((60, 5))), part);
        assert_eq!(refused(16, 64, Some((32, u32::MAX))), part);
        // A constant names nothing that an instance has.
        for (offset, to) in [(0, 16), (12, 0), (16, 65), (57, 0), (u32::MAX, 0)] {
            let fixups = || [fixup(offset, FixupTarget::Rodata(to))].into_iter();
            let shape = Shape::new(16, 64, vec![]).expect("it fits");
            let settled = shape.settle(&mut [0; 16], 0, fixups(), function);
            let made = shape.instantiate(&[0; 16], 0, fixups(), function);
            let error = settled.and(made.map(drop)).expect_err("refused");
            assert_eq!(error.to_string(), what("fixup"));
        }
        let missing = Shape::new(16, 64, vec![(16, 8)]).expect("it fits");
        let made = missing.instantiate(&[0; 23], 0, std::iter::empty(), function);
        assert!(made.is_err());
    }
}
