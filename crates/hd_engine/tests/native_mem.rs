//! Tests for Phase 2 native OS-memory primitives in `hd_engine`:
//! 1. Multi-threaded `os_wait_u32` + `os_notify` on heap-allocated `AtomicU32`
//!    (mismatch, wake-all, error handling).
//! 2. Faults, which std's `on_trap` (`lib/std/rt/trap.hd`) gives their trap.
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
    NativeModuleSpec, Rodata, Store, Trap, Val, ValType, os_notify, os_wait_u32,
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
    let f_trap_div = emit(&mut code, &[0x0000_0108]); // udf
    // 3: trap_unregistered() -> ()
    let f_trap_unreg = emit(&mut code, &[0x0000_0108]); // udf
    // 4: noop() -> ()
    let f_ret = emit(&mut code, &[0xD65F_03C0]);
    (
        code,
        [
            f_read_rodata,
            f_write_rodata,
            f_trap_div,
            f_trap_unreg,
            f_ret,
        ],
        vec![(f_trap_div, Trap::IntegerDivisionByZero as u8)],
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
    let engine = linked_engine();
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

    let mut store = Store::new(&engine, NativeCapture::default());
    // A program in the store has the `on_trap` that the engine asks.
    let program = Module::new(
        &engine,
        compile_hd_native(
            "pub fn main() -> void:\n    pass\n",
            hd_driver::BuildProfile::Release,
            hd_driver::OptLevel::Optimized,
        ),
    )
    .expect("a program");
    capturing(&engine)
        .instantiate(&mut store, &program)
        .expect("the program's instance");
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
    // The store runs on.
    assert_eq!(read_rodata.call(&mut store, ()).expect("call"), sentinel);
}

// ---------------------------------------------------------------------------
// 4. Live end-to-end compilation & execution of real hd programs with
//    `WasmTarget::Native` (`hdp2` + `VmCtx` + `Rodata`, ZERO Heap)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct NativeCapture {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    reply: Vec<u8>,
    panicked: bool,
}

fn linked_engine() -> Engine {
    let mut config = hd_engine::Config::new();
    config.linked(true);
    Engine::new(&config).expect("linked native engine")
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

    let linker = capturing(engine);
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

/// The host functions of a program that prints.
fn capturing(engine: &Engine) -> hd_engine::Linker<NativeCapture> {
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
    // A limit that is not `*` leaves each call to the host's provider.
    linker
        .func_new(
            "hd:prim",
            "host_scope",
            FuncType::new(engine, [ValType::I64, ValType::I64], []),
            |mut caller, _params, _results| {
                caller.data_mut().reply.clear();
                let ptr = caller.data_mut().reply.as_mut_ptr();
                caller.set_reply(ptr, 0)
            },
        )
        .expect("host_scope import");
    linker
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

    let engine = linked_engine();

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
    let engine = linked_engine();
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

#[test]
fn a_native_program_whose_stack_is_full_stops_each_time() {
    let source = r#"
fn deep(n: i64) -> i64:
    if n == 0: 0 else: 1 + deep(n + 1)

pub fn main() -> void $ Console:
    println("${deep(1)}")
"#;
    let engine = linked_engine();
    let wasm = compile_hd_native(
        source,
        hd_driver::BuildProfile::Checked,
        hd_driver::OptLevel::Dev,
    );
    let module = Module::new(&engine, &wasm).expect("compile hdp2");
    let mut store = Store::new(&engine, NativeCapture::default());
    let instance = capturing(&engine)
        .instantiate(&mut store, &module)
        .expect("native instantiate");
    let poll = instance
        .get_typed_func::<i32, i32>(&mut store, "hd.poll")
        .expect("hd.poll");
    for _ in 0..3 {
        let err = poll.call(&mut store, 0).expect_err("the stack ends");
        assert_eq!(err.downcast_ref::<Trap>(), Some(&Trap::StackOverflow));
        // The frames are those of the stack that was full, which the reading of the
        // fault did not write over.
        let trace = err.downcast_ref::<hd_engine::WasmBacktrace>();
        let frames = trace.expect("a trace").frames();
        assert!(frames.len() > 2, "{} frames", frames.len());
        let func = frames[1].func_index();
        assert!(frames[1..4].iter().all(|frame| frame.func_index() == func));
    }
}
