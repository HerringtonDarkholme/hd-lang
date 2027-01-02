//! An instance of a module, and what it exports.
#![allow(unsafe_code)]

use std::sync::Arc;

use crate::call::{HostFunc, Place, Run};
use crate::code::Module;
use crate::compile::meta::{self, Constant, Step};
use crate::layout::{TYPED_ENTRY, is_beside};
use crate::memory::{Heap, SharedMemory, WASM_PAGE};
use crate::store::{
    AsContext, AsContextMut, ContextBacking, Core, Entry, GlobalData, Inner, InstanceData, Link,
    TableData,
};
use crate::types::{GlobalType, MemoryType, Ref, TableType, Val, ValType};
use crate::vmctx::{self, VmCtx};
use crate::{Error, Func, Result, Trap, TypedFunc, WasmParams, WasmResults};

/// Something that an instance has, or takes.
#[derive(Clone, Debug)]
pub enum Extern {
    Func(Func),
    Global(Global),
    Table(Table),
    Memory(Memory),
    SharedMemory(SharedMemory),
}

macro_rules! externs {
    ($($name:ident $into:ident;)*) => {
        impl Extern {
            $(#[must_use]
            pub fn $into(self) -> Option<$name> {
                match self {
                    Extern::$name(it) => Some(it),
                    _ => None,
                }
            })*
        }
        $(impl From<$name> for Extern {
            fn from(it: $name) -> Extern {
                Extern::$name(it)
            }
        })*
    };
}

externs! {
    Func into_func;
    Global into_global;
    Table into_table;
    Memory into_memory;
    SharedMemory into_shared_memory;
}

/// An export and its name.
pub struct Export<'a> {
    name: &'a str,
    value: Extern,
}

impl<'a> Export<'a> {
    #[must_use]
    pub fn name(&self) -> &'a str {
        self.name
    }

    #[must_use]
    pub fn into_global(self) -> Option<Global> {
        self.value.into_global()
    }

    #[must_use]
    pub fn into_func(self) -> Option<Func> {
        self.value.into_func()
    }
}

/// A memory of a store.
#[derive(Clone, Copy, Debug)]
pub struct Memory {
    store: u64,
    heap: u32,
}

/// An access of a memory past its end.
#[derive(Debug)]
pub struct MemoryAccessError(());

impl std::fmt::Display for MemoryAccessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("out of bounds memory access")
    }
}

impl std::error::Error for MemoryAccessError {}

impl Memory {
    #[expect(
        clippy::needless_pass_by_value,
        reason = "a caller has no use for it after"
    )]
    pub fn new(mut store: impl AsContextMut, ty: MemoryType) -> Result<Memory> {
        let core = &mut store.as_context_mut().0.core;
        if ty.is_shared() {
            return Err(Error::msg("a shared memory is a `SharedMemory`"));
        }
        let heap = core.add_heap(Heap::new(&ty)?)?;
        Ok(Memory {
            store: core.id,
            heap,
        })
    }

    fn heap(self, core: &Core) -> &Heap {
        assert_eq!(
            self.store, core.id,
            "a memory was used with another store than its own"
        );
        &core.heaps[self.heap as usize]
    }

    pub fn ty(&self, store: impl AsContext) -> MemoryType {
        self.heap(&store.as_context().0.core).ty.clone()
    }

    #[must_use]
    pub fn data<'a, T: 'static>(&self, store: impl Into<crate::StoreContext<'a, T>>) -> &'a [u8] {
        self.heap(&store.into().0.core).bytes()
    }

    pub fn data_mut<'a, T: 'static>(
        &self,
        store: impl Into<crate::StoreContextMut<'a, T>>,
    ) -> &'a mut [u8] {
        self.heap(&store.into().0.core).bytes_mut()
    }

    pub fn data_ptr(&self, store: impl AsContext) -> *mut u8 {
        self.heap(&store.as_context().0.core).address()
    }

    pub fn data_size(&self, store: impl AsContext) -> usize {
        self.heap(&store.as_context().0.core).length()
    }

    /// The number of pages.
    pub fn size(&self, store: impl AsContext) -> u64 {
        self.data_size(store) as u64 / WASM_PAGE
    }

    /// Adds pages, and says how many there were.
    pub fn grow(&self, mut store: impl AsContextMut, pages: u64) -> Result<u64> {
        let heap = self.heap(&store.as_context_mut().0.core);
        heap.grow(pages)
            .ok_or_else(|| Error::msg("failed to grow memory"))
    }

    pub fn read(
        &self,
        store: impl AsContext,
        at: usize,
        to: &mut [u8],
    ) -> Result<(), MemoryAccessError> {
        let bytes = self.heap(&store.as_context().0.core).bytes();
        let from = at.checked_add(to.len()).and_then(|end| bytes.get(at..end));
        to.copy_from_slice(from.ok_or(MemoryAccessError(()))?);
        Ok(())
    }

    pub fn write(
        &self,
        mut store: impl AsContextMut,
        at: usize,
        from: &[u8],
    ) -> Result<(), MemoryAccessError> {
        let heap = self.heap(&store.as_context_mut().0.core);
        heap.write(at as u64, from)
            .map_err(|_| MemoryAccessError(()))
    }
}

