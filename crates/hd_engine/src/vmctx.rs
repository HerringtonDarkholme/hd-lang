//! Compact, cache-line-aligned VM context (`VmCtx`) for native-pointer
//! instances.
//!
//! Unlike linear-memory Wasm instances (which reserve `BELOW = 2 GiB` below an
//! 8 GiB or 262 GiB `Heap`), a native-pointer instance allocates only a small
//! buffer (~17 KiB + 16 bytes per global/table/import slot) rooted directly in
//! `r15` (x86-64) or `x28` (ARM64) at fixed positive offsets:
//!
//! ```text
//! vmctx + 0     ACTIVATION   (*mut Activation)
//! vmctx + 8     HOST_CALL    (call_host_native fn ptr)
//! vmctx + 16    EPOCH        (*const AtomicU64)
//! vmctx + 24    DEADLINE     (u64)
//! vmctx + 32    RAN          (u64, fuel counter)
//! vmctx + 40    REPLY_PTR    (*mut u8, host reply buffer)
//! vmctx + 48    REPLY_LEN    (u64, host reply byte length)
//! vmctx + 56    RODATA_BASE  (*const u8, read-only .rodata base)
//! vmctx + 64    COPY         (memmove wrapper)
//! vmctx + 72    FILL         (memset wrapper)
//! vmctx + 80    INSTANCE_ID  (u64, instance index in store)
//! vmctx + 88    RECORDS      (*mut u64, profile counters or 0)
//! vmctx + 1024  RESULTS      (16 KiB multi-value spill area)
//! vmctx + 17408 SLOTS        (globals, tables, imported functions: 16 B each)
//! vmctx + n     ENTRIES      (the functions that typed code calls by number:
//!                             8 B each, from a multiple of 4096)
//! vmctx + 256 MiB on         the parts of modules that share the context
//! ```
//!
//! A module that imports another's table, as each later input of a REPL session
//! does, shares that one's context, so that a call between the two is one of
//! the module's own. Its part holds its instance's number, its records and its
//! `.rodata` base, then its slots, at an offset that its code holds
//! (`layout::end`). Only a module whose table others can have gets a context with
//! the addresses for that, of which just the parts in use have memory.
//!
//! Prior art: V8's `IsolateData` (rooted in `kRootRegister`) and Wasmtime's
//! `VMContext` (compact per-instance buffer with known positive offsets).
//! Positive offsets let ARM64 load every hot slot in a single unsigned-offset
//! `ldr [x28, #imm]` and let x86-64 use 1-byte `disp8` encodings.
#![allow(unsafe_code)]

use std::alloc::{Layout as AllocLayout, alloc_zeroed, dealloc};
use std::ptr::{self, NonNull};

use crate::layout::{BESIDE_CONTEXT, CONTEXT};
use crate::os::Map;
use crate::{Error, OutOfMemory, Result};

/// Fixed positive byte offsets from `r15`/`x28` inside a [`VmCtx`].
pub const ACTIVATION: usize = 0;
pub const HOST_CALL: usize = 8;
pub const EPOCH: usize = 16;
pub const DEADLINE: usize = 24;
pub const RAN: usize = 32;
pub const REPLY_PTR: usize = 40;
pub const REPLY_LEN: usize = 48;
pub const RODATA_BASE: usize = 56;
pub const COPY: usize = 64;
pub const FILL: usize = 72;
pub const INSTANCE_ID: usize = 80;
pub const RECORDS: usize = 88;
pub const RESULTS: usize = 1024;
pub const RESULTS_SIZE: usize = crate::layout::RESULTS_SIZE.cast_unsigned() as usize;
/// First byte offset for per-module globals, tables, and imported functions.
pub const SLOTS_OFFSET: usize = RESULTS + RESULTS_SIZE;
/// Stride in bytes of each per-module slot (16 bytes for `v128` / pair alignment).
pub const SLOT_STRIDE: usize = 16;
/// The bytes of a function that typed code calls by number.
pub const TYPED_ENTRY: usize = crate::layout::TYPED_ENTRY.cast_unsigned() as usize;
/// What the place of the first of those is a multiple of.
pub const ENTRIES_ALIGN: usize = 4096;
/// Cache-line alignment of the `VmCtx` allocation.
pub const ALIGN: usize = 64;

