//! What happens when a stage reads outside its memory, or fills its stack:
//! `hd` ends with an internal error that names the stage. Both are faults of
//! the processor, at pages that nothing may touch, as on Wasmtime.
//!
//! The process ends, as Wasmtime ends one whose fiber is full: a compiled
//! function has no way back from a load.

use std::cell::Cell;
#[cfg(unix)]
use std::ops::Range;
use std::sync::Once;

/// The addresses that only the instance on this thread uses.
#[derive(Clone, Copy)]
pub struct Watched {
    pub stage: &'static str,
    /// Its memories, with what no page backs.
    pub memory: (usize, usize),
    /// The page below its stack; Windows tells a full one by itself.
    #[cfg(unix)]
    pub guard: (usize, usize),
}

impl Watched {
    /// Why the stage stops, if `address` is one of them.
    #[cfg(unix)]
    fn reason(self, address: usize) -> Option<&'static str> {
        let holds = |(start, end): (usize, usize)| (start..end).contains(&address);
        if holds(self.guard) {
            Some(FULL)
        } else {
            holds(self.memory).then_some(OUTSIDE)
        }
    }
}

const FULL: &str = "its stack is full";
const OUTSIDE: &str = "it used memory that it does not have";

thread_local! {
    static RUNNING: Cell<Option<Watched>> = const { Cell::new(None) };
}

/// The bounds of a range of addresses.
#[cfg(unix)]
pub fn bounds<T>(range: Option<Range<*mut T>>) -> (usize, usize) {
    range.map_or((0, 0), |range| (range.start.addr(), range.end.addr()))
}

/// Runs `run`, which runs an instance on this thread.
pub fn watch<T>(watched: Watched, run: impl FnOnce() -> T) -> T {
    /// An instance's answer may run another, so the one before is back after.
    struct Back(Option<Watched>);
    impl Drop for Back {
        fn drop(&mut self) {
            RUNNING.set(self.0);
        }
    }
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(system::install);
    let _back = Back(RUNNING.replace(Some(watched)));
    run()
}

/// The parts of the internal error for `reason`, as the driver words one
/// (`hd_driver`'s `diagnostics.rs`).
fn message(stage: &'static str, reason: &'static str) -> [&'static str; 5] {
    [
        "error: the compiler hit a bug in stage ",
        stage,
        " (",
        reason,
        "); please report it\n",
    ]
}

#[cfg(unix)]
mod system {
    use std::mem::MaybeUninit;
    use std::sync::OnceLock;

    use super::RUNNING;

    /// A page that nothing may touch is `SIGBUS` on macOS.
    const SIGNALS: [libc::c_int; 2] = [libc::SIGSEGV, libc::SIGBUS];

    /// What handled each of them before.
    static BEFORE: [OnceLock<libc::sigaction>; 2] = [const { OnceLock::new() }; 2];

    pub fn install() {
        for (signal, before) in SIGNALS.iter().zip(&BEFORE) {
            // SAFETY: a zeroed action is one with no flags. The handler runs
            // on the thread's alternate stack, which Rust's threads have. It
            // is in place only once the one before is kept.
            unsafe {
                let mut action = MaybeUninit::<libc::sigaction>::zeroed().assume_init();
                if libc::sigaction(*signal, std::ptr::null(), &raw mut action) == 0 {
                    before.get_or_init(|| action);
                }
                let mut action = MaybeUninit::<libc::sigaction>::zeroed().assume_init();
                action.sa_flags = libc::SA_SIGINFO | libc::SA_NODEFER | libc::SA_ONSTACK;
                action.sa_sigaction = (handle as *const ()).addr();
                libc::sigemptyset(&raw mut action.sa_mask);
                libc::sigaction(*signal, &raw const action, std::ptr::null_mut());
            }
        }
    }

    type Handler = extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void);

    /// Only calls that a signal's handler may make.
    extern "C" fn handle(
        signal: libc::c_int,
        info: *mut libc::siginfo_t,
        context: *mut libc::c_void,
    ) {
        // SAFETY: the system gives a fault's own information.
        let address = unsafe { (*info).si_addr() }.addr();
        let running = RUNNING.get();
        if let Some((stage, reason)) =
            running.and_then(|watched| Some((watched.stage, watched.reason(address)?)))
        {
            for part in super::message(stage, reason) {
                // SAFETY: the text is there, and the process ends.
                unsafe { libc::write(libc::STDERR_FILENO, part.as_ptr().cast(), part.len()) };
            }
            // SAFETY: it only ends the process.
            unsafe { libc::_exit(101) };
        }
        let before = SIGNALS.iter().zip(&BEFORE).find(|(s, _)| **s == signal);
        let Some(before) = before.and_then(|(_, before)| before.get()) else {
            return;
        };
        let handler = before.sa_sigaction;
        // SAFETY: it is the handler that was there, called as it asked to be.
        // Without one, its default is back when the access runs again.
        unsafe {
            if handler == libc::SIG_DFL || handler == libc::SIG_IGN {
                libc::sigaction(signal, before, std::ptr::null_mut());
            } else if before.sa_flags & libc::SA_SIGINFO != 0 {
                std::mem::transmute::<usize, Handler>(handler)(signal, info, context);
            } else {
                std::mem::transmute::<usize, extern "C" fn(libc::c_int)>(handler)(signal);
            }
        }
    }
}

#[cfg(windows)]
mod system {
    use std::io::Write as _;

    use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, EXCEPTION_STACK_OVERFLOW};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
    };
    use windows_sys::Win32::System::Threading::ExitProcess;

    use super::{FULL, OUTSIDE, RUNNING};

    pub fn install() {
        // SAFETY: `handle` stays, and passes on what is not a stage's.
        unsafe { AddVectoredExceptionHandler(1, Some(handle)) };
    }

    unsafe extern "system" fn handle(exception: *mut EXCEPTION_POINTERS) -> i32 {
        let Some(watched) = RUNNING.get() else {
            return EXCEPTION_CONTINUE_SEARCH;
        };
        // SAFETY: the system gives the exception's own record.
        let record = unsafe { &*(*exception).ExceptionRecord };
        let (start, end) = watched.memory;
        let reason = match record.ExceptionCode {
            // Only the instance's own stack is in use on this thread.
            EXCEPTION_STACK_OVERFLOW => FULL,
            // The second word is the address.
            EXCEPTION_ACCESS_VIOLATION
                if (start..end).contains(&record.ExceptionInformation[1]) =>
            {
                OUTSIDE
            }
            _ => return EXCEPTION_CONTINUE_SEARCH,
        };
        for part in super::message(watched.stage, reason) {
            let _ = std::io::stderr().write_all(part.as_bytes());
        }
        // SAFETY: it only ends the process.
        unsafe { ExitProcess(101) }
    }
}