/// A global of a store.
#[derive(Clone, Copy, Debug)]
pub struct Global {
    store: u64,
    place: GlobalPlace,
}

#[derive(Clone, Copy, Debug)]
enum GlobalPlace {
    Own { instance: u32, global: u32 },
    Host(u32),
}

/// # Safety
/// `place` is of a global of type `ty`.
unsafe fn read(ty: ValType, place: *const u8) -> u128 {
    // SAFETY: the caller's promise.
    unsafe {
        match ty {
            ValType::I32 | ValType::F32 => place.cast::<u32>().read().into(),
            ValType::I64 | ValType::F64 => place.cast::<u64>().read().into(),
            ValType::V128 => place.cast::<u128>().read(),
        }
    }
}

/// # Safety
/// `place` is of a global of `value`'s type.
unsafe fn write(value: &Val, place: *mut u8) {
    let raw = value.raw();
    // SAFETY: the caller's promise.
    unsafe {
        match value.ty() {
            ValType::I32 | ValType::F32 => place.cast::<u32>().write(raw as u32),
            ValType::I64 | ValType::F64 => place.cast::<u64>().write(raw as u64),
            ValType::V128 => place.cast::<u128>().write(raw),
        }
    }
}

impl Global {
    pub fn new(mut store: impl AsContextMut, ty: GlobalType, value: Val) -> Result<Global> {
        if value.ty() != *ty.content() {
            return Err(Error::msg("a global's first value is of another type"));
        }
        let core = &mut store.as_context_mut().0.core;
        core.globals.push((ty, Box::new(value.raw())));
        let index = u32::try_from(core.globals.len() - 1)?;
        Ok(Global {
            store: core.id,
            place: GlobalPlace::Host(index),
        })
    }

    fn data(self, core: &Core) -> GlobalData {
        assert_eq!(
            self.store, core.id,
            "a global was used with another store than its own"
        );
        match self.place {
            GlobalPlace::Own { instance, global } => {
                core.instances[instance as usize].globals[global as usize].clone()
            }
            GlobalPlace::Host(index) => {
                let (ty, value) = &core.globals[index as usize];
                GlobalData {
                    ty: ty.clone(),
                    place: std::ptr::from_ref(&**value).cast_mut().cast(),
                }
            }
        }
    }

    pub fn ty(&self, store: impl AsContext) -> GlobalType {
        self.data(&store.as_context().0.core).ty
    }

    pub fn get(&self, mut store: impl AsContextMut) -> Val {
        let data = self.data(&store.as_context_mut().0.core);
        let ty = *data.ty.content();
        // SAFETY: the store owns the place, and no code runs.
        Val::from_raw(ty, unsafe { read(ty, data.place) })
    }

    pub fn set(&self, mut store: impl AsContextMut, value: Val) -> Result<()> {
        let data = self.data(&store.as_context_mut().0.core);
        if !data.ty.mutable() || *data.ty.content() != value.ty() {
            return Err(Error::msg("a global takes no such value"));
        }
        // SAFETY: as `get`, with the store borrowed to change it.
        unsafe { write(&value, data.place) };
        Ok(())
    }
}

/// A table of functions of a store.
#[derive(Clone, Copy, Debug)]
pub struct Table {
    store: u64,
    table: u32,
}

impl Table {
    pub fn ty(&self, store: impl AsContext) -> TableType {
        store.as_context().0.core.tables[self.table as usize]
            .ty
            .clone()
    }

    pub fn size(&self, store: impl AsContext) -> u64 {
        store.as_context().0.core.tables[self.table as usize]
            .length
            .into()
    }

    /// Adds `count` entries of `value`, and says how many there were.
    pub fn grow(&self, mut store: impl AsContextMut, count: u64, value: Ref) -> Result<u64> {
        let core = &mut store.as_context_mut().0.core;
        let Ref::Func(func) = value;
        let entry = match func.map(|func| func.place) {
            None => Entry::default(),
            Some(Place::Code { instance, known }) => core.entry_of_known(instance, known),
            Some(Place::Host(_)) => return Err(Error::msg("a table takes functions of instances")),
        };
        let old = core.tables[self.table as usize].grow(count, entry);
        core.show_table(self.table);
        old.map(Into::into)
            .ok_or_else(|| Error::msg("failed to grow table"))
    }
}

