//! Tests for Phase 2 native OS-memory primitives in `hd_engine`:
//! 1. `os_alloc` / `os_free` (2 MiB alignment, >4 GiB demand-paged allocation, invalid args).
//! 2. Multi-threaded `os_wait_u32` + `os_notify` on heap-allocated `AtomicU32`
//!    (mismatch, timeout, wake-one, wake-all, error handling).
//! 3. `TrapTable` binary search, `ud2` / `udf` hardware trap decoding, and image round-trip.
//! 4. Compact `VmCtx` + `Rodata` 64-bit pointer fixups + hardware-enforced
//!    `Protect::ReadOnly` + `Request::OsAlloc`/`OsFree` execution with ZERO `Heap`.
#![allow(unsafe_code)]

use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

use hd_engine::os::page_size;
use hd_engine::vmctx;
use hd_engine::{
    Engine, Fixup, FixupTarget, FuncType, GlobalType, Instance, Module, Mutability, NativeExport,
    NativeModuleSpec, Rodata, Store, Trap, TrapTable, Val, ValType, WaitResult, os_alloc, os_free,
    os_notify, os_wait_u32,
};

// ---------------------------------------------------------------------------
// 1. `os_alloc` / `os_free`
// ---------------------------------------------------------------------------

#[test]
fn os_alloc_rejects_invalid_arguments() {
    let page = page_size();
    assert!(os_alloc(0, page).is_null());
    assert!(os_alloc(1, page).is_null());
    assert!(os_alloc(page + 1, page).is_null());
    assert!(os_alloc(page, 0).is_null());
    assert!(os_alloc(page, page / 2).is_null());
    assert!(os_alloc(page, page * 3).is_null());
    assert!(os_alloc(usize::MAX - page + 1, page * 2).is_null());
    // Freeing null or zero bytes is a safe no-op.
    // SAFETY: null pointer / zero bytes are explicitly documented no-ops.
    unsafe {
        os_free(null_mut(), 0);
        os_free(null_mut(), page);
    }
}

#[test]
fn os_alloc_two_mib_alignment_zeroed_and_writable() {
    const TWO_MIB: usize = 2 << 20;
    let mut allocs = Vec::new();
    for i in 0..8usize {
        let size = if i % 2 == 0 { TWO_MIB } else { 2 * TWO_MIB };
        let ptr = os_alloc(size, TWO_MIB);
        assert!(!ptr.is_null(), "os_alloc({size}, 2 MiB) returned null");
        assert_eq!(
            (ptr as usize) % TWO_MIB,
            0,
            "pointer {ptr:p} is not 2 MiB aligned"
        );
        // Verify zero-initialized across first, middle, and last pages.
        // SAFETY: `[ptr..ptr + size)` is live RW memory just allocated.
        unsafe {
            assert_eq!(ptr.read(), 0);
            assert_eq!(ptr.add(size / 2).read(), 0);
            assert_eq!(ptr.add(size - 1).read(), 0);
            let tag = u8::try_from(0xA0 + i).unwrap();
            ptr.write(tag);
            ptr.add(size / 2).write(tag.wrapping_add(1));
            ptr.add(size - 1).write(tag.wrapping_add(2));
            assert_eq!(ptr.read(), tag);
            assert_eq!(ptr.add(size / 2).read(), tag.wrapping_add(1));
            assert_eq!(ptr.add(size - 1).read(), tag.wrapping_add(2));
        }
        allocs.push((ptr, size));
    }
    for (ptr, size) in allocs {
        // SAFETY: every `(ptr, size)` came from `os_alloc(size, TWO_MIB)`.
        unsafe { os_free(ptr, size) };
    }
}

#[cfg(unix)]
fn peak_rss_bytes() -> u64 {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: `usage` is a valid `rusage` struct.
    let rc = unsafe { libc::getrusage(libc::RUSAGE_SELF, &raw mut usage) };
    assert_eq!(rc, 0, "getrusage failed");
    let raw = u64::try_from(usage.ru_maxrss).unwrap_or(0);
    // macOS reports `ru_maxrss` in bytes; Linux reports KiB.
    if cfg!(target_os = "macos") {
        raw
    } else {
        raw.saturating_mul(1024)
    }
}

