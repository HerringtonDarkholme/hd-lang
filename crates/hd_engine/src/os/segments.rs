//! What a program has mapped of the system's memory. Std maps it itself
//! (`lib/std/rt/sys.hd`) and tells the engine.
use std::cell::Cell;
use std::ptr::null;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hd_base::HashMap;

/// The segments that a program has from the system, by address. They go with the
/// last store of it, as a Wasm memory does: a session or a run of tests starts
/// many programs in one process.
///
/// Cost: one lookup for each segment that std maps or gives back.
#[derive(Default)]
pub struct Segments(Mutex<HashMap<usize, usize>>);

impl Segments {
    fn all(&self) -> MutexGuard<'_, HashMap<usize, usize>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Segments {
    fn drop(&mut self) {
        for (&first, &bytes) in &*self.all() {
            give(first, bytes);
        }
    }
}

#[cfg(unix)]
fn give(first: usize, bytes: usize) {
    // SAFETY: std mapped these bytes and has not given them back, and what runs
    // code of the program is gone.
    let _ = unsafe { libc::munmap(first as *mut libc::c_void, bytes) };
}

#[cfg(windows)]
fn give(first: usize, _bytes: usize) {
    use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
    // SAFETY: as on the other systems. This takes all of a mapping, and no size.
    unsafe { VirtualFree(first as *mut _, 0, MEM_RELEASE) };
}

thread_local! {
    /// Those of the program whose code this thread runs, or null.
    static MAPPING: Cell<*const Segments> = const { Cell::new(null()) };
}

/// While it lives, this thread runs code of the program that has the segments.
pub struct Mapping(*const Segments);

impl Mapping {
    /// What has `segments` outlives the code that runs.
    pub fn new(segments: &Arc<Segments>) -> Mapping {
        Mapping(MAPPING.replace(Arc::as_ptr(segments)))
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        MAPPING.set(self.0);
    }
}

/// Std has mapped the `bytes` at `first`, or is about to give back the mapping
/// there if they are 0: before another thread can have the address.
pub extern "C" fn hd_segment(first: usize, bytes: usize) {
    // SAFETY: the program that runs here has its segments (`Mapping`), and only
    // one that runs calls this.
    let Some(segments) = (unsafe { MAPPING.get().as_ref() }) else {
        return;
    };
    if bytes == 0 {
        segments.all().remove(&first);
    } else {
        segments.all().insert(first, bytes);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::ptr::null_mut;

    use super::*;

    /// Whether the page at `at` is mapped.
    fn is_mapped(at: usize, page: usize) -> bool {
        // SAFETY: it reads and writes no byte of the page.
        unsafe { libc::msync(at as *mut _, page, libc::MS_ASYNC) == 0 }
    }

    /// Two mappings of one program, one of which it gave back itself: its end gives
    /// back the other, and touches nothing that was mapped at the first since.
    #[test]
    fn the_end_of_a_program_gives_back_what_it_still_has() {
        let page = crate::os::page_size();
        // So much that no other test's mapping lands in the middle of it.
        let bytes = 1 << 36;
        let map = || {
            let flags = libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_NORESERVE;
            // SAFETY: a new mapping where the system likes.
            let at = unsafe { libc::mmap(null_mut(), bytes, libc::PROT_NONE, flags, -1, 0) };
            assert_ne!(at, libc::MAP_FAILED);
            at as usize
        };
        let (kept, given) = (map(), map());
        let program = Arc::new(Segments::default());
        {
            let _mapping = Mapping::new(&program);
            hd_segment(kept, bytes);
            hd_segment(given, bytes);
            hd_segment(given, 0);
            // Another program's code, which the first one called through the host.
            let other = Arc::new(Segments::default());
            let _inner = Mapping::new(&other);
            hd_segment(given, 0);
        }
        let middle = bytes / 2;
        assert!(is_mapped(kept + middle, page));
        drop(program);
        assert!(!is_mapped(kept + middle, page));
        assert!(is_mapped(given + middle, page));
        give(given, bytes);
        assert!(!is_mapped(given + middle, page));
    }
}