/// An instance of a module in a store.
#[derive(Clone, Copy, Debug)]
pub struct Instance {
    pub(crate) store: u64,
    pub(crate) index: u32,
}

/// What an import is given.
pub(crate) enum Given<T: 'static> {
    Host(Arc<HostFunc<T>>),
    Extern(Extern),
}

impl<T: 'static> Clone for Given<T> {
    fn clone(&self) -> Given<T> {
        match self {
            Given::Host(func) => Given::Host(Arc::clone(func)),
            Given::Extern(value) => Given::Extern(value.clone()),
        }
    }
}

impl Instance {
    fn data(self, core: &Core) -> &InstanceData {
        assert_eq!(
            self.store, core.id,
            "an instance was used with another store than its own"
        );
        &core.instances[self.index as usize]
    }

    fn export(self, core: &Core, place: meta::Extern) -> Extern {
        let data = self.data(core);
        let store = self.store;
        match place {
            meta::Extern::Func(known) => match (known as usize)
                .checked_sub(data.module.0.meta.c_functions.len())
                .and_then(|import| data.funcs.get(import))
            {
                Some(import) => Extern::Func(*import),
                None => Extern::Func(Func {
                    store,
                    place: Place::Code {
                        instance: self.index,
                        known,
                    },
                }),
            },
            meta::Extern::Table(table) => Extern::Table(Table {
                store,
                table: data.tables[table as usize],
            }),
            meta::Extern::Memory(memory) => {
                let heap = data.memories[memory as usize];
                match &core.heaps[heap as usize].shared {
                    Some(memory) => Extern::SharedMemory(memory.clone()),
                    None => Extern::Memory(Memory { store, heap }),
                }
            }
            meta::Extern::Global(global) => Extern::Global(Global {
                store,
                place: GlobalPlace::Own {
                    instance: self.index,
                    global,
                },
            }),
        }
    }

    /// An instance of `module` with `imports` in their order.
    pub fn new(store: impl AsContextMut, module: &Module, imports: &[Extern]) -> Result<Instance> {
        let given = imports.iter().cloned().map(Given::Extern).collect();
        crate::InstancePre::of(module, given)?.instantiate(store)
    }

    pub fn get_export(&self, mut store: impl AsContextMut, name: &str) -> Option<Extern> {
        let core = &store.as_context_mut().0.core;
        let place = self.data(core).module.export(name)?;
        Some(self.export(core, place))
    }

    pub fn exports<'a, T: 'static>(
        &self,
        store: impl Into<crate::StoreContextMut<'a, T>>,
    ) -> impl ExactSizeIterator<Item = Export<'a>> + 'a {
        let core: &'a Core = &store.into().0.core;
        let exports = &self.data(core).module.0.meta.exports;
        let instance = *self;
        exports.iter().map(move |(name, place)| Export {
            name,
            value: instance.export(core, *place),
        })
    }

    pub fn get_func(&self, store: impl AsContextMut, name: &str) -> Option<Func> {
        self.get_export(store, name)?.into_func()
    }

    pub fn get_memory(&self, store: impl AsContextMut, name: &str) -> Option<Memory> {
        self.get_export(store, name)?.into_memory()
    }
    pub fn get_global(&self, store: impl AsContextMut, name: &str) -> Option<Global> {
        self.get_export(store, name)?.into_global()
    }

    pub fn get_table(&self, store: impl AsContextMut, name: &str) -> Option<Table> {
        self.get_export(store, name)?.into_table()
    }

    pub fn get_typed_func<Params: WasmParams, Results: WasmResults>(
        &self,
        mut store: impl AsContextMut,
        name: &str,
    ) -> Result<TypedFunc<Params, Results>> {
        let func = self.get_func(store.as_context_mut(), name);
        let func =
            func.ok_or_else(|| Error::msg(format!("failed to find function export `{name}`")))?;
        func.typed(store.as_context_mut())
    }

    /// Returns the base pointer of this instance's compact [`VmCtx`], or `None`
    /// if this is a linear-memory Wasm instance.
    #[must_use]
    pub fn vmctx_ptr(&self, store: impl AsContext) -> Option<*mut u8> {
        let core = &store.as_context().0.core;
        match self.data(core).backing {
            ContextBacking::VmCtx(idx) => Some(core.vmctxs[idx as usize].as_ptr()),
            ContextBacking::Heap(_) => None,
        }
    }

    /// Returns the base address of this instance's read-only `.rodata` mapping,
    /// or `None` if this is a linear-memory Wasm instance.
    #[must_use]
    pub fn rodata_base(&self, store: impl AsContext) -> Option<*const u8> {
        let core = &store.as_context().0.core;
        self.data(core)
            .rodata
            .as_deref()
            .map(crate::rodata::MappedRodata::base)
    }

