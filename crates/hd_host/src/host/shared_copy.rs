//! Copies to and from memory that other threads of the program may use meanwhile: each
//! access is a relaxed atomic one, so that a race gives some bytes and no undefined
//! behaviour.
//!
//! Cost: one load or store for each word; the bytes before the first whole word and after
//! the last are one each. An answer of hd is the image of a program, of megabytes, and this
//! crate is built for size, so the loops over words call nothing.
//!
//! Prior art: the crate `atomic-memcpy`, which also takes whole words from the first aligned
//! one on.

use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

const WORD: usize = size_of::<usize>();

/// How many of the `len` bytes at `ptr` come before the first whole word.
fn before_words(ptr: *const u8, len: usize) -> usize {
    ptr.align_offset(WORD).min(len)
}

/// The `len` bytes at `ptr`.
///
/// # Safety
///
/// They are mapped and readable during the call, and every other access to them meanwhile is
/// the program's own.
#[allow(unsafe_code)]
pub(crate) unsafe fn load(ptr: *const u8, len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len);
    // SAFETY: of each `k < len`, by the caller's promise; a byte has no alignment.
    let byte =
        |k: usize| unsafe { AtomicU8::from_ptr(ptr.add(k).cast_mut()) }.load(Ordering::Relaxed);
    let first = before_words(ptr, len);
    out.extend((0..first).map(byte));
    let words = (len - first) / WORD;
    let mut k = first;
    while k < first + words * WORD {
        // SAFETY: as above for the source, where `first` makes the word aligned; `out` has
        // room for `len` bytes, and its words need no alignment.
        unsafe {
            #[allow(clippy::cast_ptr_alignment)]
            let from = AtomicUsize::from_ptr(ptr.add(k).cast::<usize>().cast_mut());
            let word = from.load(Ordering::Relaxed);
            #[allow(clippy::cast_ptr_alignment)]
            out.as_mut_ptr()
                .add(k)
                .cast::<usize>()
                .write_unaligned(word);
        }
        k += WORD;
    }
    // SAFETY: the loop wrote each byte of the words after the `first` bytes.
    unsafe { out.set_len(first + words * WORD) };
    out.extend((first + words * WORD..len).map(byte));
    out
}

/// Writes `bytes` at `ptr`.
///
/// # Safety
///
/// As many bytes there are mapped and writable during the call, and every other access to
/// them meanwhile is the program's own.
#[allow(unsafe_code)]
pub(crate) unsafe fn store(ptr: *mut u8, bytes: &[u8]) {
    let put = |k: usize| {
        // SAFETY: of each `k < bytes.len()`, by the caller's promise.
        unsafe { AtomicU8::from_ptr(ptr.add(k)) }.store(bytes[k], Ordering::Relaxed);
    };
    let first = before_words(ptr, bytes.len());
    (0..first).for_each(put);
    let end = first + (bytes.len() - first) / WORD * WORD;
    let mut k = first;
    while k < end {
        // SAFETY: as above for the target, where `first` makes the word aligned; the source
        // is of `bytes`, whose words need no alignment.
        unsafe {
            #[allow(clippy::cast_ptr_alignment)]
            let word = bytes.as_ptr().add(k).cast::<usize>().read_unaligned();
            #[allow(clippy::cast_ptr_alignment)]
            AtomicUsize::from_ptr(ptr.add(k).cast::<usize>()).store(word, Ordering::Relaxed);
        }
        k += WORD;
    }
    (end..bytes.len()).for_each(put);
}

#[cfg(test)]
#[allow(unsafe_code)]
mod tests {
    use super::{load, store};

    #[test]
    fn copies_any_length_from_and_to_any_place() {
        let from: Vec<u8> = (0..=255).collect();
        for at in 0..17 {
            for len in [0, 1, 7, 8, 9, 31, 200] {
                let want = &from[at..at + len];
                // SAFETY: the bytes are of `from`, which nothing writes.
                assert_eq!(unsafe { load(want.as_ptr(), len) }, want);
                let mut to = vec![0; 256];
                // SAFETY: the bytes are of `to`, which nothing else uses.
                unsafe { store(to[at..].as_mut_ptr(), want) };
                assert_eq!(&to[at..at + len], want);
                assert!(
                    to[..at]
                        .iter()
                        .chain(&to[at + len..])
                        .all(|byte| *byte == 0)
                );
            }
        }
    }
}