const _: () = {
    use crate::layout;
    assert!(ACTIVATION == (layout::ACTIVATION - layout::STORE).cast_unsigned() as usize);
    assert!(HOST_CALL == (layout::HOST_CALL - layout::STORE).cast_unsigned() as usize);
    assert!(EPOCH == (layout::EPOCH - layout::STORE).cast_unsigned() as usize);
    assert!(DEADLINE == (layout::DEADLINE - layout::STORE).cast_unsigned() as usize);
    assert!(RAN == (layout::RAN - layout::STORE).cast_unsigned() as usize);
    assert!(REPLY_PTR == (layout::REPLY_PTR - layout::STORE).cast_unsigned() as usize);
    assert!(REPLY_LEN == (layout::REPLY_LEN - layout::STORE).cast_unsigned() as usize);
    assert!(RODATA_BASE == (layout::RODATA_BASE - layout::STORE).cast_unsigned() as usize);
    assert!(COPY == (layout::COPY - layout::STORE).cast_unsigned() as usize);
    assert!(FILL == (layout::FILL - layout::STORE).cast_unsigned() as usize);
    assert!(RESULTS == (layout::RESULTS - layout::STORE).cast_unsigned() as usize);
    assert!(SLOTS_OFFSET.is_multiple_of(SLOT_STRIDE));
    assert!(SLOTS_OFFSET.is_multiple_of(ALIGN));
};

/// Describes the positive byte offsets of a native-pointer module's globals,
/// tables, and imported functions inside its [`VmCtx`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VmCtxLayout {
    /// Where the module's part starts in another's context, or 0 in its own.
    pub from: usize,
    /// The places of the instance's number, its records and its `.rodata`.
    pub instance: usize,
    pub records: usize,
    pub rodata: usize,
    pub globals_offset: usize,
    pub globals_count: usize,
    pub tables_offset: usize,
    pub tables_count: usize,
    pub functions_offset: usize,
    pub functions_count: usize,
    /// The code addresses of the table that only typed code calls through
    /// (`Meta::typed`), eight bytes each.
    pub entries_offset: usize,
    pub total_size: usize,
}

impl VmCtxLayout {
    /// Computes the compact slot layout for a module with the given counts.
    ///
    /// The `typed` functions that code calls by number are in the context
    /// itself, so that a call loads the address in one instruction, as V8 loads
    /// a builtin from `IsolateData`. They start at a multiple of 4096, which
    /// arm64 adds in one instruction and which an edit seldom moves.
    ///
    /// Cost: O(1).
    #[must_use]
    pub fn new(
        globals: usize,
        tables: usize,
        imported_funcs: usize,
        typed: Option<usize>,
    ) -> Option<VmCtxLayout> {
        let own = VmCtxLayout {
            instance: INSTANCE_ID,
            records: RECORDS,
            rodata: RODATA_BASE,
            ..VmCtxLayout::default()
        };
        let layout = own.with_slots(SLOTS_OFFSET, globals, tables, imported_funcs, typed)?;
        (layout.total_size <= BESIDE_CONTEXT.cast_unsigned() as usize).then_some(layout)
    }

    /// The layout of a module with the given counts that shares another's
    /// context, where its part starts at `from` (`layout::end`).
    ///
    /// Cost: O(1).
    #[must_use]
    pub fn beside(
        from: usize,
        globals: usize,
        tables: usize,
        imported_funcs: usize,
    ) -> Option<VmCtxLayout> {
        let own = VmCtxLayout {
            from,
            instance: from,
            records: from + 8,
            rodata: from + SLOT_STRIDE,
            ..VmCtxLayout::default()
        };
        own.with_slots(
            from + 2 * SLOT_STRIDE,
            globals,
            tables,
            imported_funcs,
            None,
        )
    }