    /// Returns the shared `.rodata` mapping of this native-pointer instance,
    /// if any, so spawned threads can share the same static data segment.
    #[must_use]
    pub fn shared_rodata(&self, store: impl AsContext) -> Option<Arc<crate::rodata::MappedRodata>> {
        self.data(&store.as_context().0.core).rodata.clone()
    }

    /// Sets the host reply buffer `(ptr, len)` in a native-pointer instance's
    /// [`VmCtx`].
    pub fn set_reply(&self, mut store: impl AsContextMut, ptr: *mut u8, len: u64) -> Result<()> {
        let core = &store.as_context_mut().0.core;
        match self.data(core).backing {
            ContextBacking::VmCtx(idx) => {
                let vmctx = &core.vmctxs[idx as usize];
                vmctx.set(vmctx::REPLY_PTR, ptr as u64);
                vmctx.set(vmctx::REPLY_LEN, len);
                Ok(())
            }
            ContextBacking::Heap(_) => Err(Error::msg(
                "set_reply is only supported on native-pointer instances",
            )),
        }
    }

    /// Reads the host reply buffer `(ptr, len)` from a native-pointer
    /// instance's [`VmCtx`].
    #[must_use]
    pub fn reply(&self, store: impl AsContext) -> Option<(*mut u8, u64)> {
        let core = &store.as_context().0.core;
        match self.data(core).backing {
            ContextBacking::VmCtx(idx) => {
                let vmctx = &core.vmctxs[idx as usize];
                Some((
                    vmctx.get(vmctx::REPLY_PTR) as usize as *mut u8,
                    vmctx.get(vmctx::REPLY_LEN),
                ))
            }
            ContextBacking::Heap(_) => None,
        }
    }