#[test]
fn os_alloc_over_four_gib_demand_paged_keeps_rss_tiny() {
    const TWO_MIB: usize = 2 << 20;
    const FOUR_HALF_GIB: usize = 9usize << 29; // 4.5 GiB (4,831,838,208 bytes)
    const { assert!(FOUR_HALF_GIB > (4usize << 30)) };

    #[cfg(unix)]
    let rss_before = peak_rss_bytes();

    let ptr = os_alloc(FOUR_HALF_GIB, TWO_MIB);
    #[cfg(windows)]
    if ptr.is_null() {
        // Small Windows runners with tight pagefile commit limits may refuse a
        // 4.5 GiB `MEM_COMMIT` reservation; Unix always demand-pages it.
        return;
    }
    assert!(!ptr.is_null(), "4.5 GiB os_alloc returned null");
    assert_eq!((ptr as usize) % TWO_MIB, 0);

    // Touch only the first and last 8 bytes across the 4.5 GiB span.
    // SAFETY: `[ptr..ptr + FOUR_HALF_GIB)` is live 2 MiB-aligned RW memory.
    #[expect(
        clippy::cast_ptr_alignment,
        reason = "ptr is 2 MiB aligned and FOUR_HALF_GIB - 8 is 8-byte aligned"
    )]
    unsafe {
        let first = ptr.cast::<u64>();
        let last = ptr.add(FOUR_HALF_GIB - 8).cast::<u64>();
        assert_eq!(first.read(), 0);
        assert_eq!(last.read(), 0);
        first.write(0x1122_3344_5566_7788);
        last.write(0x8877_6655_4433_2211);
        assert_eq!(first.read(), 0x1122_3344_5566_7788);
        assert_eq!(last.read(), 0x8877_6655_4433_2211);
    }

    #[cfg(unix)]
    {
        let rss_after = peak_rss_bytes();
        let delta = rss_after.saturating_sub(rss_before);
        // Demand paging commits only the two touched pages (<= 32 KiB on 16 KiB
        // Apple Silicon, <= 8 KiB on 4 KiB Linux) — nowhere near 4.5 GiB.
        assert!(
            delta < (256 << 20),
            "4.5 GiB demand-paged allocation grew RSS by {delta} bytes"
        );
    }

    // SAFETY: `(ptr, FOUR_HALF_GIB)` came from `os_alloc`.
    unsafe { os_free(ptr, FOUR_HALF_GIB) };
}

// ---------------------------------------------------------------------------
// 2. Multi-threaded `os_wait_u32` + `os_notify`
// ---------------------------------------------------------------------------

#[test]
fn os_wait_and_notify_reject_null_and_misaligned() {
    // SAFETY: null/misaligned pointers are validated before dereference.
    unsafe {
        let err = os_wait_u32(null(), 0, Some(Duration::ZERO)).unwrap_err();
        assert_eq!(err.downcast_ref::<Trap>(), Some(&Trap::NullReference));

        let err = os_notify(null(), 1).unwrap_err();
        assert_eq!(err.downcast_ref::<Trap>(), Some(&Trap::NullReference));

        let buf = [0u8; 16];
        #[expect(
            clippy::cast_ptr_alignment,
            reason = "deliberately constructs a misaligned pointer to test rejection"
        )]
        let unaligned = buf.as_ptr().add(1).cast::<AtomicU32>();
        let err = os_wait_u32(unaligned, 0, Some(Duration::ZERO)).unwrap_err();
        assert_eq!(err.downcast_ref::<Trap>(), Some(&Trap::HeapMisaligned));

        let err = os_notify(unaligned, 1).unwrap_err();
        assert_eq!(err.downcast_ref::<Trap>(), Some(&Trap::HeapMisaligned));
    }
}

#[test]
fn os_wait_mismatch_and_timeout_on_heap_atomic() {
    let word = Box::new(AtomicU32::new(42));
    let ptr = std::ptr::from_ref(&*word);
    // SAFETY: `word` is live and 4-byte aligned.
    unsafe {
        assert_eq!(os_wait_u32(ptr, 99, None).unwrap(), WaitResult::Mismatch);
        assert_eq!(
            os_wait_u32(ptr, 42, Some(Duration::ZERO)).unwrap(),
            WaitResult::TimedOut
        );
        assert_eq!(
            os_wait_u32(ptr, 42, Some(Duration::from_millis(15))).unwrap(),
            WaitResult::TimedOut
        );
        assert_eq!(os_notify(ptr, 1).unwrap(), 0);
    }
}

