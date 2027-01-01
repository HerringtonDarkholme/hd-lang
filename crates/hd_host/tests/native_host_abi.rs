//! Phase 4a integration tests for `crates/hd_host`'s zero-copy 64-bit native
//! pointer host ABI, native worker `watch`, `SessionInfo` v2 + 64-bit
//! relocations + pure journal-replay rollback, and durable `boundary.rs`
//! native-pointer capture/replay.
#![allow(unsafe_code)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use hd_base::HashSet;
use hd_engine::{
    ExternType, FuncType, Instance, Linker, Module as EngineModule, NativeExport, NativeModuleSpec,
    Rodata, Store, Val, ValType, os_notify,
};
use hd_host::internals::host::boundary::{Len, Region, put_heap, region_bytes};
use hd_host::internals::host::package::{borrow_native, place_c_ptr_native};
use hd_host::internals::host::{
    GuestMemory, Host, Stop, bytes, define, guest_heap_bytes, put_bytes, read_native_bytes, text,
    write_native_bytes,
};
use hd_host::internals::native::SuspensionExt as _;
use hd_host::internals::native::c_trampoline::{CType, Sig, Trampoline};
use hd_host::internals::session::{SESSION_DATA_BASE, SessionInfo, relocate_64};
use hd_host::internals::workers::{WATCH_NOTIFIES, watch_native};
use hd_host::internals::{NativeInstanceExt as _, SessionExt as _, Shared};
use hd_host::{EngineConfig, HostIo, Module, NativeEngine, RuntimeProfile};
use hd_run::journal::End;
use hd_run::{Grants, HostSetup, Instance as _, Limits, RunEnd};
use hd_stages::StageRunner as _;
use wasm_encoder::{
    CodeSection, CustomSection, ExportKind, ExportSection, Function, FunctionSection,
    Instruction as I, MemorySection, MemoryType, Module as WasmModule, TypeSection,
    ValType as WasmValType,
};

/// Minimal valid native machine code for `hd.init() -> ()` and
/// `hd.poll(ctx: i32) -> i32` (returns 0), matching `hd_engine::switch::enter`.
#[cfg(target_arch = "aarch64")]
fn build_nop_entry_code() -> (Vec<u8>, Vec<u32>) {
    fn emit(buf: &mut Vec<u8>, insns: &[u32]) -> u32 {
        let off = u32::try_from(buf.len()).unwrap();
        for &w in insns {
            buf.extend_from_slice(&w.to_le_bytes());
        }
        off
    }
    let mut code = Vec::new();
    // 0: hd.init() -> ()
    let init = emit(&mut code, &[0xD65F_03C0]); // ret
    // 1: hd.poll(i32) -> i32 : write 0 to [x1, #0] and return
    let poll = emit(
        &mut code,
        &[
            0xB900_003F, // str wzr, [x1, #0]
            0xD65F_03C0, // ret
        ],
    );
    (code, vec![init, poll])
}

#[cfg(target_arch = "x86_64")]
fn build_nop_entry_code() -> (Vec<u8>, Vec<u32>) {
    fn emit(buf: &mut Vec<u8>, bytes: &[u8]) -> u32 {
        let off = u32::try_from(buf.len()).unwrap();
        buf.extend_from_slice(bytes);
        off
    }
    let mut code = Vec::new();
    // 0: hd.init() -> ()
    let init = emit(&mut code, &[0xC3]); // ret
    // 1: hd.poll(i32) -> i32
    #[cfg(not(target_os = "windows"))]
    let poll_bytes: &[u8] = &[0xC7, 0x06, 0x00, 0x00, 0x00, 0x00, 0xC3]; // mov dword ptr [rsi], 0; ret
    #[cfg(target_os = "windows")]
    let poll_bytes: &[u8] = &[0xC7, 0x02, 0x00, 0x00, 0x00, 0x00, 0xC3]; // mov dword ptr [rdx], 0; ret
    let poll = emit(&mut code, poll_bytes);
    (code, vec![init, poll])
}

/// Builds a native-pointer `hd_engine::Module` exporting `init_name` and
/// `poll_name` and optionally importing host functions.
fn build_native_module(
    engine: &hd_engine::Engine,
    init_name: &str,
    poll_name: &str,
    imports: Vec<(String, String, FuncType)>,
) -> Arc<EngineModule> {
    let (code, offsets) = build_native_entry_code();
    let imported = u32::try_from(imports.len()).unwrap();
    let text = u32::try_from(code.len()).unwrap();
    let mut known: Vec<(u32, FuncType)> = imports
        .iter()
        .enumerate()
        .map(|(i, (_, _, ty))| (u32::try_from(i).unwrap(), ty.clone()))
        .collect();
    known.push((imported, FuncType::new(engine, [], [])));
    known.push((
        imported + 1,
        FuncType::new(engine, [ValType::I32], [ValType::I32]),
    ));
    let mut funcs = vec![0u32; imports.len()];
    funcs.extend_from_slice(&offsets);
    let spec = NativeModuleSpec {
        image: code,
        text,
        funcs,
        entries: offsets,
        traps: Box::default(),
        rodata: Rodata::default(),
        known,
        imports: imports
            .into_iter()
            .map(|(m, n, ty)| (m, n, ExternType::Func(ty)))
            .collect(),
        tables: Vec::new(),
        globals: Vec::new(),
        exports: vec![
            (init_name.into(), NativeExport::Func(imported)),
            (poll_name.into(), NativeExport::Func(imported + 1)),
        ],
        start: None,
    };
    // SAFETY: `build_nop_entry_code` emits valid host machine code matching
    // `hd_engine::switch::enter`.
    let module = unsafe { EngineModule::from_native(engine, spec) }.expect("from_native");
    assert!(module.vmctx_layout().is_some());
    Arc::new(module)
}

