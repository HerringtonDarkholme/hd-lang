//! Tests for Phase 2 native OS-memory primitives in `hd_engine`:
//! 1. Multi-threaded `os_wait_u32` + `os_notify` on heap-allocated `AtomicU32`
//!    (mismatch, wake-all, error handling).
//! 2. Faults, each with the trap that the module's `hd.trap` gives it.
//! 3. Compact `VmCtx` + `Rodata` 64-bit pointer fixups + hardware-enforced
//!    `Protect::ReadOnly` execution with ZERO `Heap`.
#![allow(unsafe_code)]

use std::ptr::null;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

use hd_engine::vmctx;
use hd_engine::{
    Engine, Fixup, FixupTarget, FuncType, GlobalType, Instance, Module, Mutability, NativeExport,
    NativeModuleSpec, Rodata, Store, Trap, Val, ValType, WasmBacktrace, os_notify, os_wait_u32,
};

// ---------------------------------------------------------------------------
// 1. `os_wait_u32` + `os_notify`
// ---------------------------------------------------------------------------

#[test]
fn os_wait_and_notify_reject_null_and_misaligned() {
    let unaligned = std::ptr::without_provenance::<AtomicU32>(0x1001);
    for (at, why) in [
        (null(), Trap::NullReference),
        (unaligned, Trap::HeapMisaligned),
    ] {
        // SAFETY: null/misaligned pointers are validated before dereference.
        let waited = unsafe { os_wait_u32(at, 0) }.unwrap_err();
        assert_eq!(waited.downcast_ref::<Trap>(), Some(&why));
        let woke = os_notify(at).unwrap_err();
        assert_eq!(woke.downcast_ref::<Trap>(), Some(&why));
    }
}

#[test]
fn os_notify_wakes_every_waiter() {
    let word = Arc::new(AtomicU32::new(7));
    // A word with another value is not waited at.
    // SAFETY: `word` is live.
    unsafe { os_wait_u32(Arc::as_ptr(&word), 8) }.unwrap();
    let waiters = (0..4).map(|_| {
        let word = Arc::clone(&word);
        thread::spawn(move || {
            while word.load(Ordering::SeqCst) == 7 {
                // SAFETY: this thread's `word` is live.
                unsafe { os_wait_u32(Arc::as_ptr(&word), 7) }.unwrap();
            }
        })
    });
    let waiters = waiters.collect::<Vec<_>>();
    thread::sleep(Duration::from_millis(20));
    word.store(8, Ordering::SeqCst);
    os_notify(Arc::as_ptr(&word)).unwrap();
    for waiter in waiters {
        waiter.join().unwrap();
    }
}

// ---------------------------------------------------------------------------
// 2. `Rodata` standalone tests
// ---------------------------------------------------------------------------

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
// 3. End-to-end native-pointer execution: `VmCtx` + `Rodata` (`ReadOnly`) +
//    hardware traps (`ud2` / `udf`)
// ---------------------------------------------------------------------------

/// The module's `hd.trap`, which its code jumps to. What std's says of each fault is
/// tested with it (`lib/std/rt/trap.hd`): this reads each word that the engine gives,
/// on the stack that the engine runs it on.
extern "C" fn on_trap(_callee: usize, buffer: *mut [u128; 7]) {
    // SAFETY: the engine's buffer has the arguments, and then the result.
    let words = unsafe { &mut *buffer };
    let [kind, address, low, high, offset, rows, count] = words.map(|word| word as usize);
    // SAFETY: the rows are the table of the module that stopped, which is loaded.
    let rows = unsafe { std::slice::from_raw_parts(rows as *const [u32; 2], count) };
    let named = rows.iter().find(|row| row[0] as usize == offset);
    words[0] = match kind {
        0 => named.map_or(Trap::UnreachableCodeReached as u128, |row| row[1].into()),
        2 if !(low..high).contains(&address) => Trap::MemoryOutOfBounds as u128,
        2 | 3 => Trap::StackOverflow as u128,
        // No code here divides.
        _ => u128::MAX,
    };
}