    fn with_slots(
        self,
        globals_offset: usize,
        globals: usize,
        tables: usize,
        imported_funcs: usize,
        typed: Option<usize>,
    ) -> Option<VmCtxLayout> {
        let tables_offset = globals_offset.checked_add(globals.checked_mul(SLOT_STRIDE)?)?;
        let functions_offset = tables_offset.checked_add(tables.checked_mul(SLOT_STRIDE)?)?;
        let raw_end = functions_offset.checked_add(imported_funcs.checked_mul(SLOT_STRIDE)?)?;
        let (entries_offset, raw_end) = match typed {
            Some(count) => {
                let from = raw_end.checked_next_multiple_of(ENTRIES_ALIGN)?;
                (from, from.checked_add(count.checked_mul(TYPED_ENTRY)?)?)
            }
            None => (raw_end, raw_end),
        };
        let total_size = raw_end.checked_next_multiple_of(ALIGN)?;
        isize::try_from(total_size).is_ok().then_some(VmCtxLayout {
            globals_offset,
            globals_count: globals,
            tables_offset,
            tables_count: tables,
            functions_offset,
            functions_count: imported_funcs,
            entries_offset,
            total_size,
            ..self
        })
    }

    /// Byte offset of global `index` (value, or `*mut u8` address if imported).
    #[must_use]
    pub fn global_offset(&self, index: usize) -> usize {
        debug_assert!(index < self.globals_count);
        self.globals_offset + index * SLOT_STRIDE
    }

    /// Byte offset of table `index` (`[entries_ptr: u64, length: u64]`).
    #[must_use]
    pub fn table_offset(&self, index: usize) -> usize {
        debug_assert!(index < self.tables_count);
        self.tables_offset + index * SLOT_STRIDE
    }

    /// Byte offset of imported function `index` (`[code_ptr: u64, link_id: u64]`).
    #[must_use]
    pub fn function_offset(&self, index: usize) -> usize {
        debug_assert!(index < self.functions_count);
        self.functions_offset + index * SLOT_STRIDE
    }

    /// Total allocated byte size of a [`VmCtx`] with this layout.
    #[must_use]
    pub fn total_size(&self) -> usize {
        self.total_size.max(SLOTS_OFFSET)
    }
}

/// Compact VM context of one native-pointer instance, and of those whose modules
/// share it.
pub struct VmCtx {
    ptr: NonNull<u8>,
    layout: AllocLayout,
    /// The addresses, if other modules may share them.
    map: Option<Map>,
}

// SAFETY: the buffer is uniquely owned by this `VmCtx` and accessed only while
// its owning `Store` is borrowed.
unsafe impl Send for VmCtx {}
// SAFETY: shared references do not mutate the buffer.
unsafe impl Sync for VmCtx {}

impl VmCtx {
    /// Allocates a zero-initialized, 64-byte-aligned `VmCtx` of at least `size`
    /// bytes (and at least [`SLOTS_OFFSET`]).
    ///
    /// Cost: O(size) zeroed heap allocation (no OS `mmap` / `BELOW` guard).
    pub fn new(size: usize) -> Result<VmCtx> {
        let size = size
            .max(SLOTS_OFFSET)
            .checked_next_multiple_of(ALIGN)
            .ok_or_else(|| Error::msg("VmCtx size overflow"))?;
        let layout = AllocLayout::from_size_align(size, ALIGN)
            .map_err(|_| Error::msg("invalid VmCtx layout"))?;
        // SAFETY: `layout.size() >= SLOTS_OFFSET > 0`.
        let raw = unsafe { alloc_zeroed(layout) };
        let ptr = NonNull::new(raw).ok_or_else(|| OutOfMemory::new(size))?;
        Ok(VmCtx {
            ptr,
            layout,
            map: None,
        })
    }