    /// Makes an instance of `module`, whose imports are `given` in their
    /// order, and says which function starts it.
    pub(crate) fn make<T: 'static>(
        store: &mut Inner<T>,
        module: &Module,
        given: &[Given<T>],
    ) -> Result<(Instance, Option<Func>)> {
        let inner = &*module.0;
        if inner.vmctx_layout.is_some() {
            return Instance::make_native(store, module, given);
        }
        let core = &mut store.core;
        let index = u32::try_from(core.instances.len())?;
        for (import, given) in inner.meta.imports.iter().zip(given) {
            check(core, &inner.meta.extern_type(import.ty), given).map_err(|error| {
                error.context(format!(
                    "incompatible import type for `{}::{}`",
                    import.module, import.name
                ))
            })?;
        }

        let mut memories = Vec::new();
        let mut tables = Vec::new();
        for given in given {
            match given {
                Given::Extern(Extern::Memory(memory)) => memories.push(memory.heap),
                Given::Extern(Extern::SharedMemory(memory)) => {
                    memories.push(core.add_heap(Heap::view(memory)?)?);
                }
                Given::Extern(Extern::Table(table)) => tables.push(table.table),
                _ => {}
            }
        }
        for ty in inner.meta.memories.iter().skip(memories.len()) {
            let heap = if ty.is_shared() {
                Heap::view(&SharedMemory::new(&core.engine, ty.clone())?)?
            } else {
                Heap::new(ty)?
            };
            memories.push(core.add_heap(heap)?);
        }
        // The one that only typed code calls through is in the instance's part.
        if inner.meta.typed.is_none() {
            for ty in inner.meta.tables.iter().skip(tables.len()) {
                core.tables.push(TableData::new(ty)?);
                tables.push(u32::try_from(core.tables.len() - 1)?);
            }
        }
        // A module without a memory has a heap for its other parts.
        let heap = match memories.first() {
            Some(heap) => *heap,
            None => core.add_heap(Heap::new(&MemoryType::of(0, Some(0), false, false))?)?,
        };
        let layout = &inner.layout;
        let taken = core.instances.iter().any(|other| {
            other.backing == ContextBacking::Heap(heap)
                && other.module.0.layout.first < layout.end
                && layout.first < other.module.0.layout.end
        });
        if taken
            || memories
                .first()
                .is_some_and(|heap| core.heaps[*heap as usize].address().is_null())
        {
            // Code has its part's place in it, so one module's code serves one
            // instance on a memory.
            return Err(Error::msg("a second instance of a module on one memory"));
        }
        debug_assert!(
            is_beside(layout.end)
                || layout.end == 0
                || !core
                    .instances
                    .iter()
                    .any(|i| i.backing == ContextBacking::Heap(heap))
        );
        core.heaps[heap as usize].open(layout.first, layout.end)?;
        core.heaps[heap as usize].set(layout.start(), index.into());
        core.heaps[heap as usize].set(layout.start() + 8, inner.records());
        for (k, memory) in memories.iter().enumerate() {
            let place = layout.memory(k);
            let memory = &core.heaps[*memory as usize];
            core.heaps[heap as usize].set(place, memory.length_address());
            core.heaps[heap as usize].set(place + 8, memory.address() as u64);
        }

        let funcs = link(store, module, heap, index, given)?;
        let core = &mut store.core;
        core.instances.push(InstanceData {
            module: module.clone(),
            backing: ContextBacking::Heap(heap),
            rodata: None,
            memories,
            tables,
            globals: Vec::new(),
            funcs,
            dropped: vec![false; inner.meta.data.len()],
        });
        let instance = Instance {
            store: core.id,
            index,
        };
        for table in core.instances[index as usize].tables.clone() {
            core.show_table(table);
        }
        instance.fill(core, module, given)?;
        let start = inner
            .meta
            .start
            .map(|known| instance.export(core, meta::Extern::Func(known)));
        Ok((instance, start.and_then(Extern::into_func)))
    }

    /// Instantiates a native-pointer module with a compact [`VmCtx`] and a
    /// read-only `.rodata` mapping — **never** reserving a `Heap` or `BELOW`
    /// guard region.
    fn make_native<T: 'static>(
        store: &mut Inner<T>,
        module: &Module,
        given: &[Given<T>],
    ) -> Result<(Instance, Option<Func>)> {
        let inner = &*module.0;
        let vmctx_layout = inner
            .vmctx_layout
            .as_ref()
            .expect("make_native called on native module");
        let core = &mut store.core;
        let index = u32::try_from(core.instances.len())?;
        for (import, given) in inner.meta.imports.iter().zip(given) {
            check(core, &inner.meta.extern_type(import.ty), given).map_err(|error| {
                error.context(format!(
                    "incompatible import type for `{}::{}`",
                    import.module, import.name
                ))
            })?;
        }

        let mut tables = Vec::new();
        for given in given {
            if let Given::Extern(Extern::Table(table)) = given {
                tables.push(table.table);
            }
        }
        let shared = if let Some(table) = tables.first()
            && inner.meta.is_beside()
        {
            let context = core.tables[*table as usize].context;
            Some(context.ok_or_else(|| {
                Error::msg("a module for OS memory has the table of one for a memory")
            })?)
        } else {
            None
        };
        let vmctx_idx = if let Some(vmctx_idx) = shared {
            core.vmctxs[vmctx_idx as usize].open(vmctx_layout)?;
            vmctx_idx
        } else {
            // Another module can share the context if it can have the table.
            let is_table = |(_, place): &(_, _)| matches!(place, meta::Extern::Table(_));
            let vmctx = if inner.meta.exports.iter().any(is_table) {
                VmCtx::with_room(vmctx_layout.total_size())?
            } else {
                VmCtx::for_layout(vmctx_layout)?
            };
            core.add_vmctx(vmctx)?
        };
        // The one that only typed code calls through is in the `VmCtx`.
        if inner.meta.typed.is_none() {
            for ty in inner.meta.tables.iter().skip(tables.len()) {
                let mut table = TableData::new(ty)?;
                table.context = Some(vmctx_idx);
                core.tables.push(table);
                tables.push(u32::try_from(core.tables.len() - 1)?);
            }
        }

        // Instantiate `.rodata` (or reuse the parent thread's shared mapping),
        // applying all 64-bit fixups in O(fixups) and protecting read-only
        // (keeping any writable static tail RW) before publishing `rodata_base`
        // in `VmCtx`.
        let rodata = if let Some(shared) = core.shared_rodata.clone() {
            shared
        } else {
            let mut rodata = inner.map_rodata()?;
            rodata.segments = Arc::clone(&core.segments);
            Arc::new(rodata)
        };
        let rodata_base = rodata.base() as u64;

        let vmctx = &core.vmctxs[vmctx_idx as usize];
        vmctx.set(vmctx_layout.instance, index.into());
        vmctx.set(vmctx_layout.records, inner.records());
        vmctx.set(vmctx_layout.rodata, rodata_base);

        // Initialize globals into `VmCtx` slots.
        let mut imported_globals = given.iter().filter_map(|g| match g {
            Given::Extern(Extern::Global(global)) => Some(*global),
            _ => None,
        });
        let own = inner.meta.imported_globals as usize;
        let mut globals = Vec::with_capacity(inner.meta.globals.len());
        for (k, ty) in inner.meta.globals.iter().enumerate() {
            let place = core.vmctxs[vmctx_idx as usize].slot(vmctx_layout.global_offset(k));
            let data = if let Some(global) = imported_globals.next().filter(|_| k < own) {
                let data = global.data(core);
                // SAFETY: `place` is a 16-byte-aligned slot inside this `VmCtx`.
                unsafe { place.cast::<u64>().write(data.place as u64) };
                data
            } else {
                let value = if let Some(&value) = inner.native_globals.get(k - own) {
                    value
                } else {
                    eval_constant(&globals, &inner.meta.starts[k - own], Some(rodata_base))?
                };
                // SAFETY: `place` is a 16-byte-aligned slot inside this `VmCtx`.
                unsafe { write(&value, place) };
                GlobalData {
                    ty: ty.clone(),
                    place,
                }
            };
            globals.push(data);
        }

        let funcs = link_native(store, module, vmctx_idx, index, given)?;
        let core = &mut store.core;
        core.instances.push(InstanceData {
            module: module.clone(),
            backing: ContextBacking::VmCtx(vmctx_idx),
            rodata: Some(rodata),
            memories: Vec::new(),
            tables,
            globals,
            funcs,
            dropped: Vec::new(),
        });
        let instance = Instance {
            store: core.id,
            index,
        };
        for element in &inner.meta.elements {
            let Some((table, offset)) = &element.active else {
                continue;
            };
            if inner.meta.typed.is_some() {
                let vmctx = &core.vmctxs[vmctx_idx as usize];
                for (k, (func, _)) in element.items.iter().flatten().enumerate() {
                    let place = vmctx_layout.entries_offset + vmctx::TYPED_ENTRY * k;
                    let address = if *func < inner.meta.imported_funcs {
                        core.code_of(index, *func)
                    } else {
                        inner.function(*func) as u64
                    };
                    vmctx.set(place, address);
                }
                continue;
            }
            let offset = match eval_constant(
                &core.instances[index as usize].globals,
                offset,
                Some(rodata_base),
            )? {
                Val::I32(k) => u64::from(k.cast_unsigned()),
                Val::I64(k) => k.cast_unsigned(),
                _ => return Err(Error::msg("a segment's offset is no integer")),
            };
            let table = core.instances[index as usize].tables[*table as usize] as usize;
            let end = offset.saturating_add(element.items.len() as u64);
            if end > u64::from(core.tables[table].length) {
                return Err(Trap::TableOutOfBounds.into());
            }
            for (k, item) in (offset as u32..).zip(&element.items) {
                let entry = item.map(|(func, number)| core.entry_of(index, func, number));
                let entry = entry.unwrap_or_default();
                core.tables[table].set(k, entry)?;
            }
        }
        for table in core.instances[index as usize].tables.clone() {
            core.show_table(table);
        }
        let start = inner
            .meta
            .start
            .map(|known| instance.export(core, meta::Extern::Func(known)));
        Ok((instance, start.and_then(Extern::into_func)))
    }

    /// Gives an instance's globals, tables and memories their first values.
    fn fill<T>(self, core: &mut Core, module: &Module, given: &[Given<T>]) -> Result<()> {
        let inner = &*module.0;
        let at = self.index as usize;
        let mut imported = given.iter().filter_map(|given| match given {
            Given::Extern(Extern::Global(global)) => Some(*global),
            _ => None,
        });
        let own = inner.meta.imported_globals as usize;
        let ContextBacking::Heap(heap_idx) = core.instances[at].backing else {
            unreachable!("fill is only called for linear-memory Wasm instances");
        };
        let heap = heap_idx as usize;
        for (k, ty) in inner.meta.globals.iter().enumerate() {
            let place = core.heaps[heap]
                .address()
                .wrapping_offset(inner.layout.global(k) as isize);
            let data = if let Some(global) = imported.next().filter(|_| k < own) {
                let data = global.data(core);
                // SAFETY: the instance's part is open, and holds an address
                // for an import.
                unsafe { place.cast::<u64>().write(data.place as u64) };
                data
            } else {
                let value = self.value(core, &inner.meta.starts[k - own])?;
                // SAFETY: as above, and a value for one of its own.
                unsafe { write(&value, place) };
                GlobalData {
                    ty: ty.clone(),
                    place,
                }
            };
            core.instances[at].globals.push(data);
        }
        for element in &inner.meta.elements {
            let Some((table, offset)) = &element.active else {
                continue;
            };
            if inner.meta.typed.is_some() {
                let first = inner.layout.table(0);
                let heap = &core.heaps[heap];
                for (k, (func, _)) in (0..).zip(element.items.iter().flatten()) {
                    heap.set(first + TYPED_ENTRY * k, core.code_of(self.index, *func));
                }
                continue;
            }
            let offset = self.offset(core, offset)?;
            let table = core.instances[at].tables[*table as usize] as usize;
            let end = offset.saturating_add(element.items.len() as u64);
            if end > u64::from(core.tables[table].length) {
                return Err(Trap::TableOutOfBounds.into());
            }
            for (k, item) in (offset as u32..).zip(&element.items) {
                let entry = item.map(|(func, number)| core.entry_of(self.index, func, number));
                let entry = entry.unwrap_or_default();
                core.tables[table].set(k, entry)?;
            }
        }
        for (k, data) in inner.meta.data.iter().enumerate() {
            let Some((memory, offset)) = &data.active else {
                continue;
            };
            let offset = self.offset(core, offset)?;
            let heap = core.instances[at].memories[*memory as usize];
            core.heaps[heap as usize].write(offset, inner.data(k))?;
            core.instances[at].dropped[k] = true;
        }
        Ok(())
    }

    fn offset(self, core: &Core, steps: &Constant) -> Result<u64> {
        match self.value(core, steps)? {
            Val::I32(k) => Ok(k.cast_unsigned().into()),
            Val::I64(k) => Ok(k.cast_unsigned()),
            _ => Err(Error::msg("a segment's offset is no integer")),
        }
    }

    /// The value of a constant expression.
    fn value(self, core: &Core, steps: &Constant) -> Result<Val> {
        eval_constant(&self.data(core).globals, steps, None)
    }
}

