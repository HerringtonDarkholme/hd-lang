//! A store: its data, its instances, and what their code reaches.
#![allow(unsafe_code)]

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::call::HostFunc;
use crate::code::Module;
use crate::layout;
use crate::memory::Heap;
use crate::os::{Map, Segments, copy_fn, fill_fn, page_size, prepare_traps};
use crate::rodata::MappedRodata;
use crate::switch::{Activation, call_host, call_host_native};
use crate::trap::ROOM;
use crate::types::{GlobalType, TableType};
use crate::vmctx::{self, VmCtx};
use crate::{Engine, Func, Result, Trap};

/// What an epoch's callback says to go on with.
pub enum UpdateDeadline {
    /// The next deadline, from now.
    Continue(u64),
    Interrupt,
}

type OnEpoch<T> = dyn FnMut(StoreContextMut<'_, T>) -> Result<UpdateDeadline> + Send + Sync;

pub struct Store<T: 'static>(pub(crate) Box<Inner<T>>);

pub(crate) struct Inner<T: 'static> {
    pub core: Core,
    pub on_epoch: Option<Box<OnEpoch<T>>>,
    /// The host functions that instances import, by the number that their
    /// code has for each.
    pub links: Vec<Link<T>>,
    /// Host functions that something has a [`Func`] of.
    pub hosts: Vec<Arc<HostFunc<T>>>,
    pub data: T,
}

pub(crate) struct Link<T: 'static> {
    pub func: Arc<HostFunc<T>>,
    /// The instance that imports it.
    pub instance: u32,
}

/// The part of a store that does not know its data.
pub(crate) struct Core {
    /// Which store a handle is of.
    pub id: u64,
    pub engine: Engine,
    pub instances: Vec<InstanceData>,
    pub tables: Vec<TableData>,
    /// Globals that the host made.
    pub globals: Vec<(GlobalType, Box<u128>)>,
    pub activation: Box<Activation>,
    /// Where the next activation's frames start.
    pub top: usize,
    pub deadline: u64,
    /// What the host gave, of which the heaps say how much code used.
    pub fuel: u64,
    stack: Option<Stack>,
    /// Compact VM contexts for native-pointer instances (no `Heap`/`BELOW`).
    pub vmctxs: Vec<VmCtx>,
    /// Optional shared `.rodata` mapping passed from a parent instance to a
    /// spawned thread's store so all threads share one writable static tail.
    pub shared_rodata: Option<Arc<MappedRodata>>,
    /// The memory that the program has from the system.
    pub segments: Arc<Segments>,
    /// Last, as the code of the instances and what they hold are in them.
    pub heaps: Vec<Heap>,
}

// SAFETY: the pointers are into what the store owns, and code runs only for
// who has the store.
unsafe impl Send for Core {}
// SAFETY: a shared reference to it changes nothing.
unsafe impl Sync for Core {}

/// Where an instance keeps its runtime context (`r15`/`x28`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContextBacking {
    /// Linear-memory Wasm instance (`core.heaps[index]`).
    Heap(u32),
    /// Native-pointer instance (`core.vmctxs[index]`, zero `Heap` reservation).
    VmCtx(u32),
}

pub(crate) struct InstanceData {
    pub module: Module,
    /// Where the instance keeps its context slots (`r15`/`x28`).
    pub backing: ContextBacking,
    /// Read-only `.rodata` mapping (with optional RW static tail) for
    /// native-pointer instances (`None` for linear-memory Wasm instances).
    pub rodata: Option<Arc<MappedRodata>>,
    pub memories: Vec<u32>,
    pub tables: Vec<u32>,
    pub globals: Vec<GlobalData>,
    /// The functions it imports.
    pub funcs: Vec<Func>,
    /// Which data segments are gone.
    pub dropped: Vec<bool>,
}

#[derive(Clone)]
pub(crate) struct GlobalData {
    pub ty: GlobalType,
    pub place: *mut u8,
}

pub(crate) struct TableData {
    pub ty: TableType,
    pub length: u32,
    /// The most entries, whose room the table has from the start.
    room: u32,
    map: Map,
    /// The context of the instance that made it (`Core::vmctxs`), which each
    /// other one that has it shares.
    pub context: Option<u32>,
}

/// What a table has of a function, as compiled code reads it.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Entry {
    pub code: u64,
    pub number: u32,
    pub unused: u32,
}

const _: () = assert!(size_of::<Entry>() == 16);

