//! The functions that compiled code calls as C's, on its own stack. They take
//! no lock and keep nothing, as a trap can end one at any instruction.
#![allow(unsafe_code)]

use std::sync::atomic::{AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering::SeqCst};

use crate::compile::atomic::Op;
use crate::layout::{Builtin, EVERY_BUILTIN};

/// The address of each builtin.
pub fn addresses() -> [usize; EVERY_BUILTIN.len()] {
    EVERY_BUILTIN.map(|builtin| match builtin {
        Builtin::Copy => libc::memmove as *const () as usize,
        Builtin::Fill => libc::memset as *const () as usize,
        Builtin::I32S => to_i32 as *const () as usize,
        Builtin::I32U => to_u32 as *const () as usize,
        Builtin::I64S => to_i64 as *const () as usize,
        Builtin::I64U => to_u64 as *const () as usize,
        Builtin::Atomic => atomic as *const () as usize,
    })
}

// Rust's `as` saturates, and makes 0 of a NaN, as Wasm wants it.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
extern "C" fn to_i32(x: f64) -> u64 {
    u64::from((x as i32).cast_unsigned())
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
extern "C" fn to_u32(x: f64) -> u64 {
    u64::from(x as u32)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
extern "C" fn to_i64(x: f64) -> u64 {
    (x as i64).cast_unsigned()
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
extern "C" fn to_u64(x: f64) -> u64 {
    x as u64
}

/// An atomic access of the guest's memory, aligned to its size.
#[allow(clippy::cast_possible_truncation, reason = "a small access's bits are the low ones")]
unsafe extern "C" fn atomic(address: *mut u8, value: u64, expected: u64, kind: u64) -> u64 {
    let Some((op, bytes)) = Op::from_kind(kind) else {
        return 0;
    };
    macro_rules! at {
        ($cell:ty, $int:ty) => {{
            // SAFETY: code has checked the alignment, the memory stays mapped
            // while code runs, and every byte is a valid integer.
            let cell = unsafe { &*address.cast::<$cell>() };
            let value = value as $int;
            u64::from(match op {
                Op::Load => cell.load(SeqCst),
                Op::Store => {
                    cell.store(value, SeqCst);
                    0
                }
                Op::Add => cell.fetch_add(value, SeqCst),
                Op::Sub => cell.fetch_sub(value, SeqCst),
                Op::And => cell.fetch_and(value, SeqCst),
                Op::Or => cell.fetch_or(value, SeqCst),
                Op::Xor => cell.fetch_xor(value, SeqCst),
                Op::Swap => cell.swap(value, SeqCst),
                // An expected value too large for the access equals none.
                Op::Exchange => match <$int>::try_from(expected) {
                    Ok(expected) => match cell.compare_exchange(expected, value, SeqCst, SeqCst) {
                        Ok(old) | Err(old) => old,
                    },
                    Err(_) => cell.load(SeqCst),
                },
            })
        }};
    }
    match bytes {
        1 => at!(AtomicU8, u8),
        2 => at!(AtomicU16, u16),
        4 => at!(AtomicU32, u32),
        _ => at!(AtomicU64, u64),
    }
}
