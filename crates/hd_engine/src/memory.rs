//! The address space of memories (`layout.rs`), whose length alone changes.
//!
//! Prior art: Wasmtime's `runtime/vm/memory` reserves as much for a memory of
//! 32-bit addresses, so that its code needs no bounds check either.
#![allow(unsafe_code)]

use std::cell::UnsafeCell;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rustix::thread::futex;

use crate::layout::{BELOW, PAST_64, REACH_64, STORE};
use crate::map::{Map, PAGE};
use crate::{Engine, Error, MemoryType, Result, Trap};

/// The bytes of a page of Wasm.
pub const WASM_PAGE: u64 = 64 << 10;

/// What a memory reserves from its first byte on.
fn reach(ty: &MemoryType) -> usize {
    let bytes = if ty.is_64() {
        REACH_64 + PAST_64
    } else {
        8 << 30
    };
    // An access is of at most 16 bytes.
    (bytes + WASM_PAGE) as usize
}

/// The most pages of a memory.
fn most(ty: &MemoryType) -> u64 {
    let all = if ty.is_64() { REACH_64 } else { 4 << 30 };
    ty.maximum().unwrap_or(u64::MAX).min(all / WASM_PAGE)
}

/// A memory where one store's code sees it, with the store's own part below.
pub struct Heap {
    map: Map,
    pub ty: MemoryType,
    /// The memory's length in bytes, whose address code has.
    length: Box<AtomicU64>,
    /// The memory that this shows, if stores share it.
    pub shared: Option<SharedMemory>,
}

impl Heap {
    pub fn new(ty: &MemoryType) -> Result<Heap> {
        let map = Map::reserve(BELOW + reach(ty))?;
        let heap = Heap {
            map,
            ty: ty.clone(),
            length: Box::new(AtomicU64::new(0)),
            shared: None,
        };
        heap.open_store()?;
        if heap.grow(ty.minimum()).is_none() {
            return Err(Error::msg("not enough memory for a module's first pages"));
        }
        Ok(heap)
    }

    /// A shared memory for one more store.
    pub fn view(memory: &SharedMemory) -> Result<Heap> {
        let ty = &memory.0.ty;
        let map = Map::reserve(BELOW + reach(ty))?;
        // The file's end is the memory's: an access past it faults.
        map.share(BELOW, memory.0.most_bytes(), memory.0.file.as_fd())?;
        let heap = Heap {
            map,
            ty: ty.clone(),
            length: Box::default(),
            shared: Some(memory.clone()),
        };
        heap.open_store()?;
        Ok(heap)
    }

    /// The store's own part.
    fn open_store(&self) -> Result<()> {
        self.open(STORE, 0)
    }

    /// Makes room for an instance's part, from `start` to `end` of the heap's
    /// address.
    pub fn open(&self, start: i64, end: i64) -> Result<()> {
        let from = BELOW.wrapping_add_signed(start as isize);
        self.map.open(from, usize::try_from(end - start)?)
    }

    /// The address of the first byte.
    pub fn address(&self) -> *mut u8 {
        // SAFETY: the mapping goes on past it.
        unsafe { self.map.first().add(BELOW) }
    }

    /// The 64 bits of the store's or an instance's part at `offset`.
    pub fn field(&self, offset: i64) -> *mut u64 {
        debug_assert!(offset < 0 && offset.rem_euclid(8) == 0);
        // SAFETY: it stays in the mapping, which `open` lets it touch.
        unsafe { self.address().offset(offset as isize).cast() }
    }

    /// Sets a field, which no code reads meanwhile.
    pub fn set(&self, offset: i64, value: u64) {
        // SAFETY: the field is of an open part, and its store's thread is here.
        unsafe { self.field(offset).write(value) }
    }

    fn cell(&self) -> &AtomicU64 {
        self.shared
            .as_ref()
            .map_or(&self.length, |memory| &memory.0.length)
    }

    /// The address of the length.
    pub fn length_address(&self) -> u64 {
        std::ptr::from_ref(self.cell()) as u64
    }

    pub fn length(&self) -> usize {
        self.cell().load(Ordering::SeqCst) as usize
    }

    /// Adds `pages`, and says how many there were, or nothing if there is no
    /// room.
    pub fn grow(&self, pages: u64) -> Option<u64> {
        if let Some(memory) = &self.shared {
            return memory.grow_pages(pages);
        }
        let old = self.length() as u64 / WASM_PAGE;
        let new = old
            .checked_add(pages)
            .filter(|new| *new <= most(&self.ty))?;
        let (from, to) = (old * WASM_PAGE, new * WASM_PAGE);
        self.map
            .open(BELOW + from as usize, (to - from) as usize)
            .ok()?;
        self.length.store(to, Ordering::SeqCst);
        Some(old)
    }

    /// The bytes of a memory that no other thread has.
    pub fn bytes(&self) -> &[u8] {
        // SAFETY: the memory is open up to its length, and its store lends it
        // while no code runs. The bytes of a shared one are never asked for.
        unsafe { std::slice::from_raw_parts(self.address(), self.length()) }
    }

    #[expect(
        clippy::mut_from_ref,
        reason = "the store that lends it is borrowed mutably"
    )]
    pub fn bytes_mut(&self) -> &mut [u8] {
        // SAFETY: as `bytes`, and the caller has the only reference.
        unsafe { std::slice::from_raw_parts_mut(self.address(), self.length()) }
    }

    /// Whether `length` bytes at `at` are in the memory.
    pub fn has(&self, at: u64, length: u64) -> bool {
        at.checked_add(length)
            .is_some_and(|end| end <= self.length() as u64)
    }

    /// Writes `bytes` at `at`, also beside other threads.
    pub fn write(&self, at: u64, bytes: &[u8]) -> Result<()> {
        if !self.has(at, bytes.len() as u64) {
            return Err(Trap::MemoryOutOfBounds.into());
        }
        // SAFETY: the range is in the memory. Threads that share it order
        // their accesses with atomic ones, as Wasm's own copies are plain.
        unsafe {
            let to = self.address().add(at as usize);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
        }
        Ok(())
    }
}