#[test]
fn os_wait_and_notify_multithreaded_wake_one_and_wake_all() {
    // Wake-one: 2 waiters, wake 1 at a time.
    let word = Arc::new(AtomicU32::new(0));
    let ready = Arc::new(Barrier::new(3));
    let woke = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let word = Arc::clone(&word);
        let ready = Arc::clone(&ready);
        let woke = Arc::clone(&woke);
        handles.push(thread::spawn(move || {
            ready.wait();
            // SAFETY: `Arc<AtomicU32>` keeps the word live across the wait.
            let res =
                unsafe { os_wait_u32(std::ptr::from_ref(&*word), 0, Some(Duration::from_secs(5))) }
                    .expect("os_wait_u32");
            woke.fetch_add(1, Ordering::SeqCst);
            res
        }));
    }
    ready.wait();
    // Wait until a single `os_notify(1)` actually wakes one queued waiter.
    let mut first_woken = 0u32;
    for _ in 0..500 {
        // SAFETY: `word` is live.
        let n = unsafe { os_notify(std::ptr::from_ref(&*word), 1) }.expect("os_notify(1)");
        if n > 0 {
            first_woken = n;
            break;
        }
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(first_woken, 1, "wake-one must wake exactly one waiter");

    // Wake the second waiter.
    let mut second_woken = 0u32;
    for _ in 0..500 {
        // SAFETY: `word` is live.
        let n = unsafe { os_notify(std::ptr::from_ref(&*word), 1) }.expect("os_notify(1)");
        if n > 0 {
            second_woken = n;
            break;
        }
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        second_woken, 1,
        "second wake-one must wake remaining waiter"
    );
    for h in handles {
        assert_eq!(h.join().expect("join"), WaitResult::Ok);
    }
    assert_eq!(woke.load(Ordering::SeqCst), 2);

    // Wake-all: 4 waiters on a word inside an `os_alloc` segment.
    let page = page_size();
    let seg = os_alloc(page, page);
    assert!(!seg.is_null());
    let addr = seg as usize;
    // SAFETY: `seg` is live zeroed page-aligned memory.
    unsafe { (*(addr as *const AtomicU32)).store(7, Ordering::SeqCst) };
    let ready_all = Arc::new(Barrier::new(5));
    let mut all_handles = Vec::new();
    for _ in 0..4 {
        let ready_all = Arc::clone(&ready_all);
        all_handles.push(thread::spawn(move || {
            ready_all.wait();
            // SAFETY: `seg` stays live until after all threads join.
            unsafe { os_wait_u32(addr as *const AtomicU32, 7, Some(Duration::from_secs(5))) }
                .expect("os_wait_u32")
        }));
    }
    ready_all.wait();
    let mut total_woken = 0u32;
    for _ in 0..500 {
        // SAFETY: `seg` is live.
        total_woken +=
            unsafe { os_notify(addr as *const AtomicU32, u32::MAX) }.expect("os_notify(all)");
        if total_woken >= 4 {
            break;
        }
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(total_woken, 4, "wake-all must wake all 4 waiters");
    for h in all_handles {
        assert_eq!(h.join().expect("join"), WaitResult::Ok);
    }
    // SAFETY: all threads finished; `(seg, page)` came from `os_alloc`.
    unsafe { os_free(seg, page) };
}

// ---------------------------------------------------------------------------
// 3. `TrapTable` & `Rodata` standalone tests
// ---------------------------------------------------------------------------

#[test]
fn trap_table_binary_search_public_api() {
    let table = TrapTable::new(vec![
        (200, Trap::MemoryOutOfBounds as u8),
        (10, Trap::IntegerDivisionByZero as u8),
        (80, Trap::IntegerOverflow as u8),
    ]);
    assert_eq!(table.lookup(10), Some(Trap::IntegerDivisionByZero));
    assert_eq!(table.lookup(80), Some(Trap::IntegerOverflow));
    assert_eq!(table.lookup(200), Some(Trap::MemoryOutOfBounds));
    assert_eq!(table.lookup(99), None);
    assert_eq!(
        table.decode_or_unreachable(99),
        Trap::UnreachableCodeReached
    );
}

#[test]
fn rodata_patches_sixty_four_bit_fixups_and_rejects_oob() {
    let mut raw = vec![0u8; 64];
    raw[0..18].copy_from_slice(b"hello native world");
    let rodata = Rodata {
        bytes: raw.into_boxed_slice(),
        fixups: Box::from([
            Fixup {
                offset: 24,
                target: FixupTarget::Rodata(0),
            },
            Fixup {
                offset: 32,
                target: FixupTarget::Rodata(6),
            },
            Fixup {
                offset: 40,
                target: FixupTarget::Func(0),
            },
            Fixup {
                offset: 48,
                target: FixupTarget::Func(1),
            },
        ]),
    };
    let mapped = rodata
        .instantiate(|idx| match idx {
            0 => Ok(0x0000_7FFF_1234_5678),
            1 => Ok(0x0000_5555_ABCD_EF00),
            _ => Err(hd_engine::Error::msg("bad func")),
        })
        .expect("rodata instantiate");

    let base = mapped.base() as u64;
    let slice = mapped.as_bytes();
    let read_u64 = |off: usize| u64::from_le_bytes(slice[off..off + 8].try_into().unwrap());
    assert_eq!(read_u64(24), base);
    assert_eq!(read_u64(32), base + 6);
    assert_eq!(read_u64(40), 0x0000_7FFF_1234_5678);
    assert_eq!(read_u64(48), 0x0000_5555_ABCD_EF00);

    // Dereference the patched 64-bit Rodata pointers directly.
    // SAFETY: `mapped` is live and read-only.
    unsafe {
        let s0 = std::slice::from_raw_parts(read_u64(24) as *const u8, 18);
        let s1 = std::slice::from_raw_parts(read_u64(32) as *const u8, 12);
        assert_eq!(s0, b"hello native world");
        assert_eq!(s1, b"native world");
    }

    // Empty rodata maps nothing.
    let empty = Rodata::default().instantiate(|_| Ok(0)).expect("empty");
    assert!(empty.is_empty());
    assert!(empty.base().is_null());

    // Out-of-bounds fixup offset / target / func index are rejected cleanly.
    let bad_off = Rodata {
        bytes: vec![0u8; 8].into_boxed_slice(),
        fixups: Box::from([Fixup {
            offset: 4,
            target: FixupTarget::Rodata(0),
        }]),
    };
    assert!(bad_off.instantiate(|_| Ok(0)).is_err());

    let bad_target = Rodata {
        bytes: vec![0u8; 16].into_boxed_slice(),
        fixups: Box::from([Fixup {
            offset: 0,
            target: FixupTarget::Rodata(17),
        }]),
    };
    assert!(bad_target.instantiate(|_| Ok(0)).is_err());
}

// ---------------------------------------------------------------------------
// 4. End-to-end native-pointer execution: `VmCtx` + `Rodata` (`ReadOnly`) +
//    hardware traps (`ud2` / `udf`) + `Request::{OsAlloc, OsFree}`
// ---------------------------------------------------------------------------

#[cfg(target_arch = "aarch64")]
fn build_native_test_code() -> (Vec<u8>, [u32; 5], Vec<(u32, u8)>) {
    fn emit(buf: &mut Vec<u8>, words: &[u32]) -> u32 {
        let start = u32::try_from(buf.len()).unwrap();
        for w in words {
            buf.extend(w.to_le_bytes());
        }
        start
    }
    let mut code = Vec::new();
    // 0: read_rodata_ptr() -> u64
    // Loads rodata_base from [x28, #56], loads patched 64-bit pointer at
    // [rodata_base, #24], loads u64 at [ptr, #0], stores into [x1, #0], ret.
    let f_read_rodata = emit(
        &mut code,
        &[
            0xF940_1F89, // ldr x9, [x28, #56]  (vmctx::RODATA_BASE)
            0xF940_0D29, // ldr x9, [x9, #24]
            0xF940_0129, // ldr x9, [x9, #0]
            0xF900_0029, // str x9, [x1, #0]
            0xD65F_03C0, // ret
        ],
    );
    // 1: write_rodata_traps() -> ()
    // Attempts to write to read-only `.rodata` -> hardware MMU fault!
    let f_write_rodata = emit(
        &mut code,
        &[
            0xF940_1F89, // ldr x9, [x28, #56]
            0xF900_013F, // str xzr, [x9, #0]
            0xD65F_03C0, // ret
        ],
    );
    // 2: trap_div_zero() -> ()
    // Executes `udf #(0x100 + Trap::IntegerDivisionByZero)`.
    let f_trap_div = emit(
        &mut code,
        &[0x0000_0100 + Trap::IntegerDivisionByZero as u32],
    );
    // 3: guest_os_alloc(bytes: u64, align: u64) -> u64
    // Invokes `HOST_CALL` ([x28, #8]) with REQUEST + Request::OsAlloc (6).
    let f_os_alloc = emit(
        &mut code,
        &[
            0xA9B8_7BFD, // stp x29, x30, [sp, #-128]!
            0x9100_03FD, // mov x29, sp
            0xF900_0BF3, // str x19, [sp, #16]
            0xAA01_03F3, // mov x19, x1          (save TypedFunc buffer)
            0xF940_0269, // ldr x9, [x19, #0]    (bytes)
            0xF900_13E9, // str x9, [sp, #32]
            0xF940_0A69, // ldr x9, [x19, #16]   (align)
            0xF900_1BE9, // str x9, [sp, #48]
            0xD280_00C1, // movz x1, #6          (Request::OsAlloc)
            0xF2C0_0021, // movk x1, #1, lsl #32 (+ REQUEST = 1 << 32)
            0xAA1C_03E0, // mov x0, x28          (vmctx)
            0x9100_83E2, // add x2, sp, #32      (6-slot u128 arg buffer)
            0xF940_0789, // ldr x9, [x28, #8]    (vmctx::HOST_CALL)
            0xD63F_0120, // blr x9
            0xF940_13E9, // ldr x9, [sp, #32]    (result ptr)
            0xF900_0269, // str x9, [x19, #0]
            0xF940_0BF3, // ldr x19, [sp, #16]
            0xA8C8_7BFD, // ldp x29, x30, [sp], #128
            0xD65F_03C0, // ret
        ],
    );
    // 4: guest_os_free(ptr: u64, bytes: u64) -> u64
    // Invokes `HOST_CALL` ([x28, #8]) with REQUEST + Request::OsFree (7).
    let f_os_free = emit(
        &mut code,
        &[
            0xA9B8_7BFD, // stp x29, x30, [sp, #-128]!
            0x9100_03FD, // mov x29, sp
            0xF900_0BF3, // str x19, [sp, #16]
            0xAA01_03F3, // mov x19, x1
            0xF940_0269, // ldr x9, [x19, #0]    (ptr)
            0xF900_13E9, // str x9, [sp, #32]
            0xF940_0A69, // ldr x9, [x19, #16]   (bytes)
            0xF900_1BE9, // str x9, [sp, #48]
            0xD280_00E1, // movz x1, #7          (Request::OsFree)
            0xF2C0_0021, // movk x1, #1, lsl #32 (+ REQUEST = 1 << 32)
            0xAA1C_03E0, // mov x0, x28
            0x9100_83E2, // add x2, sp, #32
            0xF940_0789, // ldr x9, [x28, #8]
            0xD63F_0120, // blr x9
            0xF940_13E9, // ldr x9, [sp, #32]
            0xF900_0269, // str x9, [x19, #0]
            0xF940_0BF3, // ldr x19, [sp, #16]
            0xA8C8_7BFD, // ldp x29, x30, [sp], #128
            0xD65F_03C0, // ret
        ],
    );
    (
        code,
        [
            f_read_rodata,
            f_write_rodata,
            f_trap_div,
            f_os_alloc,
            f_os_free,
        ],
        Vec::new(),
    )
}

#[cfg(target_arch = "x86_64")]
fn build_native_test_code() -> (Vec<u8>, [u32; 5], Vec<(u32, u8)>) {
    fn emit(buf: &mut Vec<u8>, bytes: &[u8]) -> u32 {
        let start = u32::try_from(buf.len()).unwrap();
        buf.extend(bytes);
        start
    }
    let mut code = Vec::new();
    // 0: read_rodata_ptr() -> u64
    #[cfg(not(target_os = "windows"))]
    let store_res: &[u8] = &[0x48, 0x89, 0x06]; // mov [rsi], rax
    #[cfg(target_os = "windows")]
    let store_res: &[u8] = &[0x48, 0x89, 0x02]; // mov [rdx], rax
    let mut read_fn = vec![
        0x49, 0x8B, 0x47, 0x38, // mov rax, [r15 + 56] (RODATA_BASE)
        0x48, 0x8B, 0x40, 0x18, // mov rax, [rax + 24]
        0x48, 0x8B, 0x00, // mov rax, [rax]
    ];
    read_fn.extend_from_slice(store_res);
    read_fn.push(0xC3); // ret
    let f_read_rodata = emit(&mut code, &read_fn);

    // 1: write_rodata_traps() -> ()
    let f_write_rodata = emit(
        &mut code,
        &[
            0x49, 0x8B, 0x47, 0x38, // mov rax, [r15 + 56]
            0x48, 0xC7, 0x00, 0x00, 0x00, 0x00, 0x00, // mov qword ptr [rax], 0
            0xC3, // ret
        ],
    );

    // 2: trap_div_zero() -> () via 2-byte `ud2` + TrapTable!
    let f_trap_div = emit(&mut code, &[0x0F, 0x0B]); // ud2

    // 3: trap_unregistered() -> () via unregistered `ud2` -> UnreachableCodeReached
    let f_trap_unreg = emit(&mut code, &[0x0F, 0x0B]); // ud2

    // 4: noop() -> () (placeholder so 5-element array matches arm64 helper)
    let f_noop = emit(&mut code, &[0xC3]);

    (
        code,
        [
            f_read_rodata,
            f_write_rodata,
            f_trap_div,
            f_trap_unreg,
            f_noop,
        ],
        vec![(f_trap_div, Trap::IntegerDivisionByZero as u8)],
    )
}

#[test]
fn native_vmctx_rodata_readonly_traps_and_requests_end_to_end() {
    let engine = Engine::default();
    let (code, offsets, traps) = build_native_test_code();
    let mut rodata_bytes = vec![0u8; 40];
    let sentinel: u64 = 0xDEAD_BEEF_CAFE_BABE;
    rodata_bytes[0..8].copy_from_slice(&sentinel.to_le_bytes());
    let rodata = Rodata {
        bytes: rodata_bytes.into_boxed_slice(),
        fixups: Box::from([
            Fixup {
                offset: 24,
                target: FixupTarget::Rodata(0),
            },
            Fixup {
                offset: 32,
                target: FixupTarget::Func(0),
            },
        ]),
    };

    let known = vec![
        (0, FuncType::new(&engine, [], [ValType::I64])),
        (1, FuncType::new(&engine, [], [])),
        (2, FuncType::new(&engine, [], [])),
        #[cfg(target_arch = "aarch64")]
        (
            3,
            FuncType::new(&engine, [ValType::I64, ValType::I64], [ValType::I64]),
        ),
        #[cfg(target_arch = "aarch64")]
        (
            4,
            FuncType::new(&engine, [ValType::I64, ValType::I64], [ValType::I64]),
        ),
        #[cfg(target_arch = "x86_64")]
        (3, FuncType::new(&engine, [], [])),
        #[cfg(target_arch = "x86_64")]
        (4, FuncType::new(&engine, [], [])),
    ];
    let exports = vec![
        ("read_rodata".into(), NativeExport::Func(0)),
        ("write_rodata".into(), NativeExport::Func(1)),
        ("trap_div_zero".into(), NativeExport::Func(2)),
        ("fn3".into(), NativeExport::Func(3)),
        ("fn4".into(), NativeExport::Func(4)),
        ("counter".into(), NativeExport::Global(0)),
    ];
    let text = u32::try_from(code.len()).unwrap();
    let spec = NativeModuleSpec {
        image: code,
        text,
        funcs: offsets.to_vec(),
        entries: offsets.to_vec(),
        traps: traps.into_boxed_slice(),
        rodata,
        known,
        imports: Vec::new(),
        tables: Vec::new(),
        globals: vec![(
            GlobalType::new(ValType::I64, Mutability::Var),
            Val::I64(123),
        )],
        exports,
        start: None,
    };

    // SAFETY: `build_native_test_code` emits valid host machine code matching
    // `enter` / `call_host_native` calling conventions.
    let module = unsafe { Module::from_native(&engine, spec) }.expect("native module");
    assert!(module.vmctx_layout().is_some());

    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &module, &[]).expect("native instantiate");

    // 1. Verify compact VmCtx, Reply slots, Global slot, and Rodata base.
    let vmctx_ptr = instance.vmctx_ptr(&store).expect("vmctx ptr");
    let rodata_base = instance.rodata_base(&store).expect("rodata base");
    assert!(!vmctx_ptr.is_null());
    assert!(!rodata_base.is_null());
    assert_eq!((vmctx_ptr as usize) % vmctx::ALIGN, 0);

    let mut reply_buf = [0u8; 32];
    instance
        .set_reply(&mut store, reply_buf.as_mut_ptr(), 32)
        .expect("set_reply");
    assert_eq!(instance.reply(&store), Some((reply_buf.as_mut_ptr(), 32)));

    let counter = instance.get_global(&mut store, "counter").expect("global");
    assert_eq!(counter.get(&mut store).i64(), Some(123));
    counter.set(&mut store, Val::I64(456)).expect("set global");
    assert_eq!(counter.get(&mut store).i64(), Some(456));

    // 2. Execute live native code that reads `RODATA_BASE` from `VmCtx` and
    //    dereferences the 64-bit `FixupTarget::Rodata` pointer.
    let read_rodata = instance
        .get_typed_func::<(), u64>(&mut store, "read_rodata")
        .expect("read_rodata");
    assert_eq!(read_rodata.call(&mut store, ()).expect("call"), sentinel);

    // 3. Execute live native code that attempts to write to `.rodata`:
    //    hardware MMU enforces `Protect::ReadOnly` -> `Trap::MemoryOutOfBounds`.
    let write_rodata = instance
        .get_typed_func::<(), ()>(&mut store, "write_rodata")
        .expect("write_rodata");
    let err = write_rodata
        .call(&mut store, ())
        .expect_err("write to Protect::ReadOnly rodata must trap");
    assert_eq!(err.downcast_ref::<Trap>(), Some(&Trap::MemoryOutOfBounds));

    // 4. Execute live hardware trap (`udf` on ARM64, `ud2` + `TrapTable` on x86-64).
    let trap_div = instance
        .get_typed_func::<(), ()>(&mut store, "trap_div_zero")
        .expect("trap_div_zero");
    let err = trap_div.call(&mut store, ()).expect_err("must trap");
    assert_eq!(
        err.downcast_ref::<Trap>(),
        Some(&Trap::IntegerDivisionByZero)
    );

    #[cfg(target_arch = "x86_64")]
    {
        let trap_unreg = instance
            .get_typed_func::<(), ()>(&mut store, "fn3")
            .expect("unregistered ud2");
        let err = trap_unreg.call(&mut store, ()).expect_err("must trap");
        assert_eq!(
            err.downcast_ref::<Trap>(),
            Some(&Trap::UnreachableCodeReached)
        );
    }

    // 5. On ARM64, invoke `Request::OsAlloc` and `Request::OsFree` directly from
    //    native guest code through `call_host_native` in `VmCtx`!
    #[cfg(target_arch = "aarch64")]
    {
        const TWO_MIB: u64 = 2 << 20;
        let guest_alloc = instance
            .get_typed_func::<(u64, u64), u64>(&mut store, "fn3")
            .expect("guest_os_alloc");
        let guest_free = instance
            .get_typed_func::<(u64, u64), u64>(&mut store, "fn4")
            .expect("guest_os_free");
        let ptr = guest_alloc
            .call(&mut store, (TWO_MIB, TWO_MIB))
            .expect("guest Request::OsAlloc");
        assert_ne!(ptr, 0, "Request::OsAlloc returned null");
        assert_eq!(ptr % TWO_MIB, 0, "Request::OsAlloc alignment");
        assert_eq!(
            guest_free
                .call(&mut store, (ptr, TWO_MIB))
                .expect("guest Request::OsFree"),
            0
        );
    }
}

