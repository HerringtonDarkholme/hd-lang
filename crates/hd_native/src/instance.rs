//! One run of a stage.
#![allow(unsafe_code)]

use std::alloc::Layout;

use hd_stages::Program;
// `codegen/main.rs` compiled these, and no manifest names them.
extern crate hd_code_root as code;
extern crate hd_front_root as front;
extern crate hd_host_abi_root as host_abi;
extern crate hd_native_rt as rt;
extern crate hd_opt_root as opt;
extern crate hd_packages_root as packages;
use rt::{Base, Stage, Stopped};
use wasmtime_internal_fiber::{Fiber, FiberStack, Suspend};

#[cfg(unix)]
use super::fault::bounds;
use super::fault::{Watched, watch};
use super::{Column, Host};

/// What a resumed instance is told: to go on, or to end now.
enum Turn {
    Run,
    End,
}

type Switch = Suspend<Turn, (), Result<(), String>>;

/// The stage's stack, as large as on Wasmtime: that of its Wasm code, and
/// what a thread that compiles has, for the driver's answers
/// (`hd_run_wasmtime`'s `engine.rs`).
const STACK: usize = (16 << 20) + (32 << 20);

/// The bytes that an address and its offset reach, each below 4 GB, and a
/// page more for the last access's own bytes.
const REACH: usize = (8 << 30) + (64 << 10);

/// The memories behind one reservation: the heap, then the buffer.
struct Reserved(*mut u8);

// SAFETY: it is addresses, which any thread may use, and one owner's.
unsafe impl Send for Reserved {}

impl Reserved {
    fn new() -> Result<Reserved, String> {
        let base = reserve(2 * REACH).ok_or("no addresses for a stage's memory")?;
        Ok(Reserved(base))
    }

    fn exchange(&self) -> *mut u8 {
        // SAFETY: the reservation is twice as long.
        unsafe { self.0.add(REACH) }
    }
}

impl Drop for Reserved {
    fn drop(&mut self) {
        // SAFETY: `reserve` made it with this length, and the instance that
        // used it is gone.
        unsafe { release(self.0, 2 * REACH) };
    }
}

/// The fiber's side of the host's calls.
struct Calls {
    host: Box<dyn Host>,
    /// `run`'s own, which outlives this.
    switch: *mut Switch,
}

impl rt::Host for Calls {
    fn ask(&mut self, request: &[u8]) -> Result<usize, String> {
        loop {
            if let Some(length) = self.host.ask(request)? {
                return Ok(length);
            }
            // SAFETY: the stage runs on this fiber, and nothing else uses it.
            if let Turn::End = unsafe { (*self.switch).suspend(()) } {
                return Err("its driver ended it".to_owned());
            }
        }
    }

    fn answer(&mut self, into: &mut [u8]) -> Result<(), String> {
        self.host.answer(into)
    }

    fn give(&mut self, tag: u32, column: rt::Column<'_>) -> Result<(), String> {
        let column = match column {
            rt::Column::Bytes(list) => Column::Bytes(list),
            rt::Column::Halves(list) => Column::Halves(list),
            rt::Column::Words(list) => Column::Words(list),
        };
        self.host.give(tag, column)
    }

    fn hash_seed(&mut self) -> u64 {
        // The seed of a work report's instances (`hd_run_wasmtime`'s
        // `host/rt.rs`): no answer of the stage depends on it.
        0x5EED
    }
}

/// The machine code of `program`, which those that a build runs have.
fn stage(program: Program) -> Option<&'static Stage> {
    match program {
        Program::Front => Some(&front::STAGE),
        Program::Opt => Some(&opt::STAGE),
        Program::Code => Some(&code::STAGE),
        Program::Packages => Some(&packages::STAGE),
        Program::HostAbi => Some(&host_abi::STAGE),
        // Each runs for a command of its own, and is small.
        Program::Syntax
        | Program::Format
        | Program::Lex
        | Program::Lint
        | Program::Diag
        | Program::Doc
        | Program::AbiModel
        | Program::TirView => None,
    }
}

/// An instance that waits for its next job, until it ends.
pub struct Instance {
    fiber: Fiber<'static, Turn, (), Result<(), String>>,
    watched: Watched,
}

// SAFETY: the fiber's closure owns all it uses, which is `Send` or made on
// its own stack, and only the thread that holds the instance runs it.
unsafe impl Send for Instance {}

impl Instance {
    /// Makes an instance of `program`, or none if this build runs its module.
    /// It starts with the first [`Instance::resume`].
    ///
    /// # Errors
    /// When the system has no memory for its stack.
    #[must_use]
    pub fn new(program: Program, host: Box<dyn Host>) -> Option<Result<Instance, String>> {
        stage(program).map(|stage| Instance::of(stage, host))
    }

    fn of(stage: &'static Stage, host: Box<dyn Host>) -> Result<Instance, String> {
        let memory = Reserved::new()?;
        let start = memory.0.addr();
        let stack = FiberStack::new(STACK, false).map_err(|why| format!("{why}"))?;
        let fiber = Fiber::new(stack, move |turn, switch: &mut Switch| match turn {
            Turn::Run => run(stage, host, &memory, switch),
            Turn::End => Ok(()),
        });
        let fiber = fiber.map_err(|(why, _)| format!("{why}"))?;
        let watched = Watched {
            stage: stage.name,
            memory: (start, start + 2 * REACH),
            #[cfg(unix)]
            guard: bounds(fiber.stack().guard_range()),
        };
        Ok(Instance { fiber, watched })
    }

