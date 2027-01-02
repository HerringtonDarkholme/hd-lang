//! Immutable `.rodata` sections and load-time 64-bit pointer fixups for
//! native-pointer modules.
//!
//! Prior art: ELF `R_X86_64_64` / `R_AARCH64_ABS64` dynamic relocations applied
//! once before `RELRO` (`mprotect(PROT_READ)`), keeping `.rodata` position-
//! independent even when machine code lives in a distant `MAP_JIT` region on
//! macOS ARM64.
//!
//! Cost: O(bytes + fixups) once per instantiation; zero runtime overhead once
//! `rodata_base` is stored in [`crate::VmCtx`].
#![allow(unsafe_code)]

use std::sync::Arc;

use crate::os::{Map, Protect, Segments};
use crate::{Error, Result};

/// Target of a load-time 64-bit pointer fixup inside a native-pointer module's
/// `.rodata` section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FixupTarget {
    /// Writes `rodata_base + target_offset` as a little-endian `u64`.
    Rodata(u32),
    /// Writes the live 64-bit machine-code address of function `func_idx` as a
    /// little-endian `u64`.
    Func(u32),
}

/// One 64-bit pointer fixup at byte offset `offset` within `.rodata`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Fixup {
    pub offset: u32,
    pub target: FixupTarget,
}

/// Immutable static bytes and load-time 64-bit pointer fixups owned by a
/// native-pointer [`crate::Module`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rodata {
    pub bytes: Box<[u8]>,
    pub fixups: Box<[Fixup]>,
}

impl Rodata {
    /// Allocates a page-aligned mapping for these bytes, applies every 64-bit
    /// fixup in one O(fixups) linear pass, and marks the pages read-only
    /// (`Protect::ReadOnly`).
    pub fn instantiate(&self, resolve_func: impl Fn(u32) -> Result<u64>) -> Result<MappedRodata> {
        let (shape, fixups) = self.shape()?;
        shape.instantiate(&self.bytes, fixups.iter().copied(), resolve_func)
    }

    /// The shape of data that is its bytes alone.
    pub(crate) fn shape(&self) -> Result<(Shape, &[Fixup])> {
        let size = u32::try_from(self.bytes.len())?;
        let shape = Shape {
            size,
            writable: 0,
            parts: Box::from([(0, size)]),
        };
        Ok((shape, &self.fixups))
    }
}

/// How a program's static data lies in memory, which starts as zeros: a program
/// has only the bytes of its `parts`, one after the other. So the zeros between its
/// read-only data and the writable one, which starts at a multiple of the largest
/// page that a system has, take no room in an image, and no memory. It is what
/// the program headers of an ELF file say (`p_vaddr`, `p_filesz`, `p_memsz`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Shape {
    pub size: u32,
    /// Where the part starts that the program writes, or 0 if it writes none.
    pub writable: u32,
    /// Where each part starts in the data, and its length.
    pub parts: Box<[(u32, u32)]>,
}

impl Shape {
    /// Maps the data whose parts have `bytes`, applies the fixups, and marks the
    /// pages before the writable part read-only.
    ///
    /// cost: a copy of `bytes` and a step a fixup; only the pages that hold
    /// either are written.
    pub fn instantiate(
        &self,
        bytes: &[u8],
        fixups: impl IntoIterator<Item = Fixup>,
        resolve_func: impl Fn(u32) -> Result<u64>,
    ) -> Result<MappedRodata> {
        let (len, writable) = (self.size as usize, self.writable as usize);
        if len == 0 {
            if fixups.into_iter().next().is_some() || writable != 0 {
                return Err(Error::msg("rodata fixup offset out of bounds"));
            }
            return Ok(MappedRodata::default());
        }
        if writable > len || !writable.is_multiple_of(crate::os::page_size()) {
            return Err(Error::msg("rodata rw_offset misaligned or out of bounds"));
        }
        let map = Map::reserve(len)?;
        map.open(0, len)?;
        let base = map.first();
        // SAFETY: `map` is freshly opened RW with at least `len` bytes and
        // uniquely owned by this function until returned.
        let buf = unsafe { std::slice::from_raw_parts_mut(base, len) };
        let mut bytes = bytes;
        for &(at, size) in &self.parts {
            let (at, size) = (at as usize, size as usize);
            let to = buf.get_mut(at..).and_then(|buf| buf.get_mut(..size));
            let (Some(to), Some((part, rest))) = (to, bytes.split_at_checked(size)) else {
                return Err(Error::msg("rodata part out of bounds"));
            };
            to.copy_from_slice(part);
            bytes = rest;
        }
        let base_addr = base as u64;
        for Fixup { offset, target } in fixups {
            let start = offset as usize;
            let end = start
                .checked_add(size_of::<u64>())
                .filter(|&end| end <= len)
                .ok_or_else(|| Error::msg("rodata fixup offset out of bounds"))?;
            let value = match target {
                FixupTarget::Rodata(target_off) => {
                    if target_off as usize > len {
                        return Err(Error::msg("rodata fixup target out of bounds"));
                    }
                    base_addr.wrapping_add(u64::from(target_off))
                }
                FixupTarget::Func(func_idx) => resolve_func(func_idx)?,
            };
            buf[start..end].copy_from_slice(&value.to_le_bytes());
        }
        let ro_len = if writable > 0 { writable } else { len };
        map.protect(0, ro_len, Protect::ReadOnly)?;
        Ok(MappedRodata {
            map: Some(map),
            len,
            segments: Arc::default(),
        })
    }
}

