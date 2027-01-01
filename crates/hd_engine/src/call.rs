//! Calls between the host and compiled code, both ways.
#![allow(unsafe_code)]

use std::future::Future;
use std::marker::PhantomData;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::sync::atomic::AtomicU32;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use crate::layout::{EVERY_REQUEST, REQUEST, Request};
use crate::os::{Running, os_notify, os_wait_u32};
use crate::store::{
    AsContextMut, Caller, ContextBacking, Core, Inner, Link, StoreContextMut, UpdateDeadline,
};
use crate::switch::{Activation, CALLS, RETURNED, enter, resume};
use crate::types::{FuncType, Val, ValType};
use crate::{AsContext, Error, Result, Trap};

type Sync<T> = dyn Fn(Caller<'_, T>, &[Val], &mut [Val]) -> Result<()> + Send + std::marker::Sync;
type Waits<T> = dyn for<'a> Fn(
        Caller<'a, T>,
        &'a [Val],
        &'a mut [Val],
    ) -> Box<dyn Future<Output = Result<()>> + Send + 'a>
    + Send
    + std::marker::Sync;

pub(crate) enum Run<T: 'static> {
    Sync(Box<Sync<T>>),
    /// One that can wait.
    Async(Box<Waits<T>>),
    /// A function of another memory's instance.
    Other(Func),
}

pub(crate) struct HostFunc<T: 'static> {
    pub ty: FuncType,
    pub run: Run<T>,
}

/// A function of a store.
#[derive(Clone, Copy, Debug)]
pub struct Func {
    pub(crate) store: u64,
    pub(crate) place: Place,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Place {
    /// A function that an instance defines.
    Code {
        instance: u32,
        /// Which of those that the outside knows (`Meta::known`).
        known: u32,
    },
    Host(u32),
}

impl Func {
    /// A host function of the store.
    pub fn new<T: 'static>(
        mut store: impl AsContextMut<Data = T>,
        ty: FuncType,
        func: impl Fn(Caller<'_, T>, &[Val], &mut [Val]) -> Result<()>
        + Send
        + std::marker::Sync
        + 'static,
    ) -> Func {
        let func = HostFunc {
            ty,
            run: Run::Sync(Box::new(func)),
        };
        Func::of(store.as_context_mut().0, Arc::new(func))
    }

    pub(crate) fn of<T>(store: &mut Inner<T>, func: Arc<HostFunc<T>>) -> Func {
        store.hosts.push(func);
        let index = store.hosts.len() as u32 - 1;
        Func {
            store: store.core.id,
            place: Place::Host(index),
        }
    }

    pub fn ty(&self, store: impl AsContext) -> FuncType {
        self.type_in(store.as_context().0)
    }

    pub(crate) fn type_in<T>(&self, store: &Inner<T>) -> FuncType {
        match self.place {
            Place::Code { instance, known } => store.core.instances[instance as usize]
                .module
                .0
                .meta
                .signature(known)
                .clone(),
            Place::Host(index) => store.hosts[index as usize].ty.clone(),
        }
    }

    pub fn call(
        &self,
        mut store: impl AsContextMut,
        params: &[Val],
        results: &mut [Val],
    ) -> Result<()> {
        now(self.run(store.as_context_mut().0, params, results))
    }

    pub async fn call_async<T: Send + 'static>(
        &self,
        mut store: impl AsContextMut<Data = T>,
        params: &[Val],
        results: &mut [Val],
    ) -> Result<()> {
        Movable(self.run(store.as_context_mut().0, params, results)).await
    }