impl TableData {
    pub fn new(ty: &TableType) -> Result<TableData> {
        // One that can grow without a limit can to as many as Wasmtime's
        // validator lets a table start with.
        let room = ty
            .maximum()
            .unwrap_or(10_000_000)
            .clamp(ty.minimum(), u32::MAX.into());
        let map = Map::reserve((room as usize * size_of::<Entry>()).max(page_size()))?;
        let initial = usize::try_from(ty.minimum())?
            .checked_mul(size_of::<Entry>())
            .ok_or_else(|| crate::Error::msg("table size overflow"))?;
        map.open(0, initial)?;
        Ok(TableData {
            ty: ty.clone(),
            length: u32::try_from(ty.minimum())?,
            room: u32::try_from(room)?,
            map,
            context: None,
        })
    }

    pub fn address(&self) -> u64 {
        self.map.first() as u64
    }

    pub fn set(&mut self, index: u32, entry: Entry) -> Result<()> {
        if index >= self.length {
            return Err(Trap::TableOutOfBounds.into());
        }
        // SAFETY: the entry is in the table's mapping, and no code runs.
        unsafe {
            let first = self.map.first().cast::<Entry>();
            first.add(index as usize).write(entry);
        }
        Ok(())
    }

    /// Adds `count` entries, and says how many there were.
    pub fn grow(&mut self, count: u64, entry: Entry) -> Option<u32> {
        let old = self.length;
        let new = u64::from(old)
            .checked_add(count)
            .filter(|new| *new <= u64::from(self.room))?;
        let new_len = u32::try_from(new).ok()?;
        let from = (old as usize).checked_mul(size_of::<Entry>())?;
        let added = ((new_len - old) as usize).checked_mul(size_of::<Entry>())?;
        if added > 0 {
            self.map.open(from, added).ok()?;
        }
        self.length = new_len;
        for index in old..self.length {
            self.set(index, entry).ok()?;
        }
        Some(old)
    }
}

/// The pages below a stack that no frame reaches past: more than the frame of
/// any function is, as a function touches its frame only here and there.
pub(crate) const GUARD: usize = 16 << 20;

/// The stack of a store's code, with [`GUARD`] below it. The thread that drops the store
/// keeps it for the next one: a run of tests makes a store for each of them, and a mapping that
/// goes interrupts every other thread of the process (Linux's TLB shootdown). Wasmtime's
/// pool of stacks is there for the same.
///
/// Cost: two system calls for the first store of a thread. A thread keeps one stack, with
/// what was written of it, until it ends.
struct Stack {
    map: Map,
    size: usize,
}

thread_local! {
    static KEPT: Cell<Option<Stack>> = const { Cell::new(None) };
}

impl Stack {
    fn take(size: usize) -> Result<Stack> {
        let kept = KEPT.try_with(Cell::take).ok().flatten();
        if let Some(stack) = kept.filter(|stack| stack.size == size) {
            return Ok(stack);
        }
        let map = Map::reserve(GUARD + size)?;
        // The system may give more than that: Windows, a multiple of 64 KiB.
        crate::os::prepare_stack(&map, GUARD, map.length() - GUARD)?;
        Ok(Stack { map, size })
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        // A thread that ends keeps nothing, and the closure's stack goes then.
        let stack = self.stack.take();
        let _ = KEPT.try_with(move |kept| {
            if stack.is_some() {
                kept.set(stack);
            }
        });
    }
}

impl Core {
    fn new(engine: &Engine) -> Core {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Core {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            engine: engine.clone(),
            instances: Vec::new(),
            tables: Vec::new(),
            globals: Vec::new(),
            activation: Box::new(Activation::NEW),
            top: 0,
            deadline: 0,
            fuel: 0,
            stack: None,
            vmctxs: Vec::new(),
            shared_rodata: None,
            segments: Arc::default(),
            heaps: Vec::new(),
        }
    }

    /// Makes the stack before the store's code first runs.
    pub fn prepare(&mut self) -> Result<()> {
        prepare_traps();
        if self.stack.is_none() {
            let size = (self.engine.0.config.stack + ROOM).next_multiple_of(page_size());
            let stack = Stack::take(size)?;
            self.activation.low = stack.map.first() as usize;
            self.activation.high = self.activation.low + stack.map.length() - ROOM;
            self.top = self.activation.high;
            self.stack = Some(stack);
        }
        Ok(())
    }

