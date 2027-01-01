//! One run of a stage.
#![allow(unsafe_code)]

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, PoisonError};

use hd_stages::Program;
// `codegen/main.rs` compiled these, and no manifest names them.
extern crate hd_cache_root as cache;
extern crate hd_code_root as code;
extern crate hd_front_root as front;
extern crate hd_host_abi_root as host_abi;
extern crate hd_native_rt as rt;
extern crate hd_opt_root as opt;
use rt::{Base, Stage};
use wasmtime_internal_fiber::{Fiber, FiberStack, Suspend};

#[cfg(unix)]
use super::fault::bounds;
use super::fault::{Watched, watch};
use super::{Host, Made};

/// What a resumed instance is told: to go on, or to end now.
enum Turn {
    Run,
    End,
}

type Switch = Suspend<Turn, (), Result<(), String>>;

/// The stage's stack, as large as on `hd_engine`: that of its Wasm code, and
/// what a thread that compiles has, for the driver's answers
/// (`hd_host`'s `engine.rs`).
const STACK: usize = (16 << 20) + (32 << 20);

/// What a memory gets from the system at once, and where it starts: a huge
/// page of x86-64 and of ARM64 with pages of 4 KB. Three quarters of the page
/// faults of a build were those of the stages' heaps, a fault for each 4 KB.
/// So an access past the memory's end is not caught in its last step, nor where
/// an earlier instance had memory, but it reaches nothing else.
const STEP: usize = 2 << 20;

/// The bytes that an address and its offset reach, each below 4 GB, and a
/// step more for the last access's own bytes.
const REACH: usize = (8 << 30) + STEP;

/// The room before the heap, which the stage's context ends (`rt::Stage`).
const FRONT: usize = 64 << 10;

/// The front, up to where a step starts, and both memories.
const RESERVED: usize = FRONT + STEP + 2 * REACH;

/// The most bytes of one instance's memories that the next one gets, and of
/// all those that wait for one. A small program's stages use 16 to 32 MB each,
/// so those of eight threads fit.
const KEPT: usize = 64 << 20;
const ALL_KEPT: usize = 256 << 20;

/// The part of a stack that the next instance gets as it is. Few go deeper.
#[cfg(unix)]
const STACK_KEPT: usize = 256 << 10;

/// What instances that ended leave to those that start: a build of a small
/// program starts one for every few milliseconds of work, and half of the
/// kernel's time went to pages for them. Wasmtime's pooling allocator keeps an
/// instance's memory so (`linear_memory_keep_resident`), and clears what it
/// kept. That costs as much as the new pages did, so here only what a stage
/// reads before it writes it is cleared (`rt::Base::grow`, [`run`]).
///
/// cost: a lock for each start and end, and up to `ALL_KEPT` bytes that wait.
struct Kept {
    memories: Vec<Reserved>,
    stacks: Vec<FiberStack>,
}

fn kept() -> std::sync::MutexGuard<'static, Kept> {
    static KEPT: Mutex<Kept> = Mutex::new(Kept {
        memories: Vec::new(),
        stacks: Vec::new(),
    });
    KEPT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The memories behind one reservation: the context, the heap, then the
/// buffer.
struct Reserved {
    base: *mut u8,
    /// How many bytes of the heap and of the buffer an instance may have
    /// written.
    used: [usize; 2],
}

// SAFETY: it is addresses, which any thread may use, and one owner's.
unsafe impl Send for Reserved {}

impl Reserved {
    /// The memory that an instance left last, whose pages are the likeliest to
    /// be in the processor's cache, or a new one.
    fn new() -> Result<Reserved, String> {
        let left = kept().memories.pop();
        if let Some(memory) = left {
            return Ok(memory);
        }
        let base = reserve(RESERVED).ok_or("no addresses for a stage's memory")?;
        let used = [0; 2];
        Ok(Reserved { base, used })
    }

    fn size(&self) -> usize {
        self.used.iter().sum()
    }

    /// The heap, at the first step after the front.
    fn heap(&self) -> *mut u8 {
        let front = self.base.wrapping_add(FRONT);
        front.wrapping_add(front.addr().wrapping_neg() % STEP)
    }