/// A memory that threads share: a file in memory that each of their stores
/// maps, so that each has its own part below it.
#[derive(Clone)]
pub struct SharedMemory(Arc<Shared>);

struct Shared {
    ty: MemoryType,
    file: OwnedFd,
    length: AtomicU64,
    growing: Mutex<()>,
    /// The host's own view.
    map: Map,
}

impl Shared {
    fn most_bytes(&self) -> usize {
        (most(&self.ty) * WASM_PAGE) as usize
    }
}

impl SharedMemory {
    pub fn new(_engine: &Engine, ty: MemoryType) -> Result<SharedMemory> {
        if !ty.is_shared() {
            return Err(Error::msg("the memory is not shared"));
        }
        let file = rustix::fs::memfd_create("hd-heap", rustix::fs::MemfdFlags::CLOEXEC)?;
        let bytes = (most(&ty) * WASM_PAGE) as usize;
        let map = Map::reserve(bytes.max(PAGE))?;
        map.share(0, bytes, file.as_fd())?;
        let minimum = ty.minimum();
        let memory = SharedMemory(Arc::new(Shared {
            ty,
            file,
            length: AtomicU64::new(0),
            growing: Mutex::new(()),
            map,
        }));
        if memory.grow_pages(minimum).is_none() {
            return Err(Error::msg(
                "not enough memory for a shared memory's first pages",
            ));
        }
        Ok(memory)
    }

    #[must_use]
    pub fn ty(&self) -> MemoryType {
        self.0.ty.clone()
    }

    fn grow_pages(&self, pages: u64) -> Option<u64> {
        let _one = self
            .0
            .growing
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let old = self.0.length.load(Ordering::SeqCst) / WASM_PAGE;
        let new = old
            .checked_add(pages)
            .filter(|new| *new <= most(&self.0.ty))?;
        if pages > 0 {
            rustix::fs::ftruncate(&self.0.file, new * WASM_PAGE).ok()?;
            self.0.length.store(new * WASM_PAGE, Ordering::SeqCst);
        }
        Some(old)
    }

    /// Adds pages, and says how many there were.
    pub fn grow(&self, pages: u64) -> Result<u64> {
        self.grow_pages(pages)
            .ok_or_else(|| Error::msg("failed to grow memory"))
    }

    #[must_use]
    pub fn size(&self) -> u64 {
        self.0.length.load(Ordering::SeqCst) / WASM_PAGE
    }

    #[must_use]
    pub fn data_size(&self) -> usize {
        self.0.length.load(Ordering::SeqCst) as usize
    }

    /// The bytes, which other threads may change at any time.
    #[must_use]
    pub fn data(&self) -> &[UnsafeCell<u8>] {
        // SAFETY: the view is mapped up to the memory's length and beyond.
        unsafe { std::slice::from_raw_parts(self.0.map.first().cast(), self.data_size()) }
    }

    /// The 32 bits at `address`.
    fn word(&self, address: u64) -> Result<&std::sync::atomic::AtomicU32> {
        if !address.is_multiple_of(4) {
            return Err(Trap::HeapMisaligned.into());
        }
        if address
            .checked_add(4)
            .is_none_or(|end| end > self.data_size() as u64)
        {
            return Err(Trap::MemoryOutOfBounds.into());
        }
        // SAFETY: the word is in the memory and aligned.
        Ok(unsafe { &*self.0.map.first().add(address as usize).cast() })
    }

    /// Wakes up to `count` waits at `address`, and says how many there were.
    ///
    /// The kernel's futex of a shared mapping is of the file, so it is one for
    /// every view.
    pub fn atomic_notify(&self, address: u64, count: u32) -> Result<u32> {
        let word = self.word(address)?;
        let count = count.min(i32::MAX.cast_unsigned());
        Ok(u32::try_from(futex::wake(word, futex::Flags::empty(), count)?).unwrap_or(u32::MAX))
    }

    /// Waits while the word at `address` is `expected`, for at most `timeout`.
    pub fn atomic_wait32(
        &self,
        address: u64,
        expected: u32,
        timeout: Option<Duration>,
    ) -> Result<WaitResult> {
        let word = self.word(address)?;
        let end = timeout.and_then(|timeout| std::time::Instant::now().checked_add(timeout));
        loop {
            if word.load(Ordering::SeqCst) != expected {
                return Ok(WaitResult::Mismatch);
            }
            let left = end.map(|end| end.saturating_duration_since(std::time::Instant::now()));
            let left = left.map(|left| futex::Timespec {
                tv_sec: left.as_secs().try_into().unwrap_or(i64::MAX),
                tv_nsec: left.subsec_nanos().into(),
            });
            match futex::wait(word, futex::Flags::empty(), expected, left.as_ref()) {
                Ok(()) => return Ok(WaitResult::Ok),
                Err(rustix::io::Errno::AGAIN) => return Ok(WaitResult::Mismatch),
                Err(rustix::io::Errno::TIMEDOUT) => return Ok(WaitResult::TimedOut),
                Err(rustix::io::Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
}

impl std::fmt::Debug for SharedMemory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SharedMemory({} pages)", self.size())
    }
}

/// How a wait ended, as the number that Wasm's instruction gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitResult {
    Ok,
    Mismatch,
    TimedOut,
}