    /// Takes a heap, and writes the store's part of it.
    pub fn add_heap(&mut self, heap: Heap) -> Result<u32> {
        heap.set(
            layout::ACTIVATION,
            std::ptr::from_mut(&mut *self.activation) as u64,
        );
        heap.set(layout::HOST_CALL, call_host as *const () as u64);
        heap.set(
            layout::EPOCH,
            std::ptr::from_ref(&self.engine.0.epoch) as u64,
        );
        heap.set(layout::DEADLINE, self.deadline);
        heap.set(layout::COPY, copy_fn());
        heap.set(layout::FILL, fill_fn());
        self.heaps.push(heap);
        Ok(u32::try_from(self.heaps.len() - 1)?)
    }

    /// Takes a compact [`VmCtx`] for a native-pointer instance and writes the
    /// store's runtime slots into it (no `Heap` or `BELOW` reservation).
    pub fn add_vmctx(&mut self, vmctx: VmCtx) -> Result<u32> {
        vmctx.set(
            vmctx::ACTIVATION,
            std::ptr::from_mut(&mut *self.activation) as u64,
        );
        vmctx.set(vmctx::HOST_CALL, call_host_native as *const () as u64);
        vmctx.set(
            vmctx::EPOCH,
            std::ptr::from_ref(&self.engine.0.epoch) as u64,
        );
        vmctx.set(vmctx::DEADLINE, self.deadline);
        vmctx.set(vmctx::RAN, 0);
        vmctx.set(vmctx::REPLY_PTR, 0);
        vmctx.set(vmctx::REPLY_LEN, 0);
        vmctx.set(vmctx::COPY, copy_fn());
        vmctx.set(vmctx::FILL, fill_fn());
        self.vmctxs.push(vmctx);
        Ok(u32::try_from(self.vmctxs.len() - 1)?)
    }

    pub fn set_deadline(&mut self, delta: u64) {
        let now = self.engine.0.epoch.load(Ordering::Relaxed);
        self.deadline = now.saturating_add(delta);
        for heap in &self.heaps {
            heap.set(layout::DEADLINE, self.deadline);
        }
        for vmctx in &self.vmctxs {
            vmctx.set(vmctx::DEADLINE, self.deadline);
        }
    }

    /// What is left of the fuel, one for each instruction. No code stops for
    /// want of it: it is there to count.
    fn fuel(&self) -> Result<u64> {
        self.counts()?;
        // SAFETY: the field is of an open part, and no code runs.
        let heap_ran: u64 = self
            .heaps
            .iter()
            .map(|heap| unsafe { heap.field(layout::RAN).read() })
            .sum();
        let vmctx_ran: u64 = self.vmctxs.iter().map(|vmctx| vmctx.get(vmctx::RAN)).sum();
        Ok(self.fuel.saturating_sub(heap_ran.saturating_add(vmctx_ran)))
    }

    fn set_fuel(&mut self, fuel: u64) -> Result<()> {
        self.counts()?;
        self.fuel = fuel;
        for heap in &self.heaps {
            heap.set(layout::RAN, 0);
        }
        for vmctx in &self.vmctxs {
            vmctx.set(vmctx::RAN, 0);
        }
        Ok(())
    }

    fn counts(&self) -> Result<()> {
        if self.engine.0.config.options.counts {
            return Ok(());
        }
        Err(crate::Error::msg("fuel is not configured in this store"))
    }

    /// Writes where `table` is and its length for every instance that has it.
    pub fn show_table(&self, table: u32) {
        let data = &self.tables[table as usize];
        for instance in &self.instances {
            for (k, own) in instance.tables.iter().enumerate() {
                if *own == table {
                    match instance.backing {
                        ContextBacking::Heap(heap_idx) => {
                            let place = instance.module.0.layout.table(k);
                            let heap = &self.heaps[heap_idx as usize];
                            heap.set(place, data.address());
                            heap.set(place + 8, data.length.into());
                        }
                        ContextBacking::VmCtx(vmctx_idx) => {
                            if let Some(layout) = &instance.module.0.vmctx_layout {
                                let place = layout.table_offset(k);
                                let vmctx = &self.vmctxs[vmctx_idx as usize];
                                vmctx.set(place, data.address());
                                vmctx.set(place + 8, data.length.into());
                            }
                        }
                    }
                }
            }
        }
    }

    /// The code of a function of an instance, for a table or an import of an
    /// instance on the same heap.
    pub fn code_of(&self, instance: u32, func: u32) -> u64 {
        let data = &self.instances[instance as usize];
        let module = &data.module.0;
        if func >= module.meta.imported_funcs {
            return module.function(func) as u64;
        }
        match data.backing {
            ContextBacking::Heap(heap_idx) => {
                let place = module.layout.function(func as usize);
                // SAFETY: the field is of the instance's part.
                unsafe { self.heaps[heap_idx as usize].field(place).read() }
            }
            ContextBacking::VmCtx(vmctx_idx) => {
                let layout = module
                    .vmctx_layout
                    .as_ref()
                    .expect("VmCtx backing has a VmCtxLayout");
                self.vmctxs[vmctx_idx as usize].get(layout.function_offset(func as usize))
            }
        }
    }

