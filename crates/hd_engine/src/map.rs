//! Address space that this process reserves, and frees when it goes.
#![allow(unsafe_code)]

use std::os::fd::BorrowedFd;
use std::ptr::null_mut;

use rustix::mm::{MapFlags, MprotectFlags, ProtFlags, mmap, mmap_anonymous, mprotect, munmap};

use crate::Result;

/// The bytes that the machine protects as one.
pub const PAGE: usize = 4096;

pub struct Map {
    first: *mut u8,
    length: usize,
}

// SAFETY: the address space belongs to the process, not to a thread.
unsafe impl Send for Map {}
// SAFETY: as above; who writes to it is its users' concern.
unsafe impl Sync for Map {}

impl Map {
    /// `length` bytes, which no access may touch yet.
    pub fn reserve(length: usize) -> Result<Map> {
        let length = length.next_multiple_of(PAGE);
        let flags = MapFlags::PRIVATE | MapFlags::NORESERVE;
        // SAFETY: a new mapping at a free place.
        let first = unsafe { mmap_anonymous(null_mut(), length, ProtFlags::empty(), flags)? };
        Ok(Map {
            first: first.cast(),
            length,
        })
    }

    pub fn first(&self) -> *mut u8 {
        self.first
    }

    pub fn length(&self) -> usize {
        self.length
    }

    /// Lets every access touch the pages that hold `length` bytes at `from`.
    pub fn open(&self, from: usize, length: usize) -> Result<()> {
        self.protect(from, length, MprotectFlags::READ | MprotectFlags::WRITE)
    }

    pub fn protect(&self, from: usize, length: usize, how: MprotectFlags) -> Result<()> {
        let start = from / PAGE * PAGE;
        let end = (from + length).next_multiple_of(PAGE);
        assert!(end <= self.length, "a range past the mapping");
        if start == end {
            return Ok(());
        }
        // SAFETY: the pages are of this mapping.
        unsafe { mprotect(self.first.add(start).cast(), end - start, how)? };
        Ok(())
    }

    /// Puts `length` bytes of a file at `from`, shared with whoever else maps
    /// them.
    pub fn share(&self, from: usize, length: usize, file: BorrowedFd<'_>) -> Result<()> {
        assert!(
            from.is_multiple_of(PAGE) && from + length <= self.length,
            "a range past the mapping"
        );
        if length == 0 {
            return Ok(());
        }
        let access = ProtFlags::READ | ProtFlags::WRITE;
        // SAFETY: it replaces pages of this mapping alone.
        unsafe {
            mmap(
                self.first.add(from).cast(),
                length,
                access,
                MapFlags::SHARED | MapFlags::FIXED,
                file,
                0,
            )?;
        }
        Ok(())
    }

    /// A file's `length` bytes, to read.
    pub fn file(file: BorrowedFd<'_>, length: usize) -> Result<Map> {
        // SAFETY: a new mapping at a free place.
        let first = unsafe {
            mmap(
                null_mut(),
                length,
                ProtFlags::READ,
                MapFlags::PRIVATE,
                file,
                0,
            )?
        };
        Ok(Map {
            first: first.cast(),
            length: length.next_multiple_of(PAGE),
        })
    }
}

impl Drop for Map {
    fn drop(&mut self) {
        // SAFETY: this made the mapping, and its users went before it.
        let _ = unsafe { munmap(self.first.cast(), self.length) };
    }
}