    async fn run<T: 'static>(
        &self,
        store: &mut Inner<T>,
        params: &[Val],
        results: &mut [Val],
    ) -> Result<()> {
        let ty = self.type_in(store);
        if !ty.params().eq(params.iter().map(Val::ty)) || ty.results().len() != results.len() {
            return Err(Error::msg(
                "a function was called with values of other types",
            ));
        }
        let mut buffer = vec![0; params.len().max(results.len())];
        for (slot, param) in buffer.iter_mut().zip(params) {
            *slot = param.raw();
        }
        self.run_raw(store, &mut buffer).await?;
        for ((result, slot), ty) in results.iter_mut().zip(buffer).zip(ty.results()) {
            *result = Val::from_raw(ty, slot);
        }
        Ok(())
    }

    /// Runs the function on parameters in `buffer`, and leaves the results
    /// there. It has room for either.
    async fn run_raw<T: 'static>(&self, store: &mut Inner<T>, buffer: &mut [u128]) -> Result<()> {
        if self.store != store.core.id {
            return Err(Error::msg(
                "a function was called with another store than its own",
            ));
        }
        match self.place {
            Place::Code { instance, known } => {
                drive(store, instance, known, buffer.as_mut_ptr()).await
            }
            Place::Host(index) => {
                let func = Arc::clone(&store.hosts[index as usize]);
                // SAFETY: the buffer has room for the parameters and results.
                unsafe { answer(store, &func, u32::MAX, buffer.as_mut_ptr()).await }
            }
        }
    }

    pub fn typed<Params: WasmParams, Results: WasmResults>(
        &self,
        store: impl AsContext,
    ) -> Result<TypedFunc<Params, Results>> {
        let ty = self.ty(store);
        if !ty.params().eq(Params::TYPES.iter().copied())
            || !ty.results().eq(Results::TYPES.iter().copied())
        {
            return Err(Error::msg(format!("the function's type is {ty:?}")));
        }
        Ok(TypedFunc {
            func: *self,
            types: PhantomData,
        })
    }
}

/// A function whose type Rust knows.
pub struct TypedFunc<Params, Results> {
    func: Func,
    types: PhantomData<fn(Params) -> Results>,
}

impl<Params, Results> Clone for TypedFunc<Params, Results> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Params, Results> Copy for TypedFunc<Params, Results> {}

impl<Params: WasmParams, Results: WasmResults> TypedFunc<Params, Results> {
    #[must_use]
    pub fn func(&self) -> &Func {
        &self.func
    }

    pub fn call(&self, mut store: impl AsContextMut, params: Params) -> Result<Results> {
        now(self.run(store.as_context_mut().0, params))
    }

    pub async fn call_async<T: Send + 'static>(
        &self,
        mut store: impl AsContextMut<Data = T>,
        params: Params,
    ) -> Result<Results> {
        Movable(self.run(store.as_context_mut().0, params)).await
    }

    async fn run<T: 'static>(&self, store: &mut Inner<T>, params: Params) -> Result<Results> {
        let mut buffer = [0; MOST];
        params.put(&mut buffer);
        self.func.run_raw(store, &mut buffer).await?;
        Ok(Results::take(&buffer))
    }
}

/// The most values of a [`WasmParams`] or a [`WasmResults`].
const MOST: usize = 4;

mod sealed {
    /// A list of values that Rust knows the types of.
    pub trait Values {
        const TYPES: &'static [super::ValType];
        fn put(self, to: &mut [u128]);
        fn take(from: &[u128]) -> Self;
    }
}

use sealed::Values;

pub trait WasmParams: Values + Send {}
impl<V: Values + Send> WasmParams for V {}
pub trait WasmResults: Values + Send {}
impl<V: Values + Send> WasmResults for V {}

/// A value that Rust knows the type of.
trait Value: Copy {
    const TYPE: ValType;
    fn put(self) -> u128;
    fn take(from: u128) -> Self;
}

macro_rules! value {
    ($($of:ty, $ty:ident, $bits:ty, $put:expr, $take:expr;)*) => {
        $(impl Value for $of {
            const TYPE: ValType = ValType::$ty;
            fn put(self) -> u128 {
                let put: fn($of) -> $bits = $put;
                u128::from(put(self))
            }
            fn take(from: u128) -> $of {
                let take: fn($bits) -> $of = $take;
                take(from as $bits)
            }
        }
        impl Values for $of {
            const TYPES: &'static [ValType] = &[ValType::$ty];
            fn put(self, to: &mut [u128]) {
                to[0] = Value::put(self);
            }
            fn take(from: &[u128]) -> $of {
                Value::take(from[0])
            }
        })*
    };
}

value! {
    i32, I32, u32, i32::cast_unsigned, u32::cast_signed;
    u32, I32, u32, |x| x, |x| x;
    i64, I64, u64, i64::cast_unsigned, u64::cast_signed;
    u64, I64, u64, |x| x, |x| x;
    f32, F32, u32, f32::to_bits, f32::from_bits;
    f64, F64, u64, f64::to_bits, f64::from_bits;
}