    fn exchange(&self) -> *mut u8 {
        // SAFETY: the reservation holds the front and both memories.
        unsafe { self.heap().add(REACH) }
    }

    /// The zeroed memory of a stage's context, of `size` bytes, or none when
    /// the system has none.
    fn context(&self, size: usize) -> Option<*mut Base> {
        assert!(size <= FRONT, "a stage's context has no room");
        // SAFETY: the front ends where the heap starts.
        let front = unsafe { self.heap().sub(FRONT) };
        commit(front, FRONT).then(|| {
            // SAFETY: it is in the front, which is usable now.
            unsafe {
                let context = self.heap().sub(size);
                context.write_bytes(0, size);
                context.cast()
            }
        })
    }
}

impl Drop for Reserved {
    fn drop(&mut self) {
        let Reserved { base, used } = *self;
        if self.size() <= KEPT {
            let mut kept = kept();
            let waiting: usize = kept.memories.iter().map(Reserved::size).sum();
            if waiting + self.size() <= ALL_KEPT {
                kept.memories.push(Reserved { base, used });
                return;
            }
        }
        // SAFETY: `reserve` made it with this length, and the instance that
        // used it is gone.
        unsafe { release(base, RESERVED) };
    }
}

/// The fiber's side of the host's calls.
struct Calls {
    host: Box<dyn Host>,
    /// What a panic of an answer, a bug of the driver, left. It ends the
    /// stage's run and goes on from there, as nothing unwinds through a stage.
    panicked: Option<Box<dyn Any + Send>>,
    /// `run`'s own, which outlives this.
    switch: *mut Switch,
}

impl Calls {
    /// Runs `call` of the host.
    fn held<T>(
        &mut self,
        call: impl FnOnce(&mut dyn Host) -> Result<T, String>,
    ) -> Result<T, String> {
        let host = self.host.as_mut();
        catch_unwind(AssertUnwindSafe(|| call(host))).unwrap_or_else(|payload| {
            self.panicked = Some(payload);
            Err(String::new())
        })
    }
}

impl rt::Host for Calls {
    fn ask(&mut self, request: &[u8]) -> Result<usize, String> {
        loop {
            if let Some(length) = self.held(|host| host.ask(request))? {
                return Ok(length);
            }
            // SAFETY: the stage runs on this fiber, and nothing else uses it.
            if let Turn::End = unsafe { (*self.switch).suspend(()) } {
                return Err("its driver ended it".to_owned());
            }
        }
    }

    fn answer(&mut self, into: &mut [u8]) -> Result<(), String> {
        self.held(|host| host.answer(into))
    }

    fn give(&mut self, tag: u32, column: &[u8]) -> Result<(), String> {
        self.held(|host| host.give(tag, column))
    }

    fn hash_seed(&mut self) -> u64 {
        // The seed of a work report's instances (`hd_host`'s
        // `host/rt.rs`): no answer of the stage depends on it.
        0x5EED
    }
}

/// The machine code of a stage.
fn stage(made: Made) -> &'static Stage {
    match made {
        Made::Front => &front::STAGE,
        Made::Opt => &opt::STAGE,
        Made::Code => &code::STAGE,
        Made::HostAbi => &host_abi::STAGE,
        Made::Cache => &cache::STAGE,
    }
}

/// An instance that waits for its next job, until it ends.
pub struct Instance {
    /// None once it is dropped.
    fiber: Option<Fiber<'static, Turn, (), Result<(), String>>>,
    watched: Watched,
}

// SAFETY: the fiber's closure owns all it uses, which is `Send` or made on
// its own stack, and only the thread that holds the instance runs it.
unsafe impl Send for Instance {}

impl Instance {
    /// Makes an instance of `program` when its built-in machine code matches
    /// `expected`, or none if this build should run its file instead.
    ///
    /// # Errors
    /// When the system has no memory for its stack.
    #[must_use]
    pub fn new(
        program: Program,
        expected: hd_base::Hash128,
        host: Box<dyn Host>,
    ) -> Option<Result<Instance, String>> {
        let made = Made::of(program)?;
        (super::hashes::stage_hash(made) == expected).then(|| Instance::of(stage(made), host))
    }