    /// What a table has for a function that the outside knows.
    pub fn entry_of_known(&self, instance: u32, known: u32) -> Entry {
        let meta = &self.instances[instance as usize].module.0.meta;
        let (func, ty) = &meta.known[known as usize];
        self.entry_of(instance, *func, ty.number())
    }

    /// What a table has for a function whose type has `number`.
    pub fn entry_of(&self, instance: u32, func: u32, number: u32) -> Entry {
        Entry {
            code: self.code_of(instance, func),
            number,
            unused: 0,
        }
    }
}

impl<T: 'static> Store<T> {
    #[must_use]
    pub fn new(engine: &Engine, data: T) -> Store<T> {
        Store(Box::new(Inner {
            core: Core::new(engine),
            on_epoch: None,
            links: Vec::new(),
            hosts: Vec::new(),
            data,
        }))
    }

    pub fn try_new(engine: &Engine, data: T) -> Result<Store<T>> {
        Ok(Store::new(engine, data))
    }

    #[must_use]
    pub fn data(&self) -> &T {
        &self.0.data
    }

    pub fn data_mut(&mut self) -> &mut T {
        &mut self.0.data
    }

    #[must_use]
    pub fn into_data(self) -> T {
        self.0.data
    }

    /// Consumes the store and returns `T` (so the caller runs all host drops)
    /// while leaving the store's OS virtual-memory mappings (`heaps`, `stack`,
    /// `tables`, `Module` code) for process exit to reclaim in one teardown.
    ///
    /// Only for single-shot processes that exit immediately after (`hd-runtime`).
    #[must_use]
    pub fn into_data_leaking_vm(self) -> T {
        let Inner {
            core,
            on_epoch,
            links,
            hosts,
            data,
        } = *self.0;
        std::mem::forget((core, on_epoch, links, hosts));
        data
    }

    #[must_use]
    pub fn engine(&self) -> &Engine {
        &self.0.core.engine
    }

    /// Stops code at the deadline.
    pub fn epoch_deadline_trap(&mut self) {
        self.0.on_epoch = None;
    }

    /// Asks `callback` at the deadline.
    pub fn epoch_deadline_callback(
        &mut self,
        callback: impl FnMut(StoreContextMut<'_, T>) -> Result<UpdateDeadline> + Send + Sync + 'static,
    ) {
        self.0.on_epoch = Some(Box::new(callback));
    }

    /// Sets the deadline `delta` epochs from now.
    pub fn set_epoch_deadline(&mut self, delta: u64) {
        self.0.core.set_deadline(delta);
    }

    pub fn set_fuel(&mut self, fuel: u64) -> Result<()> {
        self.as_context_mut().set_fuel(fuel)
    }

    pub fn get_fuel(&self) -> Result<u64> {
        self.as_context().get_fuel()
    }

    /// Shares an existing `.rodata` mapping (including its writable static
    /// tail) and the memory that the program has from the system with native-pointer instances created in this store, so spawned
    /// program threads see the same static variables as the parent thread.
    pub fn set_shared_rodata(&mut self, rodata: Arc<MappedRodata>) {
        self.0.core.segments = Arc::clone(&rodata.segments);
        self.0.core.shared_rodata = Some(rodata);
    }
}

impl<T: 'static + std::fmt::Debug> std::fmt::Debug for Store<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Store({:?})", self.0.data)
    }
}

/// A store that something reads.
pub struct StoreContext<'a, T: 'static>(pub(crate) &'a Inner<T>);

/// A store that something changes.
pub struct StoreContextMut<'a, T: 'static>(pub(crate) &'a mut Inner<T>);

impl<'a, T: 'static> StoreContext<'a, T> {
    #[must_use]
    pub fn data(&self) -> &'a T {
        &self.0.data
    }

    #[must_use]
    pub fn engine(&self) -> &Engine {
        &self.0.core.engine
    }

    pub fn get_fuel(&self) -> Result<u64> {
        self.0.core.fuel()
    }
}

impl<T: 'static> StoreContextMut<'_, T> {
    #[must_use]
    pub fn data(&self) -> &T {
        &self.0.data
    }

    pub fn data_mut(&mut self) -> &mut T {
        &mut self.0.data
    }

    #[must_use]
    pub fn engine(&self) -> &Engine {
        &self.0.core.engine
    }

