//! One run of the stage.
#![allow(unsafe_code)]

use std::mem::MaybeUninit;

// `codegen/main.rs` compiled it, and no manifest names it.
extern crate hd_front_root as stage;
use stage::rt::{Base, C, PAGES, Stopped};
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
        let base = reserve(2 * REACH).ok_or("no addresses for the front stage's memory")?;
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

impl stage::rt::Host for Calls {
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

    fn give(&mut self, tag: u32, column: stage::rt::Column<'_>) -> Result<(), String> {
        let column = match column {
            stage::rt::Column::Bytes(list) => Column::Bytes(list),
            stage::rt::Column::Halves(list) => Column::Halves(list),
            stage::rt::Column::Words(list) => Column::Words(list),
        };
        self.host.give(tag, column)
    }

    fn hash_seed(&mut self) -> u64 {
        // The seed of a work report's instances (`hd_run_wasmtime`'s
        // `host/rt.rs`): no answer of the stage depends on it.
        0x5EED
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
    /// Makes an instance, which starts with the first [`Instance::resume`].
    ///
    /// # Errors
    /// When the system has no memory for its stack.
    pub fn new(host: Box<dyn Host>) -> Result<Instance, String> {
        let memory = Reserved::new()?;
        let start = memory.0.addr();
        let stack = FiberStack::new(STACK, false).map_err(|why| format!("{why}"))?;
        let fiber = Fiber::new(stack, move |turn, switch: &mut Switch| match turn {
            Turn::Run => run(host, &memory, switch),
            Turn::End => Ok(()),
        });
        let fiber = fiber.map_err(|(why, _)| format!("{why}"))?;
        let watched = Watched {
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
            return Err("the front stage has ended".to_owned());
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
fn run(host: Box<dyn Host>, memory: &Reserved, switch: &mut Switch) -> Result<(), String> {
    let mut calls = Calls { host, switch };
    let mut context = Box::new(MaybeUninit::<C>::zeroed());
    let c = context.as_mut_ptr();
    // SAFETY: the context's globals are numbers, and `base` is written before
    // anything reads it. `calls`, `memory` and `context` outlive the stage's
    // run below, which alone uses the pointers. The reservation covers every
    // address that a load or a store makes, and `commit` the pages it may use.
    unsafe {
        (&raw mut (*c).base).write(Base {
            heap: memory.0,
            exchange: memory.exchange(),
            pages: PAGES,
            host: &raw mut calls,
            commit,
            error: String::new(),
        });
        for (base, pages) in [(memory.0, PAGES[0]), (memory.exchange(), PAGES[1])] {
            if !commit(base, (pages as usize) << 16) {
                return Err("no memory for the front stage".to_owned());
            }
        }
        for (at, bytes) in stage::DATA {
            memory
                .0
                .add(*at as usize)
                .copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        }
        stage::rt::start(c);
    }
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: as above.
        unsafe {
            stage::init(c);
            stage::poll(c, 0)
        }
    }));
    // SAFETY: `base` was written above, and nothing holds the text.
    let error = unsafe { std::ptr::read(&raw const (*c).base.error) };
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
        "the `front` stage ended with status {status}: {why}"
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