// ---------------------------------------------------------------------------
// 5. Live end-to-end compilation & execution of real hd programs with
//    `WasmTarget::Native` (`hdp2` + `VmCtx` + `Rodata` + `os_alloc`, ZERO Heap)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct NativeCapture {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    reply: Vec<u8>,
    panicked: bool,
}

fn compile_hd_native(
    source: &str,
    build_profile: hd_driver::BuildProfile,
    level: hd_driver::OptLevel,
) -> Vec<u8> {
    let mut sources = hd_project::MemorySources::default();
    sources.insert("main.hd", source);
    let store = hd_testkit::warm_std_store();
    let host = hd_testkit::serial_host(&sources, &store);
    let out = hd_driver::build_packages(
        &host,
        "native_e2e",
        &hd_driver::Packages {
            wasm_target: hd_driver::WasmTarget::Native,
            target: hd_driver::EngineTarget::Native,
            build_profile,
            level,
            ..hd_driver::Packages::default()
        },
        &hd_driver::Goal::Program {
            entry: "main".into(),
        },
    );
    assert!(
        !out.diags.has_errors(),
        "hd compilation failed:\n{}",
        out.render()
    );
    out.wasm.expect("native hdp2 module bytes")
}

fn run_compiled_native(
    engine: &Engine,
    module: &Module,
) -> (NativeCapture, Result<(), hd_engine::Error>) {
    assert!(
        module.vmctx_layout().is_some(),
        "compiled native module must use compact VmCtx (no linear memory)"
    );
    assert!(
        !module
            .exports()
            .any(|e| e.name() == "hd.x" || e.name() == "hd.heap"),
        "native module must not export Wasm linear memories"
    );

    let mut linker: hd_engine::Linker<NativeCapture> = hd_engine::Linker::new(engine);
    let str_io_ty = FuncType::new(engine, [ValType::I64, ValType::I64], []);
    for (module_name, fn_name) in [
        ("hd:rt", "stdout"),
        ("hd:Console", "write"),
        ("hd:Console", "writeln"),
        ("hd:Console", "write_sync"),
        ("hd:Console", "write_line_sync"),
    ] {
        linker
            .func_new(
                module_name,
                fn_name,
                str_io_ty.clone(),
                move |mut caller, params, _results| {
                    let ptr = usize::try_from(params[0].i64().unwrap_or(0).cast_unsigned())?;
                    let len = usize::try_from(params[1].i64().unwrap_or(0).cast_unsigned())?;
                    if len > 0 {
                        // SAFETY: native guest passes a live 64-bit OS pointer and byte length.
                        let slice = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
                        caller.data_mut().stdout.extend_from_slice(slice);
                    }
                    // `hd:Console::write_sync` decodes `Result[void, IoError]`
                    // from the host reply buffer (`0` = `.Ok(())`).
                    if module_name == "hd:Console" {
                        caller.data_mut().reply.clear();
                        caller.data_mut().reply.push(0);
                        let ptr = caller.data_mut().reply.as_mut_ptr();
                        caller.set_reply(ptr, 1)?;
                    }
                    Ok(())
                },
            )
            .expect("stdout import");
    }
    linker
        .func_new(
            "hd:rt",
            "stderr",
            str_io_ty,
            |mut caller, params, _results| {
                let ptr = usize::try_from(params[0].i64().unwrap_or(0).cast_unsigned())?;
                let len = usize::try_from(params[1].i64().unwrap_or(0).cast_unsigned())?;
                if len > 0 {
                    // SAFETY: native guest passes a live 64-bit OS pointer and byte length.
                    let slice = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
                    caller.data_mut().stderr.extend_from_slice(slice);
                }
                Ok(())
            },
        )
        .expect("stderr import");
    linker
        .func_new(
            "hd:rt",
            "panic",
            FuncType::new(engine, [], []),
            |mut caller, _params, _results| {
                caller.data_mut().panicked = true;
                Ok(())
            },
        )
        .expect("panic import");

    let mut store = Store::new(engine, NativeCapture::default());
    let instance = linker
        .instantiate(&mut store, module)
        .expect("native instantiate");
    assert!(instance.vmctx_ptr(&store).is_some(), "instance uses VmCtx");
    assert!(
        instance.rodata_base(&store).is_some(),
        "instance maps .rodata"
    );

    let result = (|| -> Result<(), hd_engine::Error> {
        if let Some(init) = instance.get_func(&mut store, "hd.init") {
            let init = init.typed::<(), ()>(&store)?;
            init.call(&mut store, ())?;
        }
        let poll = instance.get_typed_func::<i32, i32>(&mut store, "hd.poll")?;
        let status = poll.call(&mut store, 0)?;
        assert_eq!(status, 0, "hd.poll should complete synchronously");
        if let Some(teardown) = instance.get_func(&mut store, "hd.teardown") {
            let teardown = teardown.typed::<(), ()>(&store)?;
            teardown.call(&mut store, ())?;
        }
        Ok(())
    })();
    (store.into_data(), result)
}