#[cfg(target_arch = "aarch64")]
fn build_native_test_code() -> (Vec<u8>, [u32; 7], Vec<(u32, u8)>) {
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
    let f_trap_div = emit(&mut code, &[0x0000_0108]); // udf
    // 3: trap_unregistered() -> ()
    let f_trap_unreg = emit(&mut code, &[0x0000_0108]); // udf
    // 4: noop() -> ()
    let f_ret = emit(&mut code, &[0xD65F_03C0]);
    // 5: deep() -> ()
    let f_deep = emit(
        &mut code,
        &[
            0xA9BF_7BFD, // stp x29, x30, [sp, #-16]!
            0x97FF_FFFF, // bl deep
        ],
    );
    // 6: `on_trap`
    let f_on_trap = emit(
        &mut code,
        &[
            0x5800_0050, // ldr x16, #8
            0xD61F_0200, // br x16
        ],
    );
    code.extend((on_trap as *const () as u64).to_le_bytes());
    (
        code,
        [
            f_read_rodata,
            f_write_rodata,
            f_trap_div,
            f_trap_unreg,
            f_ret,
            f_deep,
            f_on_trap,
        ],
        vec![(f_trap_div, Trap::IntegerDivisionByZero as u8)],
    )
}

#[cfg(target_arch = "x86_64")]
fn build_native_test_code() -> (Vec<u8>, [u32; 7], Vec<(u32, u8)>) {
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

    // 5: deep() -> ()
    let f_deep = emit(
        &mut code,
        &[
            0x53, // push rbx
            0xE8, 0xFA, 0xFF, 0xFF, 0xFF, // call deep
        ],
    );

    // 6: `on_trap`
    let f_on_trap = emit(&mut code, &[0x48, 0xB8]); // mov rax, on_trap
    code.extend((on_trap as *const () as u64).to_le_bytes());
    code.extend([0xFF, 0xE0]); // jmp rax

    (
        code,
        [
            f_read_rodata,
            f_write_rodata,
            f_trap_div,
            f_trap_unreg,
            f_noop,
            f_deep,
            f_on_trap,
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
        (3, FuncType::new(&engine, [], [])),
        (4, FuncType::new(&engine, [], [])),
        (5, FuncType::new(&engine, [], [])),
        (
            6,
            FuncType::new(
                &engine,
                [
                    ValType::I32,
                    ValType::I64,
                    ValType::I64,
                    ValType::I64,
                    ValType::I32,
                    ValType::I64,
                    ValType::I64,
                ],
                [ValType::I32],
            ),
        ),
    ];
    let exports = vec![
        ("read_rodata".into(), NativeExport::Func(0)),
        ("write_rodata".into(), NativeExport::Func(1)),
        ("trap_div_zero".into(), NativeExport::Func(2)),
        ("fn3".into(), NativeExport::Func(3)),
        ("fn4".into(), NativeExport::Func(4)),
        ("deep".into(), NativeExport::Func(5)),
        ("hd.trap".into(), NativeExport::Func(6)),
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

    // 4. Execute a live `ud2` or `udf` that the module's table of traps has.
    let trap_div = instance
        .get_typed_func::<(), ()>(&mut store, "trap_div_zero")
        .expect("trap_div_zero");
    let err = trap_div.call(&mut store, ()).expect_err("must trap");
    assert_eq!(
        err.downcast_ref::<Trap>(),
        Some(&Trap::IntegerDivisionByZero)
    );

    // 5. And one that it has not.
    let trap_unreg = instance
        .get_typed_func::<(), ()>(&mut store, "fn3")
        .expect("trap_unregistered");
    let err = trap_unreg.call(&mut store, ()).expect_err("must trap");
    assert_eq!(
        err.downcast_ref::<Trap>(),
        Some(&Trap::UnreachableCodeReached)
    );

    // 6. And a stack that is full, each time.
    let deep = instance
        .get_typed_func::<(), ()>(&mut store, "deep")
        .expect("deep");
    for _ in 0..3 {
        let err = deep.call(&mut store, ()).expect_err("the stack ends");
        assert_eq!(err.downcast_ref::<Trap>(), Some(&Trap::StackOverflow));
        let trace = err.downcast_ref::<WasmBacktrace>().expect("a trace");
        assert_eq!(trace.frames()[0].func_index(), 5);
    }

    // The store runs on.
    assert_eq!(read_rodata.call(&mut store, ()).expect("call"), sentinel);
}
