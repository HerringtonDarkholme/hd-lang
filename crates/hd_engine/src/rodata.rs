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
        self.instantiate_with_rw(0, resolve_func)
    }

    /// Like [`Rodata::instantiate`], but when `rw_offset > 0` protects only the
    /// page-aligned prefix `[0..rw_offset)` as `Protect::ReadOnly` and leaves
    /// `[rw_offset..len)` as `Protect::ReadWrite` for writable static slots
    /// (ELF `RELRO` + `.data`/`.bss` split sharing one `RODATA_BASE` register).
    pub fn instantiate_with_rw(
        &self,
        rw_offset: usize,
        resolve_func: impl Fn(u32) -> Result<u64>,
    ) -> Result<MappedRodata> {
        let len = self.bytes.len();
        if len == 0 {
            if !self.fixups.is_empty() || rw_offset != 0 {
                return Err(Error::msg("rodata fixup offset out of bounds"));
            }
            return Ok(MappedRodata::default());
        }
        if rw_offset > len || (rw_offset > 0 && !rw_offset.is_multiple_of(crate::os::page_size())) {
            return Err(Error::msg("rodata rw_offset misaligned or out of bounds"));
        }
        let map = Map::reserve(len)?;
        map.open(0, len)?;
        let base = map.first();
        // SAFETY: `map` is freshly opened RW with at least `len` bytes and
        // uniquely owned by this function until returned.
        let buf = unsafe { std::slice::from_raw_parts_mut(base, len) };
        buf.copy_from_slice(&self.bytes);
        let base_addr = base as u64;
        for &Fixup { offset, target } in &self.fixups {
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
        let ro_len = if rw_offset > 0 { rw_offset } else { len };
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