    /// A `VmCtx` of `size` bytes with room for those of other modules.
    ///
    /// Cost: O(size), and addresses alone for the room.
    pub fn with_room(size: usize) -> Result<VmCtx> {
        let room = CONTEXT.cast_unsigned() as usize;
        let layout = AllocLayout::from_size_align(room, ALIGN)
            .map_err(|_| Error::msg("invalid VmCtx layout"))?;
        let map = Map::reserve(room)?;
        map.open(0, size)?;
        let ptr = NonNull::new(map.first()).ok_or_else(|| OutOfMemory::new(room))?;
        Ok(VmCtx {
            ptr,
            layout,
            map: Some(map),
        })
    }

    /// Takes the part of another module.
    pub fn open(&self, part: &VmCtxLayout) -> Result<()> {
        let map = self.map.as_ref();
        let map = map.ok_or_else(|| Error::msg("a context that no other module may share"))?;
        map.open(part.from, part.total_size - part.from)
    }

    /// Allocates a `VmCtx` sized for `layout`.
    pub fn for_layout(layout: &VmCtxLayout) -> Result<VmCtx> {
        VmCtx::new(layout.total_size())
    }

    /// Base address passed in `r15` (x86-64) or `x28` (ARM64).
    #[must_use]
    pub fn as_ptr(&self) -> *mut u8 {
        self.ptr.as_ptr()
    }

    /// Allocated size in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.layout.size()
    }

    /// Always false (`len() >= SLOTS_OFFSET`).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Pointer to the `u64` slot at `offset`.
    #[must_use]
    pub fn field(&self, offset: usize) -> *mut u64 {
        assert!(
            offset.is_multiple_of(8) && offset.checked_add(8).is_some_and(|end| end <= self.len()),
            "VmCtx field offset {offset} out of bounds (len={})",
            self.len()
        );
        // SAFETY: bounds and alignment verified above.
        unsafe { self.ptr.as_ptr().add(offset).cast() }
    }

    /// Pointer to the byte slot at `offset`.
    #[must_use]
    pub fn slot(&self, offset: usize) -> *mut u8 {
        assert!(
            offset < self.len(),
            "VmCtx slot offset {offset} out of bounds (len={})",
            self.len()
        );
        // SAFETY: bounds verified above.
        unsafe { self.ptr.as_ptr().add(offset) }
    }

    /// Writes `value` into the `u64` slot at `offset`.
    pub fn set(&self, offset: usize, value: u64) {
        // SAFETY: `field` checks bounds and alignment; store owns exclusive access.
        unsafe { self.field(offset).write(value) };
    }

    /// Writes `values` into the `u64` slots from `offset` on.
    pub fn set_all(&self, offset: usize, values: &[u64]) {
        let Some(last) = values.len().checked_sub(1) else {
            return;
        };
        let _ = self.field(offset + 8 * last);
        // SAFETY: `field` checks the bounds and alignment of the first and the
        // last; store owns exclusive access, and `values` is not of the context.
        unsafe { ptr::copy_nonoverlapping(values.as_ptr(), self.field(offset), values.len()) };
    }

    /// Reads the `u64` slot at `offset`.
    #[must_use]
    pub fn get(&self, offset: usize) -> u64 {
        // SAFETY: `field` checks bounds and alignment; store owns access.
        unsafe { self.field(offset).read() }
    }
}