/// Evaluates a constant expression against `globals` (and optional
/// `rodata_base` for native OS-memory `Step::Rodata` initializers).
fn eval_constant(
    globals: &[GlobalData],
    steps: &Constant,
    rodata_base: Option<u64>,
) -> Result<Val> {
    let bad = || Error::msg("a global's first value is no number");
    // The value of a step that takes none.
    let value = |step: &Step| -> Result<Option<Val>> {
        Ok(Some(match *step {
            Step::I32(k) => Val::I32(k.cast_signed()),
            Step::I64(k) => Val::I64(k.cast_signed()),
            Step::F32(k) => Val::F32(k),
            Step::F64(k) => Val::F64(k),
            Step::V128(k) => Val::V128(k.into()),
            Step::Rodata(offset) => {
                let base = rodata_base.ok_or_else(bad)?;
                Val::I64(base.wrapping_add(u64::from(offset)).cast_signed())
            }
            Step::Global(global) => {
                let data = &globals[global as usize];
                let ty = *data.ty.content();
                // SAFETY: the store owns the place, and no code runs.
                Val::from_raw(ty, unsafe { read(ty, data.place) })
            }
            _ => return Ok(None),
        }))
    };
    let steps = match steps {
        Constant::One(step) => return value(step)?.ok_or_else(bad),
        Constant::Steps(steps) => steps,
    };
    let mut stack: Vec<Val> = Vec::new();
    for step in steps {
        let value = if let Some(value) = value(step)? {
            value
        } else {
            let (b, a) = (stack.pop().ok_or_else(bad)?, stack.pop().ok_or_else(bad)?);
            match (step, a, b) {
                (Step::I32Add, Val::I32(a), Val::I32(b)) => Val::I32(a.wrapping_add(b)),
                (Step::I32Sub, Val::I32(a), Val::I32(b)) => Val::I32(a.wrapping_sub(b)),
                (Step::I32Mul, Val::I32(a), Val::I32(b)) => Val::I32(a.wrapping_mul(b)),
                (Step::I64Add, Val::I64(a), Val::I64(b)) => Val::I64(a.wrapping_add(b)),
                (Step::I64Sub, Val::I64(a), Val::I64(b)) => Val::I64(a.wrapping_sub(b)),
                (Step::I64Mul, Val::I64(a), Val::I64(b)) => Val::I64(a.wrapping_mul(b)),
                _ => return Err(bad()),
            }
        };
        stack.push(value);
    }
    stack.pop().ok_or_else(bad)
}