    fn of(stage: &'static Stage, host: Box<dyn Host>) -> Result<Instance, String> {
        let mut memory = Reserved::new()?;
        let start = memory.base.addr();
        let left = kept().stacks.pop();
        let stack = left.map_or_else(|| FiberStack::new(STACK, false), Ok);
        let stack = stack.map_err(|why| format!("{why}"))?;
        let fiber = Fiber::new(stack, move |turn, switch: &mut Switch| match turn {
            Turn::Run => run(stage, host, &mut memory, switch),
            Turn::End => Ok(()),
        });
        let fiber = fiber.map_err(|(why, _)| format!("{why}"))?;
        let watched = Watched {
            stage: stage.name,
            memory: (start, start + RESERVED),
            #[cfg(unix)]
            guard: bounds(fiber.stack().guard_range()),
        };
        let fiber = Some(fiber);
        Ok(Instance { fiber, watched })
    }

    /// Runs the stage until it waits for a job, which is true, or ends.
    ///
    /// # Errors
    /// Why the stage stopped, with what it wrote to standard error.
    pub fn resume(&mut self) -> Result<bool, String> {
        let Some(fiber) = self.fiber.as_ref().filter(|fiber| !fiber.done()) else {
            return Err(format!("the `{}` stage has ended", self.watched.stage));
        };
        match watch(self.watched, || fiber.resume(Turn::Run)) {
            Err(()) => Ok(true),
            Ok(ended) => ended.map(|()| false),
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        let Some(fiber) = self.fiber.take() else {
            return;
        };
        // What waits on the fiber's stack is dropped there, and its memory is
        // left to the next instance.
        if !fiber.done() {
            let _ = fiber.resume(Turn::End);
        }
        let stack = fiber.into_stack();
        // Nothing reads a stack before it writes it.
        #[cfg(unix)]
        if let Some(range) = stack.range() {
            let deep = range.len().saturating_sub(STACK_KEPT);
            if !renew(std::ptr::with_exposed_provenance_mut(range.start), deep) {
                return;
            }
        }
        let mut kept = kept();
        // Each instance that waited had one of each.
        if kept.stacks.len() < kept.memories.len() {
            kept.stacks.push(stack);
        }
    }
}

/// The stage's `main`, on the fiber.
///
/// cost: the stage's work, a copy of its data segments, and new pages for what
/// it uses of the memory it starts with: its own stack, of which most jobs use
/// little.
fn run(
    stage: &'static Stage,
    host: Box<dyn Host>,
    memory: &mut Reserved,
    switch: &mut Switch,
) -> Result<(), String> {
    let mut calls = Calls {
        host,
        panicked: None,
        switch,
    };
    let context = memory.context(stage.context);
    let c = context.ok_or_else(|| format!("no memory for the `{}` stage", stage.name))?;
    let heap = memory.heap();
    let used = memory.used;
    let starts = stage.pages.map(|pages| (pages as usize) << 16);
    // SAFETY: the context's globals are numbers, and its first part is written
    // before anything reads it. `calls` and `memory` outlive the stage's run
    // below, which alone uses the pointers. The reservation covers
    // every address that a load or a store makes, and `extend` the pages it
    // may use.
    unsafe {
        c.write(Base {
            heap,
            exchange: memory.exchange(),
            pages: stage.pages,
            used,
            fresh: true,
            host: &raw mut calls,
            commit: extend,
            error: String::new(),
            stopped: None,
            back: 0,
        });
        let usable = extend(heap, starts[0]) && extend(memory.exchange(), starts[1]);
        if !usable || used[0] != 0 && !renew(heap, starts[0]) {
            // Too large for another instance.
            memory.used = [KEPT; 2];
            return Err(format!("no memory for the `{}` stage", stage.name));
        }
        memory.exchange().write_bytes(0, starts[1].min(used[1]));
        // A short job fills little of what the heap starts with, and a longer
        // one all that it grows by.
        let start = starts[0].next_multiple_of(STEP);
        huge(heap.add(start), REACH - start);
        for (at, bytes) in stage.data {
            let to = heap.add(*at as usize);
            to.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        }
        (stage.start)(heap);
    }
    // SAFETY: as above.
    let ran = unsafe { rt::run(c, stage.init, 0).and_then(|_| rt::run(c, stage.poll, 0)) };
    // SAFETY: `base` was written above, and nothing holds the text.
    let (error, pages) = unsafe { (std::ptr::read(&raw const (*c).error), (*c).pages) };
    memory.used = [0, 1].map(|at| used[at].max((pages[at] as usize) << 16));
    let (status, why) = match ran {
        Ok(0) => return Ok(()),
        Ok(status) => (status, String::new()),
        // 101, as a panic of the stage ends its program.
        Err(why) => (101, why),
    };
    // Its own report is the panic's.
    if let Some(payload) = calls.panicked.take() {
        std::panic::resume_unwind(payload);
    }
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

/// Makes the `length` bytes of a memory at its end `at` usable, and the rest of
/// the step that they end in: those before `at` in its step are.
///
/// cost: a system call for each step that a memory reaches, not for each growth.
fn extend(at: *mut u8, length: usize) -> bool {
    let from = at.addr().next_multiple_of(STEP);
    let to = (at.addr() + length).next_multiple_of(STEP);
    from == to || commit(at.with_addr(from), to - from)
}

/// Asks for huge pages where a memory has a whole step. A system without them
/// gives small ones, so the answer does not matter.
#[cfg(target_os = "linux")]
fn huge(at: *mut u8, length: usize) {
    use rustix::mm::{Advice, madvise};
    // SAFETY: the addresses are the instance's own, and what they hold stays.
    let _ = unsafe { madvise(at.cast(), length, Advice::LinuxHugepage) };
}

#[cfg(not(target_os = "linux"))]
fn huge(_: *mut u8, _: usize) {}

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

/// Puts usable zeroed pages in place of the `length` usable bytes at `at`, which
/// cost nothing before they are used.
#[cfg(unix)]
fn renew(at: *mut u8, length: usize) -> bool {
    use rustix::mm::{MapFlags, ProtFlags, mmap_anonymous};
    let flags = MapFlags::PRIVATE | MapFlags::NORESERVE | MapFlags::FIXED;
    let access = ProtFlags::READ | ProtFlags::WRITE;
    // SAFETY: the pages are a memory's or a stack's that no instance uses.
    unsafe { mmap_anonymous(at.cast(), length, access, flags) }.is_ok()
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

/// Puts usable zeroed pages in place of the `length` usable bytes at `at`, which
/// cost nothing before they are used.
#[cfg(windows)]
fn renew(at: *mut u8, length: usize) -> bool {
    use windows_sys::Win32::System::Memory::{MEM_DECOMMIT, VirtualFree};
    // SAFETY: the pages are a memory's that no instance uses.
    let gone = unsafe { VirtualFree(at.cast(), length, MEM_DECOMMIT) };
    gone != 0 && commit(at, length)
}

#[cfg(windows)]
unsafe fn release(at: *mut u8, _: usize) {
    use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
    // SAFETY: the caller's.
    unsafe { VirtualFree(at.cast(), 0, MEM_RELEASE) };
}

#[cfg(test)]
mod tests {
    use super::{ALL_KEPT, KEPT, Reserved, STEP};

    /// How many of `count` memories that are used at once, and of whose heap
    /// `used` bytes are written, the next `count` instances get.
    fn taken_again(count: usize, used: usize) -> Result<usize, String> {
        let take = || {
            (0..count)
                .map(|_| Reserved::new())
                .collect::<Result<Vec<_>, _>>()
        };
        let mut first = take()?;
        for memory in &mut first {
            memory.used = [used, 0];
        }
        drop(first);
        let mut next = take()?;
        let again = next.iter().filter(|memory| memory.size() > 0).count();
        for memory in &mut next {
            // Nothing is left to the next count.
            memory.used = [KEPT + 1, 0];
        }
        Ok(again)
    }

    #[test]
    fn a_memory_is_reserved_once_for_all_the_instances_that_follow() -> Result<(), String> {
        assert_eq!(taken_again(1, STEP)?, 1);
        assert_eq!(taken_again(8, 16 << 20)?, 8);
        // What waits has a bound, for one and for all.
        assert_eq!(taken_again(8, KEPT)?, ALL_KEPT / KEPT);
        assert_eq!(taken_again(1, KEPT + 1)?, 0);
        Ok(())
    }
}
