//! A C provider of `Store` and `Cursor` whose `create` starts a worker
//! that `destroy` does not join, as a C library's detached worker; the
//! worker runs the library's code until the test calls `release`, after
//! the instance closed (#2482). `c_handles.rs` fills the contract hashes.
//!
//! On Unix nothing here may reach std's thread-locals, as a panic path or
//! `std::thread` does: dyld never unloads an image that has them, and
//! glibc keeps one loaded while a thread's thread-local destructors are
//! registered, which would hide the unload this tests. So the worker is a
//! raw thread there. Windows unloads either way.
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

static CREATED: AtomicU32 = AtomicU32::new(0);
static GO: AtomicBool = AtomicBool::new(false);
static DONE: AtomicBool = AtomicBool::new(false);

/// A table's head, then its one slot.
#[repr(C)]
pub struct Table<S> {
    abi_version: u32,
    contract_hash: [u8; 16],
    create: Option<unsafe extern "C" fn() -> *mut c_void>,
    destroy: Option<unsafe extern "C" fn(*mut c_void)>,
    slot: S,
}

/// The worker: it spins in the library's code until `release`.
extern "C" fn linger(_: *mut c_void) -> *mut c_void {
    while !GO.load(Ordering::Acquire) {
        // SAFETY: `sched_yield` takes nothing.
        #[cfg(unix)]
        unsafe {
            sched_yield();
        }
        #[cfg(windows)]
        std::thread::yield_now();
    }
    DONE.store(true, Ordering::Release);
    std::ptr::null_mut()
}

#[cfg(unix)]
unsafe extern "C" {
    fn pthread_create(
        thread: *mut usize,
        attr: *const c_void,
        body: extern "C" fn(*mut c_void) -> *mut c_void,
        arg: *mut c_void,
    ) -> i32;
    fn pthread_detach(thread: usize) -> i32;
    fn sched_yield() -> i32;
}

/// Starts [`linger`], detached; whether it started.
#[cfg(unix)]
fn start() -> bool {
    let mut thread = 0;
    unsafe {
        pthread_create(&mut thread, std::ptr::null(), linger, std::ptr::null_mut()) == 0
            && pthread_detach(thread) == 0
    }
}

#[cfg(windows)]
fn start() -> bool {
    // The thread returns nothing: a raw pointer is not `Send`.
    std::thread::spawn(|| {
        linger(std::ptr::null_mut());
    });
    true
}

/// Counts a provider whose worker started; its `self` is a static's.
unsafe extern "C" fn create() -> *mut c_void {
    CREATED.fetch_add(u32::from(start()), Ordering::SeqCst);
    (&raw const CREATED).cast_mut().cast()
}
unsafe extern "C" fn destroy(_: *mut c_void) {}
unsafe extern "C" fn open(_: *mut c_void) -> *mut c_void {
    std::ptr::null_mut()
}
unsafe extern "C" fn next(_: *mut c_void) -> i32 {
    0
}

static STORE: Table<unsafe extern "C" fn(*mut c_void) -> *mut c_void> = Table {
    abi_version: 1,
    contract_hash: __STORE__,
    create: Some(create),
    destroy: Some(destroy),
    slot: open,
};

static CURSOR: Table<unsafe extern "C" fn(*mut c_void) -> i32> = Table {
    abi_version: 1,
    contract_hash: __CURSOR__,
    create: None,
    destroy: Some(destroy),
    slot: next,
};

#[unsafe(no_mangle)]
pub extern "C" fn hd_store_Store() -> *const c_void {
    (&raw const STORE).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn hd_store_Cursor() -> *const c_void {
    (&raw const CURSOR).cast()
}

/// How many providers `create` made with a running worker.
#[unsafe(no_mangle)]
pub extern "C" fn created() -> u32 {
    CREATED.load(Ordering::SeqCst)
}

/// Lets the worker return.
#[unsafe(no_mangle)]
pub extern "C" fn release() {
    GO.store(true, Ordering::Release);
}

/// Whether the worker returned.
#[unsafe(no_mangle)]
pub extern "C" fn finished() -> bool {
    DONE.load(Ordering::Acquire)
}