fn build_native_entry_code() -> (Vec<u8>, Vec<u32>) {
    build_nop_entry_code()
}

fn captured_io() -> (HostIo, Shared, Shared) {
    let out = Shared::default();
    let err = Shared::default();
    let io = HostIo {
        out: Box::new(out.clone()),
        err: Box::new(err.clone()),
        input: None,
    };
    (io, out, err)
}

fn default_setup() -> HostSetup {
    HostSetup {
        args: Vec::new(),
        program: "native-host-abi-test".into(),
        grants: Grants::default(),
        limits: Limits::default(),
    }
}

/// 1. Zero-copy `GuestMemory::Native` guest->host `(ptr, len)` read and
///    host->guest `reply_buf` + `VmCtx` (`REPLY_PTR`/`REPLY_LEN`) delivery,
///    including >64 KiB payloads that previously required `hd.x` growth.
#[test]
fn native_zero_copy_guest_read_and_large_reply_buf_vmctx_delivery() {
    let native_engine = NativeEngine::new(EngineConfig::default()).expect("native engine");
    let raw_engine = native_engine.raw_engine();

    // Build a native-pointer module importing `hd:rt` `stdout` and `hd:prim`
    // `string_upper` with 64-bit `(ptr, len)` parameters.
    let imports = vec![
        (
            "hd:rt".into(),
            "stdout".into(),
            FuncType::new(raw_engine, [ValType::I64, ValType::I64], []),
        ),
        (
            "hd:prim".into(),
            "string_upper".into(),
            FuncType::new(raw_engine, [ValType::I64, ValType::I64], [ValType::I64]),
        ),
    ];
    let eng_mod = build_native_module(raw_engine, "hd.init", "hd.poll", imports);
    let host_mod = Module::from_native(Arc::clone(&eng_mod));

    // A. `NativeEngine::instantiate_native_os` connects `Host` in
    //    `GuestMemory::Native` mode with zero `hd.x` / `c_heap` and drives it.
    let (io, _out, _err) = captured_io();
    let mut inst = native_engine
        .instantiate_native_os(&host_mod, &default_setup(), io, None)
        .expect("instantiate_native_os");
    assert!(inst.host().is_native_memory());
    assert!(inst.host().memory.is_none());
    assert_eq!(inst.init(), RunEnd::Exit(0));
    assert_eq!(hd_run::drive(&mut inst, usize::MAX), RunEnd::Exit(0));

    // Verify `instantiate_native_os` refuses a linear-memory Wasm module.
    let linear_wasm = minimal_linear_wasm();
    let linear_mod = native_engine
        .load(&linear_wasm, &hd_cache::MemoryStore::default())
        .expect("load linear wasm");
    let (io_lin, _, _) = captured_io();
    assert!(
        native_engine
            .instantiate_native_os(&linear_mod, &default_setup(), io_lin, None)
            .is_err(),
        "instantiate_native_os must reject a linear-memory Wasm module"
    );

    // B. Live end-to-end host import invocation in `GuestMemory::Native` mode:
    //    - Guest -> Host: pass a 128 KiB (>64 KiB!) string via raw 64-bit `(ptr, len)`
    //      with ZERO `hd.x` copy-in.
    //    - Host -> Guest: `string_upper` writes >128 KiB reply into `host.reply_buf`
    //      and publishes `(REPLY_PTR, REPLY_LEN)` into `VmCtx`.
    let (io, out, _err) = captured_io();
    let host = Host::new(
        io,
        Vec::new(),
        "test".into(),
        Grants::default(),
        None,
        hd_host::Network::ALL,
    );
    let mut store = Store::new(raw_engine, host);
    store.set_epoch_deadline(u64::MAX / 2);

    let mut linker = Linker::new(raw_engine);
    let mut defined = HashSet::default();
    define(&mut linker, &eng_mod, RuntimeProfile::Default, &mut defined).expect("define");
    let instance = linker
        .instantiate(&mut store, &eng_mod)
        .expect("instantiate native");
    assert!(instance.vmctx_ptr(&store).is_some());
    store.data_mut().attach_native(instance);
    assert!(store.data().is_native_memory());
    assert!(store.data().memory.is_none());

    // Call `hd:rt` `stdout(ptr, len)` with a real 64-bit pointer (no `hd.x`!).
    let greeting = "zero-copy native stdout!";
    let stdout_fn = linker
        .get(&mut store, "hd:rt", "stdout")
        .expect("stdout import")
        .into_func()
        .expect("func");
    stdout_fn
        .call(
            &mut store,
            &[
                Val::I64((greeting.as_ptr() as usize as u64).cast_signed()),
                Val::I64((greeting.len() as u64).cast_signed()),
            ],
            &mut [],
        )
        .expect("call stdout");
    store.data_mut().finish_run(false);
    assert_eq!(String::from_utf8(out.take()).unwrap(), greeting);

    // Call `hd:prim` `string_upper(ptr, len)` with a 128 KiB (>64 KiB) input!
    let large_input = "ab".repeat(64 * 1024); // 128 KiB
    let upper_fn = linker
        .get(&mut store, "hd:prim", "string_upper")
        .expect("string_upper import")
        .into_func()
        .expect("func");
    let mut res = [Val::I64(0)];
    upper_fn
        .call(
            &mut store,
            &[
                Val::I64((large_input.as_ptr() as usize as u64).cast_signed()),
                Val::I64((large_input.len() as u64).cast_signed()),
            ],
            &mut res,
        )
        .expect("call string_upper");
    let expected_wire_len = res[0].i64().expect("i64 len").cast_unsigned();
    assert!(
        expected_wire_len > 128 * 1024,
        "reply must exceed 64 KiB Wasm page size"
    );

    // Read `(REPLY_PTR, REPLY_LEN)` directly from `VmCtx`!
    let (reply_ptr, reply_len) = instance.reply(&store).expect("native vmctx reply");
    assert_eq!(reply_len, expected_wire_len);
    assert!(!reply_ptr.is_null());
    let reply_usize = usize::try_from(reply_len).unwrap();
    // SAFETY: `reply_ptr..reply_ptr + reply_len` points into `Host::reply_buf`,
    // which remains live and unmodified while `store` is not mutated.
    let raw_reply = unsafe { std::slice::from_raw_parts(reply_ptr, reply_usize) };
    assert_eq!(raw_reply, store.data().reply_bytes());
    let mut dec = hd_host::internals::codec::Dec::new(raw_reply);
    let decoded = <String as hd_host::internals::codec::Wire>::dec(&mut dec).expect("decode");
    assert_eq!(decoded.len(), large_input.len());
    assert!(decoded.bytes().all(|b| b == b'A' || b == b'B'));
    assert!(decoded.starts_with("ABAB"));

    // C. Direct `put_bytes` with a 192 KiB payload, then reuse with a 16-byte payload.
    let huge: Vec<u8> = (0u32..(192 * 1024))
        .map(|i| u8::try_from(i % 251).unwrap())
        .collect();
    let written = put_bytes(&mut store, &huge).expect("put_bytes 192 KiB");
    assert_eq!(written, i64::try_from(huge.len()).unwrap());
    let (p1, l1) = instance.reply(&store).expect("reply 1");
    let l1_usize = usize::try_from(l1).unwrap();
    assert_eq!(l1_usize, huge.len());
    // SAFETY: `p1..p1 + l1` is `Host::reply_buf`.
    assert_eq!(unsafe { std::slice::from_raw_parts(p1, l1_usize) }, &huge);

    let tiny = b"reused reply buf";
    put_bytes(&mut store, tiny).expect("put_bytes tiny");
    let (p2, l2) = instance.reply(&store).expect("reply 2");
    let l2_usize = usize::try_from(l2).unwrap();
    assert_eq!(l2_usize, tiny.len());
    // SAFETY: `p2..p2 + l2` is `Host::reply_buf`.
    assert_eq!(unsafe { std::slice::from_raw_parts(p2, l2_usize) }, tiny);

    // D. Validation: empty with null OK; non-empty with null rejected; overflow rejected;
    //    both single-threaded and multi-threaded atomic read/write paths verified.
    assert!(
        read_native_bytes(0, 0, false)
            .expect("empty null")
            .is_empty()
    );
    assert!(
        read_native_bytes(0, 0, true)
            .expect("empty null atomic")
            .is_empty()
    );
    assert!(
        read_native_bytes(0, 1, false)
            .unwrap_err()
            .downcast_ref::<Stop>()
            .is_some()
    );
    assert!(
        read_native_bytes(usize::MAX - 4, 8, false)
            .unwrap_err()
            .downcast_ref::<Stop>()
            .is_some()
    );
    assert!(
        write_native_bytes(0, &[1], true)
            .unwrap_err()
            .downcast_ref::<Stop>()
            .is_some()
    );

    let mut scratch = [0u8; 32];
    let payload = b"atomic native roundtrip payload!";
    write_native_bytes(scratch.as_mut_ptr() as usize, payload, true).expect("atomic write");
    assert_eq!(
        read_native_bytes(scratch.as_ptr() as usize, payload.len(), true).expect("atomic read"),
        payload
    );

    // Verify `bytes` / `text` helper directly through a host function `Caller`.
    let mut check_linker = Linker::new(raw_engine);
    check_linker
        .func_new(
            "test",
            "echo",
            FuncType::new(raw_engine, [ValType::I64, ValType::I64], [ValType::I64]),
            |mut caller, params, out| {
                let raw = bytes(&mut caller, params, 0)?;
                let txt = text(&mut caller, params, 0)?;
                assert_eq!(raw, txt.as_bytes());
                out[0] = Val::I64(put_bytes(&mut caller, &raw)?);
                Ok(())
            },
        )
        .expect("echo");
    let echo = check_linker
        .get(&mut store, "test", "echo")
        .unwrap()
        .into_func()
        .unwrap();
    let msg = "direct caller check";
    let mut echo_out = [Val::I64(0)];
    echo.call(
        &mut store,
        &[
            Val::I64((msg.as_ptr() as usize as u64).cast_signed()),
            Val::I64((msg.len() as u64).cast_signed()),
        ],
        &mut echo_out,
    )
    .expect("echo call");
    assert_eq!(echo_out[0].i64(), Some(i64::try_from(msg.len()).unwrap()));
    assert_eq!(store.data().reply_bytes(), msg.as_bytes());
}