impl Drop for VmCtx {
    fn drop(&mut self) {
        if self.map.is_some() {
            return;
        }
        // SAFETY: `self.ptr` was allocated with `self.layout` by `alloc_zeroed`.
        unsafe { dealloc(self.ptr.as_ptr(), self.layout) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Engine, Fixup, FixupTarget, Instance, Module, NativeModuleSpec, Rodata, Store};

    #[test]
    fn vmctx_is_compact_aligned_and_zeroed() -> Result<()> {
        let layout = VmCtxLayout::new(4, 2, 3, None).expect("valid layout");
        assert_eq!(layout.globals_offset, SLOTS_OFFSET);
        assert_eq!(layout.global_offset(3), SLOTS_OFFSET + 48);
        assert_eq!(layout.tables_offset, SLOTS_OFFSET + 64);
        assert_eq!(layout.functions_offset, SLOTS_OFFSET + 96);
        assert!(layout.total_size() < 64 << 10, "VmCtx must stay compact");
        let typed = VmCtxLayout::new(4, 1, 3, Some(5)).expect("valid layout");
        assert_eq!(typed.entries_offset, 5 * ENTRIES_ALIGN);
        assert_eq!(typed.total_size(), 5 * ENTRIES_ALIGN + ALIGN);

        let ctx = VmCtx::for_layout(&layout)?;
        assert_eq!((ctx.as_ptr() as usize) % ALIGN, 0);
        assert_eq!(ctx.len(), layout.total_size());

        // Every fixed store slot starts zeroed and round-trips cleanly.
        for (i, &off) in [
            ACTIVATION,
            HOST_CALL,
            EPOCH,
            DEADLINE,
            RAN,
            REPLY_PTR,
            REPLY_LEN,
            RODATA_BASE,
            COPY,
            FILL,
            INSTANCE_ID,
            RECORDS,
            RESULTS,
            layout.global_offset(0),
            layout.table_offset(0),
            layout.function_offset(0),
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(ctx.get(off), 0);
            let sentinel = 0xCAFE_0000_0000_0000u64 | (i as u64);
            ctx.set(off, sentinel);
            assert_eq!(ctx.get(off), sentinel);
        }
        Ok(())
    }

    #[test]
    fn native_module_instantiation_allocates_zero_heaps() -> Result<()> {
        let engine = Engine::default();
        let mut bytes = vec![0u8; 32];
        bytes[0..8].copy_from_slice(b"hdnative");
        let rodata = Rodata {
            bytes: bytes.into_boxed_slice(),
            fixups: Box::from([
                Fixup {
                    offset: 16,
                    target: FixupTarget::Rodata(0),
                },
                Fixup {
                    offset: 24,
                    target: FixupTarget::Func(0),
                },
            ]),
        };
        // Minimal 4-byte code placeholder (not executed in this layout test).
        let spec = NativeModuleSpec {
            image: vec![0u8; 16],
            text: 16,
            funcs: vec![0],
            entries: Vec::new(),
            traps: Box::default(),
            rodata,
            known: Vec::new(),
            imports: Vec::new(),
            tables: Vec::new(),
            globals: Vec::new(),
            exports: Vec::new(),
            start: None,
        };
        // SAFETY: machine code is not invoked by this instantiation test.
        let module = unsafe { Module::from_native(&engine, spec)? };
        let mut store = Store::new(&engine, ());
        let instance = Instance::new(&mut store, &module, &[])?;

        // Zero linear-memory Heaps / BELOW reservations were created!
        assert_eq!(store.0.core.heaps.len(), 0);
        assert_eq!(store.0.core.vmctxs.len(), 1);
        assert!(store.0.core.vmctxs[0].len() < 64 << 10);

        let vmctx_ptr = instance.vmctx_ptr(&store).expect("native vmctx");
        let rodata_base = instance.rodata_base(&store).expect("native rodata");
        assert!(!vmctx_ptr.is_null());
        assert!(!rodata_base.is_null());
        assert_eq!(store.0.core.vmctxs[0].get(RODATA_BASE), rodata_base as u64);

        // Verify both Rodata and Func 64-bit fixups were patched accurately.
        // SAFETY: `rodata_base` is a live read-only 32-byte mapping.
        let patched_rodata_ptr = unsafe { rodata_base.add(16).cast::<u64>().read_unaligned() };
        // SAFETY: `rodata_base` is a live read-only 32-byte mapping.
        let patched_func_ptr = unsafe { rodata_base.add(24).cast::<u64>().read_unaligned() };
        assert_eq!(patched_rodata_ptr, rodata_base as u64);
        assert_eq!(patched_func_ptr, module.0.function(0) as u64);
        Ok(())
    }
}