macro_rules! values {
    ($($name:ident $index:tt),*) => {
        #[allow(unused_variables, clippy::unused_unit)]
        impl<$($name: Value),*> Values for ($($name,)*) {
            const TYPES: &'static [ValType] = &[$($name::TYPE),*];
            fn put(self, to: &mut [u128]) {
                $(to[$index] = self.$index.put();)*
            }
            fn take(from: &[u128]) -> Self {
                ($($name::take(from[$index]),)*)
            }
        }
    };
}

values!();
values!(A 0);
values!(A 0, B 1);
values!(A 0, B 1, C 2);
values!(A 0, B 1, C 2, D 3);

/// Ends a call that nothing can wait in.
fn now<R>(call: impl Future<Output = Result<R>>) -> Result<R> {
    match pin!(call).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => Err(Error::msg("a host function waits in a call that cannot")),
    }
}

/// A call that any thread may go on with.
struct Movable<F>(F);

// SAFETY: what a call holds is the store, whose data is `Send`, and pointers
// into it. No code runs while it waits, and nothing it keeps is a thread's:
// `Running` lives only while code runs.
unsafe impl<F> Send for Movable<F> {}

impl<F: Future> Future for Movable<F> {
    type Output = F::Output;
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<F::Output> {
        // SAFETY: the only field stays where it is.
        unsafe { self.map_unchecked_mut(|call| &mut call.0) }.poll(context)
    }
}

/// Gives the store back what it had of the activation below, however a call
/// ends: its future may go before it does.
struct Nested {
    core: *mut Core,
    activation: Activation,
    top: usize,
}

impl Drop for Nested {
    fn drop(&mut self) {
        // SAFETY: the call that made this has borrowed the store.
        unsafe {
            *(*self.core).activation = self.activation;
            (*self.core).top = self.top;
        }
    }
}

/// Runs a function of an instance to its end, and the host functions that it
/// calls. `buffer` holds the parameters, and then the results.
async fn drive<T: 'static>(
    store: &mut Inner<T>,
    instance: u32,
    known: u32,
    buffer: *mut u128,
) -> Result<()> {
    store.core.prepare()?;
    let data = &store.core.instances[instance as usize];
    let (ctx_ptr, native_mem) = match data.backing {
        ContextBacking::Heap(heap) => (store.core.heaps[heap as usize].address(), 0u8),
        ContextBacking::VmCtx(vmctx) => (store.core.vmctxs[vmctx as usize].as_ptr(), 1u8),
    };
    let module = &data.module.0;
    let (entry, callee) = module.entry(known);
    let code_base = module.code_base();
    let code_len = module.code_len();
    let traps = module.traps();
    let traps_ptr = traps.as_ptr();
    let traps_len = traps.len();
    let nested = Nested {
        core: &raw mut store.core,
        activation: *store.core.activation,
        top: store.core.top,
    };
    let activation = &raw mut *store.core.activation;
    // SAFETY: `activation` is uniquely owned here before guest code starts.
    unsafe {
        (*activation).code_base = code_base;
        (*activation).code_len = code_len;
        (*activation).traps_ptr = traps_ptr;
        (*activation).traps_len = traps_len;
        (*activation).native_mem = native_mem;
    }
    // A new activation's frames go below the code that called the host.
    let stack = nested.top & !15;
    let mut left = {
        let _running = Running::new(activation);
        // SAFETY: the entry is of the function's type, and the instance and
        // the stack are of this store, which nothing else has.
        unsafe { enter(activation, stack, entry, callee, buffer, ctx_ptr) }
    };
    loop {
        match left {
            RETURNED => return Ok(()),
            CALLS => {
                let Activation {
                    code,
                    number,
                    buffer,
                    ..
                } = *store.core.activation;
                store.core.top = code;
                // SAFETY: the code that called has made the buffer for what
                // it calls.
                if let Err(error) = unsafe { host_call(store, number, buffer).await } {
                    let trace = store.core.trace_call();
                    return Err(error.with_backtrace(trace));
                }
            }
            _ => {
                let trap = if store.core.activation.trap == crate::trap::TRAP_LOOKUP_SIGILL {
                    let pc = store.core.activation.pc;
                    crate::code::module_at(pc)
                        .and_then(|module| module.0.trap_at(pc))
                        .and_then(Trap::from_code)
                        .or(Some(Trap::UnreachableCodeReached))
                } else {
                    Trap::from_code(store.core.activation.trap)
                };
                let trace = store.core.trace_trap();
                if trap == Some(Trap::StackOverflow) {
                    crate::os::reset_stack_guard(&store.core.activation);
                }
                return Err(
                    Error::new(trap.unwrap_or(Trap::MemoryOutOfBounds)).with_backtrace(trace)
                );
            }
        }
        let _running = Running::new(activation);
        // SAFETY: the code has left to call the host, which has answered.
        left = unsafe { resume(activation) };
    }
}