/// Writes how the instance's code calls each function that it imports.
fn link<T: 'static>(
    store: &mut Inner<T>,
    module: &Module,
    heap: u32,
    index: u32,
    given: &[Given<T>],
) -> Result<Vec<Func>> {
    let mut funcs = Vec::new();
    for given in given {
        let func = match given {
            Given::Host(func) => Func::of(store, Arc::clone(func)),
            Given::Extern(Extern::Func(func)) => *func,
            Given::Extern(_) => continue,
        };
        let own = u32::try_from(funcs.len())?;
        funcs.push(func);
        let host = match func.place {
            Place::Host(host) => Arc::clone(&store.hosts[host as usize]),
            Place::Code { instance, known } => {
                let place = module.0.layout.function(own as usize);
                if store.core.instances[instance as usize].backing == ContextBacking::Heap(heap) {
                    let entry = store.core.entry_of_known(instance, known);
                    store.core.heaps[heap as usize].set(place, entry.code);
                    continue;
                }
                // Its code wants its own heap's address.
                Arc::new(HostFunc {
                    ty: func.type_in(store),
                    run: Run::Other(func),
                })
            }
        };
        let place = module.0.layout.function(own as usize);
        let heap = &store.core.heaps[heap as usize];
        heap.set(place, module.0.function(own) as u64);
        heap.set(place + 8, store.links.len() as u64);
        store.links.push(Link {
            func: host,
            instance: index,
        });
    }
    Ok(funcs)
}