/// An instantiated, read-only (`PROT_READ` / `PAGE_READONLY`) `.rodata` mapping
/// with all 64-bit pointer fixups applied.
#[derive(Default)]
pub struct MappedRodata {
    map: Option<Map>,
    len: usize,
    /// The memory that the program has from the system, which its threads share
    /// as they do its writable static tail.
    pub(crate) segments: Arc<Segments>,
}

impl MappedRodata {
    /// Base address of the read-only `.rodata` mapping, or null if empty.
    #[must_use]
    pub fn base(&self) -> *const u8 {
        self.map
            .as_ref()
            .map_or(std::ptr::null(), |map| map.first().cast_const())
    }

    /// Length in bytes of the logical `.rodata` payload.
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether the `.rodata` payload is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Read-only view of the patched `.rodata` bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        match &self.map {
            None => &[],
            // SAFETY: the mapping is live and read-only for `self.len` bytes.
            Some(map) => unsafe { std::slice::from_raw_parts(map.first().cast_const(), self.len) },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WRITABLE: u32 = 64 << 10;

    fn shape(size: u32, writable: u32, parts: &[(u32, u32)]) -> Shape {
        Shape {
            size,
            writable,
            parts: Box::from(parts),
        }
    }

    #[test]
    fn a_program_has_only_the_parts_of_its_data() -> Result<()> {
        let data = shape(WRITABLE + 32, WRITABLE, &[(8, 3), (WRITABLE, 2)]);
        let fixups = [
            Fixup {
                offset: 16,
                target: FixupTarget::Rodata(WRITABLE),
            },
            Fixup {
                offset: WRITABLE + 24,
                target: FixupTarget::Func(5),
            },
        ];
        let map = data.instantiate(b"abcde", fixups, |func| Ok(u64::from(func) << 8))?;
        let base = map.base() as u64;
        let mut want = vec![0; WRITABLE as usize + 32];
        want[8..11].copy_from_slice(b"abc");
        want[16..24].copy_from_slice(&(base + u64::from(WRITABLE)).to_le_bytes());
        let (_, tail) = want.split_at_mut(WRITABLE as usize);
        tail[..2].copy_from_slice(b"de");
        tail[24..].copy_from_slice(&0x500_u64.to_le_bytes());
        assert!(map.as_bytes() == want);
        // SAFETY: the last words of the mapping are its writable part, which no
        // reference reaches here.
        unsafe { map.base().cast_mut().add(want.len() - 1).write(1) };
        assert_eq!(map.as_bytes().last(), Some(&1));
        Ok(())
    }

    #[test]
    fn data_whose_parts_do_not_fit_is_refused() {
        let refused = |shape: &Shape, bytes: &[u8]| {
            let map = shape.instantiate(bytes, [], |_| Ok(0));
            map.err().expect("refused").to_string()
        };
        let part = "rodata part out of bounds";
        assert_eq!(refused(&shape(8, 0, &[(6, 3)]), b"abc"), part);
        assert_eq!(refused(&shape(8, 0, &[(9, 0)]), b""), part);
        assert_eq!(refused(&shape(8, 0, &[(0, 4)]), b"abc"), part);
        assert_eq!(refused(&shape(8, 0, &[(u32::MAX, u32::MAX)]), b"abc"), part);
        let writable = "rodata rw_offset misaligned or out of bounds";
        assert_eq!(refused(&shape(8, WRITABLE, &[]), b""), writable);
        assert_eq!(refused(&shape(WRITABLE, 8, &[]), b""), writable);
    }
}
