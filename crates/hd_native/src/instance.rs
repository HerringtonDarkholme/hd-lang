//! One run of a stage.
#![allow(unsafe_code)]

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

/// The room before the heap, which the stage's context ends (`rt::Stage`).
const FRONT: usize = 64 << 10;

const RESERVED: usize = FRONT + 2 * REACH;

/// The memories behind one reservation: the context, the heap, then the
/// buffer.
struct Reserved(*mut u8);

// SAFETY: it is addresses, which any thread may use, and one owner's.
unsafe impl Send for Reserved {}

impl Reserved {
    fn new() -> Result<Reserved, String> {
        let base = reserve(RESERVED).ok_or("no addresses for a stage's memory")?;
        Ok(Reserved(base))
    }

    fn heap(&self) -> *mut u8 {
        // SAFETY: the reservation holds the front and both memories.
        unsafe { self.0.add(FRONT) }
    }

    fn exchange(&self) -> *mut u8 {
        // SAFETY: as above.
        unsafe { self.0.add(FRONT + REACH) }
    }

    /// The zeroed memory of a stage's context, of `size` bytes, or none when
    /// the system has none.
    fn context(&self, size: usize) -> Option<*mut Base> {
        assert!(size <= FRONT, "a stage's context has no room");
        // SAFETY: it is in the front.
        commit(self.0, FRONT).then(|| unsafe { self.heap().sub(size) }.cast())
    }
}

impl Drop for Reserved {
    fn drop(&mut self) {
        // SAFETY: `reserve` made it with this length, and the instance that
        // used it is gone.
        unsafe { release(self.0, RESERVED) };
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
        | Program::Lex
        | Program::Lint
        | Program::Diag
        | Program::Doc
        | Program::AbiModel
        | Program::TirView
        | Program::Lsp
        | Program::Hd => None,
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
            memory: (start, start + RESERVED),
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
    let context = memory.context(stage.context);
    let c = context.ok_or_else(|| format!("no memory for the `{}` stage", stage.name))?;
    let heap = memory.heap();
    // SAFETY: the context's globals are numbers, and its first part is written
    // before anything reads it. `calls` and `memory` outlive the stage's run
    // below, which alone uses the pointers. The reservation covers
    // every address that a load or a store makes, and `commit` the pages it
    // may use.
    unsafe {
        c.write(Base {
            heap,
            exchange: memory.exchange(),
            pages: stage.pages,
            host: &raw mut calls,
            commit,
            error: String::new(),
        });
        for (base, pages) in [heap, memory.exchange()].into_iter().zip(stage.pages) {
            if !commit(base, (pages as usize) << 16) {
                return Err(format!("no memory for the `{}` stage", stage.name));
            }
        }
        for (at, bytes) in stage.data {
            let to = heap.add(*at as usize);
            to.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        }
        (stage.start)(heap);
    }
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: as above.
        unsafe {
            (stage.init)(heap);
            (stage.poll)(heap, 0)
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