fn minimal_linear_wasm() -> Vec<u8> {
    let mut types = TypeSection::new();
    types.ty().function([], []);
    types.ty().function([WasmValType::I32], [WasmValType::I32]);
    let mut funcs = FunctionSection::new();
    funcs.function(0).function(1);
    let mut mem = MemorySection::new();
    mem.memory(MemoryType {
        minimum: 1,
        maximum: None,
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    let mut exports = ExportSection::new();
    exports.export("hd.x", ExportKind::Memory, 0);
    exports.export("hd.init", ExportKind::Func, 0);
    exports.export("hd.poll", ExportKind::Func, 1);
    let mut init = Function::new([]);
    init.instruction(&I::End);
    let mut poll = Function::new([]);
    poll.instruction(&I::I32Const(0)).instruction(&I::End);
    let mut code = CodeSection::new();
    code.function(&init).function(&poll);
    let mut wasm = WasmModule::new();
    wasm.section(&types)
        .section(&funcs)
        .section(&mem)
        .section(&exports)
        .section(&code);
    wasm.finish()
}

extern "C" fn add_len_c(this: *mut c_void, slot: *mut u64, data: *const u8, len: usize) -> u64 {
    assert!(this.is_null());
    // SAFETY: `slot` and `data..data + len` are live test stack values.
    unsafe {
        let sum: u64 = std::slice::from_raw_parts(data, len)
            .iter()
            .map(|&b| u64::from(b))
            .sum();
        *slot += len as u64;
        sum
    }
}

/// 2. `host/package.rs` `borrow_native` (direct 64-bit `&T`, `&mut T`, `&[u8]`,
///    `&mut [u8]`, null rejection, alignment rejection, `&mut` overlap
///    rejection) and `place_c_ptr_native` + live C `Trampoline` call.
#[test]
fn native_package_borrow_and_c_direct_64bit_pointers() {
    let fixed = |at: usize, bytes: usize, mutable: bool| Region {
        at,
        len: Len::Fixed(bytes),
        mutable,
    };
    let list = |at: usize, count: usize, width: usize, mutable: bool| Region {
        at,
        len: Len::Count { count, width },
        mutable,
    };
    let i64_val = |v: usize| Val::I64((v as u64).cast_signed());

    // A. Direct 64-bit `&u64`, `&mut u64`, `&[u8]`, `&mut [u8]` in place.
    let shared_num: u64 = 0x1122_3344_5566_7788;
    let mut mutable_num: u64 = 100;
    let shared_bytes = [1u8, 2, 3, 4, 5];
    let mut mutable_bytes = [10u8, 20, 30, 40];

    let params = [
        i64_val(std::ptr::from_ref(&shared_num) as usize),
        i64_val(std::ptr::from_mut(&mut mutable_num) as usize),
        i64_val(shared_bytes.as_ptr() as usize),
        i64_val(shared_bytes.len()),
        i64_val(mutable_bytes.as_mut_ptr() as usize),
        i64_val(mutable_bytes.len()),
    ];
    let regions = [
        fixed(0, 8, false),
        fixed(1, 8, true),
        list(2, 3, 1, false),
        list(4, 5, 1, true),
    ];
    {
        let mut lent = borrow_native(&params, &regions).expect("borrow_native");
        assert_eq!(*lent.one::<u64>(0).expect("&u64"), 0x1122_3344_5566_7788);
        *lent.one_mut::<u64>(1).expect("&mut u64") += 23;
        assert_eq!(lent.slice::<u8>(2).expect("&[u8]"), &[1, 2, 3, 4, 5]);
        let dst = lent.slice_mut::<u8>(3).expect("&mut [u8]");
        dst[0] = 99;
        dst[3] = 77;
    }
    assert_eq!(mutable_num, 123);
    assert_eq!(mutable_bytes, [99, 20, 30, 77]);

    // B. Overlapping shared views are allowed; empty `&mut` (even null) is allowed.
    let mut buf = [0u32; 8];
    let base = buf.as_mut_ptr() as usize;
    let shared_overlap = [
        i64_val(base),
        i64_val(4),
        i64_val(base + 8),
        i64_val(4),
        i64_val(0),
        i64_val(0),
    ];
    assert!(
        borrow_native(
            &shared_overlap,
            &[
                list(0, 1, 4, false),
                list(2, 3, 4, false),
                list(4, 5, 4, true)
            ]
        )
        .is_ok()
    );

    // C. Null rejection when `len > 0`, overflow rejection.
    assert_eq!(
        borrow_native(&[i64_val(0), i64_val(4)], &[list(0, 1, 1, false)])
            .err()
            .unwrap(),
        "a lent reference is null"
    );
    assert_eq!(
        borrow_native(
            &[i64_val(usize::MAX - 4), i64_val(8)],
            &[list(0, 1, 1, false)]
        )
        .err()
        .unwrap(),
        "a lent reference overflows the address space"
    );

    // D. `&mut` overlap rejection (both directions: mut-then-shared, shared-then-mut).
    let overlap_params = [i64_val(base), i64_val(4), i64_val(base + 12), i64_val(2)];
    assert_eq!(
        borrow_native(
            &overlap_params,
            &[list(0, 1, 4, true), list(2, 3, 4, false)]
        )
        .err()
        .unwrap(),
        "a `&mut` lent reference overlaps another"
    );
    assert_eq!(
        borrow_native(
            &overlap_params,
            &[list(0, 1, 4, false), list(2, 3, 4, true)]
        )
        .err()
        .unwrap(),
        "a `&mut` lent reference overlaps another"
    );

    // E. Misaligned `u64` / `u32` rejected by `Borrowed::slice` / `Borrowed::one`.
    let raw_bytes = [0u8; 16];
    let misaligned = (raw_bytes.as_ptr() as usize) + 1;
    let mut lent =
        borrow_native(&[i64_val(misaligned), i64_val(1)], &[list(0, 1, 4, false)]).unwrap();
    assert!(
        lent.slice::<u32>(0).is_err(),
        "misaligned u32 slice must fail"
    );

    // F. O(k log k) disjoint check across 64 reverse-ordered spans.
    let mut many = vec![0u64; 64];
    let many_base = many.as_mut_ptr() as usize;
    let mut many_params = Vec::with_capacity(64);
    let mut many_regions = Vec::with_capacity(64);
    for i in 0..64usize {
        let rev = 63 - i;
        many_params.push(i64_val(many_base + rev * 8));
        many_regions.push(fixed(i, 8, true));
    }
    let mut lent = borrow_native(&many_params, &many_regions).expect("64 disjoint &mut u64");
    for i in 0..64usize {
        *lent.one_mut::<u64>(i).unwrap() = (i as u64) + 1;
    }
    drop(lent);
    assert_eq!(many[0], 64);
    assert_eq!(many[63], 1);

    // G. `define_c` 64-bit direct pointer translation (`place_c_ptr_native`) +
    //    live C `Trampoline` call with direct 64-bit pointers (no `c_heap`, no `base + at`).
    let mut target: u64 = 40;
    let target_ptr = std::ptr::from_mut(&mut target) as usize as u64;
    let text_bytes = b"hd-native-c";
    let text_ptr = text_bytes.as_ptr() as usize as u64;

    assert_eq!(place_c_ptr_native(target_ptr, 8, 8).unwrap(), target_ptr);
    assert_eq!(
        place_c_ptr_native(text_ptr, text_bytes.len() as u64, 1).unwrap(),
        text_ptr
    );
    assert_eq!(place_c_ptr_native(0, 0, 8).unwrap(), 0);
    // Reject null when bytes > 0:
    assert!(place_c_ptr_native(0, 8, 8).is_err());
    // Reject misaligned pointer:
    assert!(place_c_ptr_native(target_ptr + 2, 8, 8).is_err());
    // Reject address-space overflow:
    assert!(place_c_ptr_native(u64::MAX - 3, 8, 1).is_err());

    let sig = Sig {
        params: vec![CType::Ptr, CType::Ptr, CType::Ptr, CType::Ptr],
        result: Some(CType::U64),
    };
    let trampoline = Trampoline::of(&sig).expect("trampoline");
    let c_slot_ptr = place_c_ptr_native(target_ptr, 8, 8).unwrap();
    let c_str_ptr = place_c_ptr_native(text_ptr, text_bytes.len() as u64, 1).unwrap();
    // SAFETY: `add_len_c` matches `sig`, and both pointers are live and validated.
    let checksum = unsafe {
        trampoline.call(
            add_len_c as *const c_void,
            &[0, c_slot_ptr, c_str_ptr, text_bytes.len() as u64],
        )
    };
    assert_eq!(target, 40 + text_bytes.len() as u64);
    assert_eq!(
        checksum,
        text_bytes.iter().map(|&b| u64::from(b)).sum::<u64>()
    );
}

/// 3. Native worker `watch_native` using `hd_engine::os_wait_u32` /
///    `os_notify` directly on a heap `AtomicU32` with ZERO `SharedMemory`.
#[test]
fn native_worker_watch_direct_os_wait_and_notify_without_shared_memory() {
    // Reject null and misaligned addresses without spawning a waiter thread.
    assert!(unsafe { watch_native(0, 0) }.is_err());
    let unaligned_buf = [0u8; 8];
    assert!(unsafe { watch_native((unaligned_buf.as_ptr() as usize) + 1, 0) }.is_err());

    // A. Immediate completion on mismatch (`*word != seen`).
    let word = Box::new(AtomicU32::new(7));
    let ptr = std::ptr::from_ref(&*word) as usize;
    // SAFETY: `word` stays live until the suspension completes.
    let mut susp = unsafe { watch_native(ptr, 0) }.expect("watch_native mismatch");
    let mut handles = hd_host::internals::native::Handles::default();
    let start = Instant::now();
    loop {
        if let Some(res) = susp.finish(&mut handles) {
            assert_eq!(res.unwrap(), Vec::<u8>::new());
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "mismatch timed out"
        );
        thread::sleep(Duration::from_millis(1));
    }

    // B. Live cross-thread wake via `hd_engine::os_notify` on a heap `AtomicU32`.
    let word = Arc::new(AtomicU32::new(0));
    let ptr = std::ptr::from_ref(&*word) as usize;
    // SAFETY: `Arc<AtomicU32>` stays live across the wait.
    let mut susp = unsafe { watch_native(ptr, 0) }.expect("watch_native live");
    let waker_word = Arc::clone(&word);
    let notifier = thread::spawn(move || {
        thread::sleep(Duration::from_millis(20));
        waker_word.store(1, Ordering::Release);
        // SAFETY: `waker_word` is a live 4-byte-aligned `AtomicU32`.
        unsafe { os_notify(std::ptr::from_ref(&*waker_word), u32::MAX) }.expect("os_notify");
    });
    let start = Instant::now();
    loop {
        if let Some(res) = susp.finish(&mut handles) {
            assert_eq!(res.unwrap(), Vec::<u8>::new());
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "live wake timed out"
        );
        thread::sleep(Duration::from_millis(1));
    }
    notifier.join().expect("notifier join");

    // C. Abort wakes parked waiter via `os_notify` and joins cleanly before
    //    `word` is dropped (no use-after-free, no spin).
    let cancel_word = Box::new(AtomicU32::new(0));
    let cancel_ptr = std::ptr::from_ref(&*cancel_word) as usize;
    // SAFETY: `cancel_word` stays live until `drop(call)` completes.
    let call = unsafe { watch_native(cancel_ptr, 0) }.expect("watch_native cancel");
    thread::sleep(Duration::from_millis(40));
    let before = WATCH_NOTIFIES.load(Ordering::SeqCst);
    let started = Instant::now();
    drop(call);
    let waited_ms = started.elapsed().as_millis();
    let wake_count = WATCH_NOTIFIES.load(Ordering::SeqCst) - before;
    assert!(
        wake_count >= 1 && (wake_count as u128) <= waited_ms + 2,
        "{wake_count} notifies in {waited_ms} ms"
    );
    drop(cancel_word);
}

fn session_wasm(words: &[u32]) -> Vec<u8> {
    let mut data = Vec::with_capacity(words.len() * 4);
    for &w in words {
        data.extend_from_slice(&w.to_le_bytes());
    }
    let mut wasm = WasmModule::new();
    wasm.section(&CustomSection {
        name: "hd.session".into(),
        data: data.into(),
    });
    wasm.finish()
}

fn durable_stage() -> hd_run::journal::SharedStage {
    static STAGES: OnceLock<hd_stages_native::Stages> = OnceLock::new();
    let stages = STAGES.get_or_init(|| {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/stages/native");
        hd_stages_native::Stages::kept(dir.as_ref(), &[hd_stages::Program::Durable], |why| {
            panic!("{why}")
        })
    });
    hd_stages::durable::session(
        stages
            .tool(hd_stages::Program::Durable)
            .expect("durable stage"),
    )
}

/// 4. `SessionInfo` v2 parsing (alongside v1), 8-byte relocation patching on
///    high-bit 64-bit addresses (`0x0000_6000_0000_0000`), and native-mode
///    pure journal-replay rollback (zero `MemoryImage` 4 KiB page diffs).
#[test]
fn session_info_v2_and_64bit_relocations_and_native_rollback() {
    // A. Version 1 (32-bit Wasm) and Version 2 (64-bit native) parsing + bounds.
    let v1_wasm = session_wasm(&[1, 0, 24, 3, 2, 0, 20]);
    let v1 = SessionInfo::read(&v1_wasm)
        .expect("v1 parse")
        .expect("v1 present");
    assert_eq!(v1.ptr_bytes, 4);
    assert!(!v1.is_native());
    assert_eq!(v1.epoch, 0);
    assert_eq!(v1.data_bytes, 24);
    assert_eq!(v1.table_len, 3);
    assert_eq!(v1.relocations, vec![0, 20]);

    // Offset 20 with `data_bytes = 24` passes v1 (`20 + 4 <= 24`) but MUST
    // fail v2 (`20 + 8 = 28 > 24`)!
    let v2_oob = session_wasm(&[2, 1, 24, 0, 1, 20]);
    assert!(
        SessionInfo::read(&v2_oob).is_err(),
        "v2 must reject offset + 8 > data_bytes"
    );

    // Valid v2: offsets 0 and 16 within `data_bytes = 24` (`16 + 8 == 24`).
    let v2_wasm = session_wasm(&[2, 1, 24, 5, 2, 0, 16]);
    let v2 = SessionInfo::read(&v2_wasm)
        .expect("v2 parse")
        .expect("v2 present");
    assert_eq!(v2.ptr_bytes, 8);
    assert!(v2.is_native());
    assert_eq!(v2.epoch, 1);
    assert_eq!(v2.data_bytes, 24);
    assert_eq!(v2.table_len, 5);
    assert_eq!(v2.relocations, vec![0, 16]);

    // Unsupported version 3 rejected.
    assert!(SessionInfo::read(&session_wasm(&[3, 0, 16, 0, 0])).is_err());

    // B. 8-byte relocation patching on high-bit 64-bit address `0x0000_6000_0000_0000`.
    let high_addr: u64 = 0x0000_6000_0000_0000;
    let mut segment = [0xAAu8; 48];
    // Write 3 unpatched compile-time pointers relative to `SESSION_DATA_BASE = 16`.
    segment[0..8].copy_from_slice(&16u64.to_le_bytes());
    segment[16..24].copy_from_slice(&48u64.to_le_bytes());
    segment[40..48].copy_from_slice(&1024u64.to_le_bytes());

    relocate_64(&mut segment, high_addr, SESSION_DATA_BASE, &[0, 16, 40]).expect("relocate_64");

    assert_eq!(
        u64::from_le_bytes(segment[0..8].try_into().unwrap()),
        high_addr
    );
    assert_eq!(
        u64::from_le_bytes(segment[16..24].try_into().unwrap()),
        high_addr + 32
    );
    assert_eq!(
        u64::from_le_bytes(segment[40..48].try_into().unwrap()),
        high_addr + 1008
    );
    // Untouched sentinel bytes between slots remain intact.
    assert_eq!(&segment[8..16], &[0xAA; 8]);
    assert_eq!(&segment[24..40], &[0xAA; 16]);

    // Out-of-bounds relocation rejected.
    assert!(relocate_64(&mut segment, high_addr, SESSION_DATA_BASE, &[44]).is_err());

    // C. Native-mode session run + pure journal-replay rollback (no `MemoryImage`!).
    let engine = NativeEngine::new(EngineConfig::default()).expect("engine");
    let raw_engine = engine.raw_engine();
    let base_mod = build_native_module(raw_engine, "hd.init.1", "hd.poll.1", Vec::new());
    let (io, _out, _err) = captured_io();
    let mut session = engine
        .session(&default_setup(), io, durable_stage())
        .expect("session");
    let info = SessionInfo {
        epoch: 0,
        data_bytes: 0,
        table_len: 0,
        ptr_bytes: 8,
        relocations: Vec::new(),
    };
    let code = hd_base::hash128(b"native-session-epoch-0");
    let ran = session
        .run_native(
            Arc::clone(&base_mod),
            code,
            info.clone(),
            &[(1, "1 + 1")],
            Some(1),
        )
        .expect("run_native input 1");
    assert_eq!(ran.live, Some((RunEnd::Exit(0), End::Exit(0))));
    assert!(ran.kept.is_empty());

    // Trigger native rollback (`live = None`): tears down native session state
    // and replays kept input 1 via `hd_run::journal::Replay` with zero
    // `MemoryImage` snapshots!
    let rolled = session
        .run_native(base_mod, code, info, &[(1, "1 + 1")], None)
        .expect("native journal-replay rollback");
    assert_eq!(rolled.kept, vec![1]);
    assert_eq!(rolled.live, None);
    let retention = session.retention().expect("retention");
    assert_eq!(
        retention.snapshot_bytes, 0,
        "native session rollback must never capture linear MemoryImage snapshots"
    );
}

/// 5. Durable `boundary.rs` native-pointer `Site::region` capture + `put_heap`
///    replay (both single-threaded and multi-threaded atomic modes).
#[test]
fn durable_boundary_native_pointer_region_capture_and_put_heap_replay() {
    let native_engine = NativeEngine::new(EngineConfig::default()).expect("engine");
    let raw_engine = native_engine.raw_engine();
    let eng_mod = build_native_module(raw_engine, "hd.init", "hd.poll", Vec::new());

    let (io, _out, _err) = captured_io();
    let host = Host::new(
        io,
        Vec::new(),
        "durable-native".into(),
        Grants::default(),
        None,
        hd_host::Network::ALL,
    );
    let mut store = Store::new(raw_engine, host);
    store.set_epoch_deadline(u64::MAX / 2);
    let instance = Instance::new(&mut store, &eng_mod, &[]).expect("instantiate");
    store.data_mut().attach_native(instance);
    assert!(matches!(store.data().guest_memory, GuestMemory::Native(_)));
    assert!(store.data().memory.is_none());

    // Live guest buffers at real 64-bit pointers (no `hd.heap`!).
    let mut scalar: u64 = 0xCAFE_BABE_1234_5678;
    let mut array: [u64; 4] = [11, 22, 33, 44];
    let scalar_ptr = std::ptr::from_mut(&mut scalar) as usize;
    let array_ptr = array.as_mut_ptr() as usize;

    let params = [
        Val::I64((scalar_ptr as u64).cast_signed()),
        Val::I64((array_ptr as u64).cast_signed()),
        Val::I64(4),
    ];
    let fixed_region = Region {
        at: 0,
        len: Len::Fixed(8),
        mutable: true,
    };
    let list_region = Region {
        at: 1,
        len: Len::Count { count: 2, width: 8 },
        mutable: true,
    };

    // Capture via `boundary::region_bytes` and `guest_heap_bytes`.
    let captured_scalar = region_bytes(&store, &params, fixed_region).expect("capture fixed");
    assert_eq!(captured_scalar, 0xCAFE_BABE_1234_5678u64.to_le_bytes());

    let captured_array = region_bytes(&store, &params, list_region).expect("capture list");
    let mut expected_array = Vec::new();
    for v in array {
        expected_array.extend_from_slice(&v.to_le_bytes());
    }
    assert_eq!(captured_array, expected_array);
    assert_eq!(
        guest_heap_bytes(&store, array_ptr, 32).as_deref(),
        Some(expected_array.as_slice())
    );

    // Replay via `boundary::put_heap` directly into 64-bit native pointers.
    let replayed_scalar = 0xDEAD_BEEF_9988_7766u64.to_le_bytes();
    put_heap(&mut store, scalar_ptr, &replayed_scalar).expect("put_heap scalar");
    assert_eq!(scalar, 0xDEAD_BEEF_9988_7766);

    let mut replayed_array = Vec::new();
    for v in [101u64, 202, 303, 404] {
        replayed_array.extend_from_slice(&v.to_le_bytes());
    }
    put_heap(&mut store, array_ptr, &replayed_array).expect("put_heap array");
    assert_eq!(array, [101, 202, 303, 404]);

    // Reject null (with len > 0) and overflowing regions in native mode.
    let bad_null = [Val::I64(0)];
    assert!(region_bytes(&store, &bad_null, fixed_region).is_err());
    assert!(put_heap(&mut store, 0, &[1, 2, 3, 4]).is_err());
    assert!(put_heap(&mut store, usize::MAX - 2, &[1, 2, 3, 4]).is_err());
    // Empty replay with null pointer is a valid no-op.
    put_heap(&mut store, 0, &[]).expect("empty put_heap");
}

#[cfg(target_arch = "aarch64")]
fn build_thread_writer_code() -> (Vec<u8>, Vec<u32>) {
    fn emit(buf: &mut Vec<u8>, insns: &[u32]) -> u32 {
        let off = u32::try_from(buf.len()).unwrap();
        for &w in insns {
            buf.extend_from_slice(&w.to_le_bytes());
        }
        off
    }
    let mut code = Vec::new();
    let init = emit(&mut code, &[0xD65F_03C0]); // ret
    let poll = emit(&mut code, &[0xB900_003F, 0xD65F_03C0]); // str wzr, [x1]; ret
    // hd.thread(block: i64, stopped: i32) -> (): *(block as *mut u32) = 42 (release)
    let thread_fn = emit(
        &mut code,
        &[
            0xF940_0029, // ldr x9, [x1, #0]
            0x5280_054A, // movz w10, #42
            0x889F_FD2A, // stlr w10, [x9]
            0xD65F_03C0, // ret
        ],
    );
    (code, vec![init, poll, thread_fn])
}

#[cfg(target_arch = "x86_64")]
fn build_thread_writer_code() -> (Vec<u8>, Vec<u32>) {
    fn emit(buf: &mut Vec<u8>, bytes: &[u8]) -> u32 {
        let off = u32::try_from(buf.len()).unwrap();
        buf.extend_from_slice(bytes);
        off
    }
    let mut code = Vec::new();
    let init = emit(&mut code, &[0xC3]);
    #[cfg(not(target_os = "windows"))]
    let poll = emit(&mut code, &[0xC7, 0x06, 0x00, 0x00, 0x00, 0x00, 0xC3]);
    #[cfg(target_os = "windows")]
    let poll = emit(&mut code, &[0xC7, 0x02, 0x00, 0x00, 0x00, 0x00, 0xC3]);
    #[cfg(not(target_os = "windows"))]
    let thread_fn = emit(
        &mut code,
        &[0x48, 0x8B, 0x06, 0xC7, 0x00, 0x2A, 0x00, 0x00, 0x00, 0xC3],
    );
    #[cfg(target_os = "windows")]
    let thread_fn = emit(
        &mut code,
        &[0x48, 0x8B, 0x02, 0xC7, 0x00, 0x2A, 0x00, 0x00, 0x00, 0xC3],
    );
    (code, vec![init, poll, thread_fn])
}

/// 6. Live `hd:rt` `thread_spawn` on a native-pointer module spawns an OS
///    worker thread with a fresh compact `VmCtx` (`Instance::make_native`) and
///    passes a real 64-bit `block` pointer directly to `hd.thread(block, 0)`
///    with ZERO `SharedMemory`.
#[test]
fn native_thread_spawn_shares_process_va_without_shared_memory() {
    let native_engine = NativeEngine::new(EngineConfig::default()).expect("native engine");
    let raw_engine = native_engine.raw_engine();

    let (code, offsets) = build_thread_writer_code();
    let text = u32::try_from(code.len()).unwrap();
    let spawn_ty = FuncType::new(raw_engine, [ValType::I64], [ValType::I32]);
    let mut funcs = vec![0u32]; // 1 imported function slot
    funcs.extend_from_slice(&offsets);
    let spec = NativeModuleSpec {
        image: code,
        text,
        funcs,
        entries: offsets,
        traps: Box::default(),
        rodata: Rodata::default(),
        known: vec![
            (0, spawn_ty.clone()),
            (1, FuncType::new(raw_engine, [], [])),
            (2, FuncType::new(raw_engine, [ValType::I32], [ValType::I32])),
            (
                3,
                FuncType::new(raw_engine, [ValType::I64, ValType::I32], []),
            ),
        ],
        imports: vec![(
            "hd:rt".into(),
            "thread_spawn".into(),
            ExternType::Func(spawn_ty),
        )],
        tables: Vec::new(),
        globals: Vec::new(),
        exports: vec![
            ("hd.init".into(), NativeExport::Func(1)),
            ("hd.poll".into(), NativeExport::Func(2)),
            ("hd.thread".into(), NativeExport::Func(3)),
        ],
        start: None,
    };
    // SAFETY: `build_thread_writer_code` emits valid host machine code.
    let eng_mod = Arc::new(unsafe { EngineModule::from_native(raw_engine, spec) }.unwrap());
    let host_mod = Module::from_native(Arc::clone(&eng_mod));

    let (io, _out, _err) = captured_io();
    let mut inst = native_engine
        .instantiate_native_os(&host_mod, &default_setup(), io, None)
        .expect("instantiate_native_os");
    assert!(inst.host().is_native_memory());
    assert!(!inst.host().is_multithreaded());

    // Invoke `hd:rt` `thread_spawn(block_ptr)` directly via a linker bound to
    // `inst`'s store (or through `instantiate_native_os`'s `workers.spawn`).
    let mut linker = Linker::new(raw_engine);
    let mut defined = HashSet::default();
    define(&mut linker, &eng_mod, RuntimeProfile::Default, &mut defined).expect("define");
    let block = Box::new(AtomicU32::new(0));
    let block_ptr = std::ptr::from_ref(&*block) as usize as u64;

    let spawn_fn = linker
        .get(
            hd_host::internals::NativeInstanceExt::store_mut(&mut inst),
            "hd:rt",
            "thread_spawn",
        )
        .expect("thread_spawn")
        .into_func()
        .expect("func");
    let mut out = [Val::I32(0)];
    spawn_fn
        .call(
            hd_host::internals::NativeInstanceExt::store_mut(&mut inst),
            &[Val::I64(block_ptr.cast_signed())],
            &mut out,
        )
        .expect("call thread_spawn");
    assert_eq!(out[0].i32(), Some(1), "native thread must start cleanly");
    assert!(inst.host().is_multithreaded());

    // Wait for the spawned OS thread to write `42` directly through the 64-bit
    // pointer into our shared process virtual address space!
    let start = Instant::now();
    while block.load(Ordering::Acquire) != 42 {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "native thread did not write through 64-bit block pointer"
        );
        thread::sleep(Duration::from_millis(1));
    }
}