/// Runs what code asked for by `number`.
///
/// # Safety
/// `buffer` is of a call of that number.
async unsafe fn host_call<T: 'static>(
    store: &mut Inner<T>,
    number: u64,
    buffer: *mut u128,
) -> Result<()> {
    if number >= REQUEST {
        let index = (number - REQUEST) as usize;
        let request = *EVERY_REQUEST
            .get(index)
            .ok_or_else(|| Error::msg(format!("unknown engine request {index}")))?;
        // SAFETY: the caller's promise.
        let args = unsafe { &mut *buffer.cast::<[u128; 6]>() };
        let result = serve(store, request, args.map(|arg| arg as u64))?;
        args[0] = result.into();
        return Ok(());
    }
    let Link { func, instance } = &store.links[number as usize];
    let (func, instance) = (Arc::as_ptr(func), *instance);
    // SAFETY: a store keeps its links as long as it lives, which spares each
    // call a count; and the caller's promise.
    unsafe { answer(store, &*func, instance, buffer).await }
}

/// Calls a host function with the values of `buffer`.
///
/// # Safety
/// `buffer` has room for its parameters and its results, and holds the former.
async unsafe fn answer<T: 'static>(
    store: &mut Inner<T>,
    func: &HostFunc<T>,
    instance: u32,
    buffer: *mut u128,
) -> Result<()> {
    if let Run::Other(other) = &func.run {
        let length = func.ty.params().len().max(func.ty.results().len());
        // SAFETY: the caller's promise.
        let buffer = unsafe { std::slice::from_raw_parts_mut(buffer, length) };
        return Box::pin(other.run_raw(store, buffer)).await;
    }
    // Few functions have more values, so most calls allocate nothing.
    let (mut few, mut many) = ([Val::I32(0); 12], Vec::new());
    let (params, results) = (func.ty.params().len(), func.ty.results().len());
    let values = if params + results <= few.len() {
        &mut few[..params + results]
    } else {
        many.resize(params + results, Val::I32(0));
        &mut many[..]
    };
    for (k, ty) in func.ty.params().enumerate() {
        // SAFETY: the caller's promise.
        values[k] = Val::from_raw(ty, unsafe { buffer.add(k).read() });
    }
    let (given, out) = values.split_at_mut(params);
    for (slot, ty) in out.iter_mut().zip(func.ty.results()) {
        *slot = Val::from_raw(ty, 0);
    }
    let caller = Caller {
        store: StoreContextMut(store),
        instance,
    };
    match &func.run {
        Run::Sync(run) => run(caller, given, out)?,
        Run::Async(run) => Box::into_pin(run(caller, given, out)).await?,
        Run::Other(_) => {}
    }
    for (k, (value, ty)) in out.iter().zip(func.ty.results()).enumerate() {
        if value.ty() != ty {
            return Err(Error::msg("a host function gave a result of another type"));
        }
        // SAFETY: the caller's promise.
        unsafe { buffer.add(k).write(value.raw()) };
    }
    Ok(())
}