    /// Runs the stage until it waits for a job, which is true, or ends.
    ///
    /// # Errors
    /// Why the stage stopped, with what it wrote to standard error.
    pub fn resume(&mut self) -> Result<bool, String> {
        if self.fiber.done() {
            return Err(format!("the `{}` stage has ended", self.watched.stage));
        }
        match watch(self.watched, || self.fiber.resume(Turn::Run)) {
            Err(()) => Ok(true),
            Ok(ended) => ended.map(|()| false),
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        // What waits on the fiber's stack is dropped there.
        if !self.fiber.done() {
            let _ = self.fiber.resume(Turn::End);
        }
    }
}

/// The zeroed memory of a stage's context.
struct Context(*mut Base, Layout);

impl Context {
    fn new(size: usize) -> Result<Context, String> {
        // Its globals are of 16 bytes at most.
        let layout = Layout::from_size_align(size, 16).map_err(|why| format!("{why}"))?;
        // SAFETY: it holds a `Base` at least, so its size is not zero.
        let at = unsafe { std::alloc::alloc_zeroed(layout) };
        if at.is_null() {
            std::alloc::handle_alloc_error(layout);
        }
        Ok(Context(at.cast(), layout))
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: `new` made it so.
        unsafe { std::alloc::dealloc(self.0.cast(), self.1) };
    }
}

/// The stage's `main`, on the fiber.
///
/// cost: the stage's work, and a copy of its data segments.
fn run(
    stage: &'static Stage,
    host: Box<dyn Host>,
    memory: &Reserved,
    switch: &mut Switch,
) -> Result<(), String> {
    let mut calls = Calls { host, switch };
    let context = Context::new(stage.context)?;
    let c = context.0;
    // SAFETY: the context's globals are numbers, and its first part is written
    // before anything reads it. `calls`, `memory` and `context` outlive the
    // stage's run below, which alone uses the pointers. The reservation covers
    // every address that a load or a store makes, and `commit` the pages it
    // may use.
    unsafe {
        c.write(Base {
            heap: memory.0,
            exchange: memory.exchange(),
            pages: stage.pages,
            host: &raw mut calls,
            commit,
            error: String::new(),
        });
        for (base, pages) in [memory.0, memory.exchange()].into_iter().zip(stage.pages) {
            if !commit(base, (pages as usize) << 16) {
                return Err(format!("no memory for the `{}` stage", stage.name));
            }
        }
        for (at, bytes) in stage.data {
            let to = memory.0.add(*at as usize);
            to.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        }
        (stage.start)(c);
    }
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: as above.
        unsafe {
            (stage.init)(c);
            (stage.poll)(c, 0)
        }
    }));
    // SAFETY: `base` was written above, and nothing holds the text.
    let error = unsafe { std::ptr::read(&raw const (*c).error) };
    let (status, why) = match ran {
        Ok(0) => return Ok(()),
        Ok(status) => (status, String::new()),
        // 101, as a panic of the stage ends its program.
        Err(payload) => match payload.downcast::<Stopped>() {
            Ok(why) => (101, why.0),
            // A bug of the driver's answer: its own report is the panic's.
            Err(payload) => std::panic::resume_unwind(payload),
        },
    };
    // A panic says why before its trap does.
    let why = if error.is_empty() {
        &why
    } else {
        error.trim_end()
    };
    Err(format!(
        "the `{}` stage ended with status {status}: {why}",
        stage.name
    ))
}

#[cfg(unix)]
fn reserve(length: usize) -> Option<*mut u8> {
    use rustix::mm::{MapFlags, ProtFlags, mmap_anonymous};
    let flags = MapFlags::PRIVATE | MapFlags::NORESERVE;
    // SAFETY: a new mapping at an address the system picks.
    unsafe { mmap_anonymous(std::ptr::null_mut(), length, ProtFlags::empty(), flags) }
        .ok()
        .map(<*mut _>::cast)
}

#[cfg(unix)]
fn commit(at: *mut u8, length: usize) -> bool {
    use rustix::mm::{MprotectFlags, mprotect};
    // SAFETY: the pages are the instance's own, inside its reservation.
    unsafe {
        mprotect(
            at.cast(),
            length,
            MprotectFlags::READ | MprotectFlags::WRITE,
        )
    }
    .is_ok()
}

#[cfg(unix)]
unsafe fn release(at: *mut u8, length: usize) {
    // SAFETY: the caller's.
    let _ = unsafe { rustix::mm::munmap(at.cast(), length) };
}

#[cfg(windows)]
fn reserve(length: usize) -> Option<*mut u8> {
    use windows_sys::Win32::System::Memory::{MEM_RESERVE, PAGE_NOACCESS, VirtualAlloc};
    // SAFETY: a new reservation at an address the system picks.
    let base = unsafe { VirtualAlloc(std::ptr::null(), length, MEM_RESERVE, PAGE_NOACCESS) };
    (!base.is_null()).then(|| base.cast())
}

#[cfg(windows)]
fn commit(at: *mut u8, length: usize) -> bool {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, PAGE_READWRITE, VirtualAlloc};
    // SAFETY: the pages are the instance's own, inside its reservation.
    !unsafe { VirtualAlloc(at.cast(), length, MEM_COMMIT, PAGE_READWRITE) }.is_null()
}

#[cfg(windows)]
unsafe fn release(at: *mut u8, _: usize) {
    use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
    // SAFETY: the caller's.
    unsafe { VirtualFree(at.cast(), 0, MEM_RELEASE) };
}