    pub fn set_epoch_deadline(&mut self, delta: u64) {
        self.0.core.set_deadline(delta);
    }

    pub fn set_fuel(&mut self, fuel: u64) -> Result<()> {
        self.0.core.set_fuel(fuel)
    }

    pub fn get_fuel(&self) -> Result<u64> {
        self.0.core.fuel()
    }
}

/// The store of a host function's call, and the instance that calls it.
pub struct Caller<'a, T: 'static> {
    pub(crate) store: StoreContextMut<'a, T>,
    pub(crate) instance: u32,
}

impl<T: 'static> Caller<'_, T> {
    #[must_use]
    pub fn data(&self) -> &T {
        &self.store.0.data
    }

    pub fn data_mut(&mut self) -> &mut T {
        &mut self.store.0.data
    }

    #[must_use]
    pub fn engine(&self) -> &Engine {
        &self.store.0.core.engine
    }

    /// An export of the instance that calls.
    pub fn get_export(&mut self, name: &str) -> Option<crate::Extern> {
        crate::Instance {
            store: self.store.0.core.id,
            index: self.instance,
        }
        .get_export(&mut *self, name)
    }

    pub fn set_fuel(&mut self, fuel: u64) -> Result<()> {
        self.store.set_fuel(fuel)
    }

    pub fn get_fuel(&self) -> Result<u64> {
        self.store.0.core.fuel()
    }

    /// Writes the host reply buffer `(ptr, len)` into the calling native-pointer
    /// instance's [`VmCtx`] (`REPLY_PTR` / `REPLY_LEN`).
    pub fn set_reply(&mut self, ptr: *mut u8, len: u64) -> Result<()> {
        crate::Instance {
            store: self.store.0.core.id,
            index: self.instance,
        }
        .set_reply(&mut *self, ptr, len)
    }
}

/// Anything that a store can be read by.
pub trait AsContext {
    type Data: 'static;
    fn as_context(&self) -> StoreContext<'_, Self::Data>;
}

/// Anything that a store can be changed by.
pub trait AsContextMut: AsContext {
    fn as_context_mut(&mut self) -> StoreContextMut<'_, Self::Data>;
}

macro_rules! context {
    ($($of:ty => |$it:ident| $inner:expr;)*) => {
        $(impl<T: 'static> AsContext for $of {
            type Data = T;
            fn as_context(&self) -> StoreContext<'_, T> {
                let $it = self;
                StoreContext(&$inner)
            }
        })*
    };
}

context! {
    Store<T> => |it| *it.0;
    StoreContext<'_, T> => |it| *it.0;
    StoreContextMut<'_, T> => |it| *it.0;
    Caller<'_, T> => |it| *it.store.0;
}

impl<T: 'static> AsContextMut for Store<T> {
    fn as_context_mut(&mut self) -> StoreContextMut<'_, T> {
        StoreContextMut(&mut self.0)
    }
}

impl<T: 'static> AsContextMut for StoreContextMut<'_, T> {
    fn as_context_mut(&mut self) -> StoreContextMut<'_, T> {
        StoreContextMut(self.0)
    }
}

impl<T: 'static> AsContextMut for Caller<'_, T> {
    fn as_context_mut(&mut self) -> StoreContextMut<'_, T> {
        StoreContextMut(self.store.0)
    }
}

impl<C: AsContext> AsContext for &C {
    type Data = C::Data;
    fn as_context(&self) -> StoreContext<'_, C::Data> {
        C::as_context(self)
    }
}

impl<C: AsContext> AsContext for &mut C {
    type Data = C::Data;
    fn as_context(&self) -> StoreContext<'_, C::Data> {
        C::as_context(self)
    }
}

impl<C: AsContextMut> AsContextMut for &mut C {
    fn as_context_mut(&mut self) -> StoreContextMut<'_, C::Data> {
        C::as_context_mut(self)
    }
}

impl<'a, T: 'static, C: AsContext<Data = T>> From<&'a C> for StoreContext<'a, T> {
    fn from(store: &'a C) -> StoreContext<'a, T> {
        store.as_context()
    }
}

impl<'a, T: 'static, C: AsContext<Data = T>> From<&'a mut C> for StoreContext<'a, T> {
    fn from(store: &'a mut C) -> StoreContext<'a, T> {
        C::as_context(store)
    }
}

impl<'a, T: 'static, C: AsContextMut<Data = T>> From<&'a mut C> for StoreContextMut<'a, T> {
    fn from(store: &'a mut C) -> StoreContextMut<'a, T> {
        store.as_context_mut()
    }
}