/// Does what the engine does for code.
fn serve<T: 'static>(store: &mut Inner<T>, request: Request, args: [u64; 6]) -> Result<u64> {
    let instance = args[0] as usize;
    let core = &mut store.core;
    let heap = |core: &Core| {
        let memory = core.instances[instance].memories[args[1] as usize];
        memory as usize
    };
    match request {
        Request::Epoch => {
            match store.on_epoch.take() {
                None => return Err(Trap::Interrupt.into()),
                Some(mut callback) => {
                    let next = callback(StoreContextMut(store));
                    store.on_epoch.get_or_insert(callback);
                    match next? {
                        UpdateDeadline::Continue(delta) => store.core.set_deadline(delta),
                        UpdateDeadline::Interrupt => return Err(Trap::Interrupt.into()),
                    }
                }
            }
            Ok(0)
        }
        Request::MemoryGrow => {
            let heap = &core.heaps[heap(core)];
            Ok(heap.grow(args[2]).unwrap_or(u64::MAX))
        }
        Request::MemoryInit => {
            let [_, _, segment, to, from, length] = args;
            let data = &core.instances[instance];
            let bytes = if data.dropped[segment as usize] {
                &[]
            } else {
                data.module.0.data(segment as usize)
            };
            let end = from.checked_add(length).ok_or(Trap::MemoryOutOfBounds)?;
            let bytes = bytes
                .get(from as usize..end as usize)
                .ok_or(Trap::MemoryOutOfBounds)?;
            core.heaps[heap(core)].write(to, bytes)?;
            Ok(0)
        }
        Request::DataDrop => {
            core.instances[instance].dropped[args[1] as usize] = true;
            Ok(0)
        }
        Request::Wait => {
            let [_, _, address, expected, timeout, _] = args;
            let Some(memory) = &core.heaps[heap(core)].shared else {
                return Err(Trap::AtomicWaitNonSharedMemory.into());
            };
            // A negative time is no limit.
            let timeout = i64::try_from(timeout)
                .ok()
                .map(|n| Duration::from_nanos(n.cast_unsigned()));
            Ok(memory.atomic_wait32(address, expected as u32, timeout)? as u64)
        }
        Request::Notify => {
            let [_, _, address, count, ..] = args;
            let heap = &core.heaps[heap(core)];
            if let Some(memory) = &heap.shared {
                return Ok(memory.atomic_notify(address, count as u32)?.into());
            }
            if !address.is_multiple_of(4) {
                return Err(Trap::HeapMisaligned.into());
            }
            if !heap.has(address, 4) {
                return Err(Trap::MemoryOutOfBounds.into());
            }
            Ok(0)
        }
        Request::OsAlloc => {
            let [bytes, align, ..] = args;
            let (Ok(bytes), Ok(align)) = (usize::try_from(bytes), usize::try_from(align)) else {
                return Ok(0);
            };
            Ok(core.segments.take(bytes, align) as u64)
        }
        Request::OsFree => {
            let [ptr, bytes, ..] = args;
            if let (Ok(addr), Ok(bytes)) = (usize::try_from(ptr), usize::try_from(bytes)) {
                // SAFETY: native guest code passes a pointer/size previously
                // returned by `Request::OsAlloc`.
                unsafe { core.segments.give(addr as *mut u8, bytes) };
            }
            Ok(0)
        }
        Request::OsWait => {
            let [addr, expected, timeout, ..] = args;
            let Ok(addr) = usize::try_from(addr) else {
                return Err(Trap::MemoryOutOfBounds.into());
            };
            // A negative timeout means no deadline (infinite wait).
            let timeout = i64::try_from(timeout)
                .ok()
                .map(|n| Duration::from_nanos(n.cast_unsigned()));
            // SAFETY: native guest code passes a live 4-byte-aligned address;
            // `os_wait_u32` rejects null and unaligned addresses with a `Trap`.
            let result =
                unsafe { os_wait_u32(addr as *const AtomicU32, expected as u32, timeout)? };
            Ok(result as u64)
        }
        Request::OsNotify => {
            let [addr, count, ..] = args;
            let Ok(addr) = usize::try_from(addr) else {
                return Err(Trap::MemoryOutOfBounds.into());
            };
            // SAFETY: native guest code passes a live 4-byte-aligned address;
            // `os_notify` rejects null and unaligned addresses with a `Trap`.
            let woken = unsafe { os_notify(addr as *const AtomicU32, count as u32)? };
            Ok(u64::from(woken))
        }
    }
}