/// Writes how a native-pointer instance's code calls each imported function
/// into its [`VmCtx`] function slots.
fn link_native<T: 'static>(
    store: &mut Inner<T>,
    module: &Module,
    vmctx_idx: u32,
    index: u32,
    given: &[Given<T>],
) -> Result<Vec<Func>> {
    let layout = module
        .0
        .vmctx_layout
        .as_ref()
        .expect("link_native called on native module");
    let vmctx = &store.core.vmctxs[vmctx_idx as usize];
    let c_functions = module.0.c_functions();
    for (own, address) in c_functions.iter().enumerate() {
        vmctx.set(layout.function_offset(own), *address as u64);
    }
    let mut funcs = Vec::new();
    for given in given {
        let func = match given {
            Given::Host(func) => Func::of(store, Arc::clone(func)),
            Given::Extern(Extern::Func(func)) => *func,
            Given::Extern(_) => continue,
        };
        let own = u32::try_from(c_functions.len() + funcs.len())?;
        funcs.push(func);
        let place = layout.function_offset(own as usize);
        let context = ContextBacking::VmCtx(vmctx_idx);
        let host = match func.place {
            Place::Host(host) => Arc::clone(&store.hosts[host as usize]),
            Place::Code { instance, known } => {
                if store.core.instances[instance as usize].backing == context {
                    let entry = store.core.entry_of_known(instance, known);
                    store.core.vmctxs[vmctx_idx as usize].set(place, entry.code);
                    continue;
                }
                Arc::new(HostFunc {
                    ty: func.type_in(store),
                    run: Run::Other(func),
                })
            }
        };
        let vmctx = &store.core.vmctxs[vmctx_idx as usize];
        vmctx.set(place, module.0.function(own) as u64);
        vmctx.set(place + 8, store.links.len() as u64);
        store.links.push(Link {
            func: host,
            instance: index,
        });
    }
    Ok(funcs)
}

/// Whether an import takes what it is given.
fn check<T: 'static>(core: &Core, wants: &crate::ExternType, given: &Given<T>) -> Result<()> {
    use crate::ExternType as Ty;
    let room = |minimum: u64, maximum: Option<u64>, has: u64, most: Option<u64>| {
        has >= minimum && maximum.is_none_or(|maximum| most.is_some_and(|most| most <= maximum))
    };
    let store = |id: u64| {
        if id == core.id {
            Ok(())
        } else {
            Err(Error::msg("it is of another store"))
        }
    };
    let fits = match (&wants, given) {
        // What it is a type of is checked once a function of a host is one of
        // the store (`link`), where its type is known.
        (Ty::Func(ty), Given::Host(func)) => *ty == func.ty,
        (Ty::Func(ty), Given::Extern(Extern::Func(func))) => {
            store(func.store)?;
            match func.place {
                Place::Code { instance, known } => {
                    ty == core.instances[instance as usize]
                        .module
                        .0
                        .meta
                        .signature(known)
                }
                Place::Host(_) => true,
            }
        }
        (Ty::Global(ty), Given::Extern(Extern::Global(global))) => {
            store(global.store)?;
            *ty == global.data(core).ty
        }
        (Ty::Table(ty), Given::Extern(Extern::Table(table))) => {
            store(table.store)?;
            let data = &core.tables[table.table as usize];
            room(
                ty.minimum(),
                ty.maximum(),
                data.length.into(),
                data.ty.maximum(),
            )
        }
        (Ty::Memory(ty), Given::Extern(Extern::Memory(memory))) => {
            store(memory.store)?;
            let has = memory.heap(core);
            let pages = has.length() as u64 / WASM_PAGE;
            !ty.is_shared()
                && ty.is_64() == has.ty.is_64()
                && room(ty.minimum(), ty.maximum(), pages, has.ty.maximum())
        }
        (Ty::Memory(ty), Given::Extern(Extern::SharedMemory(memory))) => {
            let has = memory.ty();
            ty.is_shared()
                && ty.is_64() == has.is_64()
                && room(ty.minimum(), ty.maximum(), memory.size(), has.maximum())
        }
        _ => false,
    };
    if fits {
        Ok(())
    } else {
        Err(Error::msg(format!("expected {wants:?}")))
    }
}