#[test]
fn compiled_hd_program_runs_live_on_native_vmctx_and_roundtrips_hdengin8() {
    let source = r#"
trait Named:
    fn label(&self) -> string

trait Speak < Named:
    fn tag(&self) -> string
    fn score(&self) -> i64

struct Dog:
    name: string
    bonus: i64

struct Cat:
    name: string
    lives: i64

impl Named for Dog:
    fn label(&self) -> string:
        self.name

impl Speak for Dog:
    fn tag(&self) -> string:
        "dog:" + self.name

    fn score(&self) -> i64:
        self.bonus * 2

impl Named for Cat:
    fn label(&self) -> string:
        self.name

impl Speak for Cat:
    fn tag(&self) -> string:
        "cat:" + self.name

    fn score(&self) -> i64:
        self.lives * 10

let visits: i64 = 10

fn describe_named(n: &dyn Named) -> string:
    n.label()

fn sum_slot(n: i64) -> i64:
    let mut acc: i64 = 0
    for i in 0i64..n:
        acc += i
    acc

fn apply_closure(xs: &List[i64], bias: i64) -> i64:
    let f = fn(x: i64) -> i64: x + bias
    let mut total: i64 = 0
    for x in xs:
        total += f(*x)
    total

pub fn main() -> void $ Console:
    # 1. Mutable top-level binding (exercises writable static slot in Rodata RW tail)
    visits += 5

    # 2. Structs, List growth (slabs + large blocks + huge >1 MiB direct os_alloc + RC drops)
    let mut nums: List[i64] = []
    for i in 0i64..2000:
        nums.push(i)
    let sum = apply_closure(&nums, 1)

    let mut huge: List[i64] = List::with_capacity(200_000)
    for i in 0i64..200_000:
        huge.push(i)
    let huge_last = huge[199_999]

    # 3. Vtables + parent vtable upcast (64-bit Rodata fixups) + dyn dispatch + strings
    let d: *dyn Speak = box(Dog { name: "rex", bonus: 21 })
    let c: *dyn Speak = box(Cat { name: "nyx", lives: 9 })
    let speakers: List[*dyn Speak] = [d, c]
    let mut tags = ""
    let mut names = ""
    let mut total_score: i64 = 0
    for s in &speakers:
        tags = tags + s.tag() + ";"
        let sp: &dyn Speak = *s
        names = names + describe_named(sp) + ","
        total_score += s.score()

    # 4. Stack slots + loop
    let slot_sum = sum_slot(101)
    println("v=$visits sum=$sum huge=$huge_last score=$total_score slot=$slot_sum names=$names tags=$tags")
"#;

    let mut config = hd_engine::Config::new();
    config.linked(true);
    let engine = Engine::new(&config).expect("linked native engine");

    for (profile, level) in [
        (hd_driver::BuildProfile::Checked, hd_driver::OptLevel::Dev),
        (
            hd_driver::BuildProfile::Release,
            hd_driver::OptLevel::Optimized,
        ),
    ] {
        let wasm = compile_hd_native(source, profile, level);
        let module = Module::new(&engine, &wasm).expect("compile hdp2 to native machine code");
        let (cap, res) = run_compiled_native(&engine, &module);
        res.unwrap_or_else(|err| {
            panic!(
                "live native run ({profile:?}) failed: {err}\nstderr: {}",
                String::from_utf8_lossy(&cap.stderr)
            )
        });
        assert!(!cap.panicked);
        let stdout = String::from_utf8_lossy(&cap.stdout);
        // sum(0..2000) = 1999000, + 2000*1 = 2001000
        // score = 21*2 + 9*10 = 132
        // sum(0..101) = 5050
        assert_eq!(
            stdout,
            "v=15 sum=2001000 huge=199999 score=132 slot=5050 names=rex,nyx, tags=dog:rex;cat:nyx;\n",
            "profile {profile:?}"
        );

        // Verify `hdengin8` serialize -> deserialize round-trip preserves
        // `VmCtxLayout`, `.rodata` + fixups, and live execution!
        let serialized = module.serialize().expect("serialize compiled hdp2 module");
        // SAFETY: `serialized` was just produced by `Module::serialize` on this engine.
        let reloaded =
            unsafe { Module::deserialize(&engine, &serialized) }.expect("deserialize hdp2 module");
        let (cap2, res2) = run_compiled_native(&engine, &reloaded);
        res2.expect("deserialized native module runs");
        assert_eq!(String::from_utf8_lossy(&cap2.stdout), stdout);
    }
}

#[test]
fn compiled_hd_program_traps_cleanly_on_native_vmctx() {
    let source = r#"
pub fn main() -> void $ Console:
    panic("native boom")
"#;
    let mut config = hd_engine::Config::new();
    config.linked(true);
    let engine = Engine::new(&config).expect("linked native engine");
    let wasm = compile_hd_native(
        source,
        hd_driver::BuildProfile::Checked,
        hd_driver::OptLevel::Dev,
    );
    let module = Module::new(&engine, &wasm).expect("compile panic hdp2");
    let (cap, res) = run_compiled_native(&engine, &module);
    let err = res.expect_err("panic must trap");
    assert_eq!(
        err.downcast_ref::<Trap>(),
        Some(&Trap::UnreachableCodeReached),
        "unexpected error: {err:?}; stderr: {}",
        String::from_utf8_lossy(&cap.stderr)
    );
    assert!(cap.panicked);
    assert!(
        String::from_utf8_lossy(&cap.stderr).contains("native boom"),
        "stderr: {}",
        String::from_utf8_lossy(&cap.stderr)
    );
}
