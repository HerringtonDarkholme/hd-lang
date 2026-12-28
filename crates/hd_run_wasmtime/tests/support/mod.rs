#![allow(dead_code, reason = "each test binary uses its own part")]

pub mod process_wire;

use std::collections::BTreeMap;
use std::fmt::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use wasm_encoder::{
    BlockType, CodeSection, DataSection, EntityType, ExportKind, ExportSection, Function,
    FunctionSection, ImportSection, Instruction as I, MemArg, MemorySection, MemoryType, Module,
    TypeSection, ValType,
};

const ARG_BASE: i32 = 1 << 20;
const HEX_BASE: i32 = 1 << 19;
pub const MEM: MemArg = MemArg {
    offset: 0,
    align: 0,
    memory_index: 0,
};

/// ABI field encoding, independent of the runtime codec; integers use `hd_base`.
#[derive(Default)]
pub struct Enc(pub Vec<u8>);

impl Enc {
    pub fn leb(mut self, value: u64) -> Self {
        hd_base::leb::put(&mut self.0, value);
        self
    }

    pub fn bytes(mut self, value: &[u8]) -> Self {
        self = self.leb(value.len() as u64);
        self.0.extend_from_slice(value);
        self
    }

    pub fn str(self, value: &str) -> Self {
        self.bytes(value.as_bytes())
    }
}

/// Tiny modules use the real import signatures and exports. Results are
/// rendered as hex so binary values, enum tags and lengths all remain visible.
pub struct Program {
    types: TypeSection,
    imports: ImportSection,
    import_count: u32,
    pub imported: BTreeMap<(String, String), u32>,
    type_count: u32,
    data: DataSection,
    next_data: i32,
    body: Vec<I<'static>>,
    pub expected: Vec<Vec<u8>>,
}

impl Program {
    pub fn new() -> Self {
        let mut p = Self {
            types: TypeSection::new(),
            imports: ImportSection::new(),
            import_count: 0,
            imported: BTreeMap::new(),
            type_count: 0,
            data: DataSection::new(),
            next_data: ARG_BASE,
            body: Vec::new(),
            expected: Vec::new(),
        };
        assert_eq!(p.import("hd:rt", "stderr", &[ValType::I32], &[]), 0);
        let console = p.import("hd:Console", "write_sync", &[ValType::I32], &[ValType::I32]);
        p.load_args(b"core-parity\n");
        p.instructions(&[I::I32Const(12), I::Call(console), I::Drop]);
        p
    }

    pub fn ty(&mut self, params: &[ValType], results: &[ValType]) -> u32 {
        let index = self.type_count;
        self.types.ty().function(params.to_vec(), results.to_vec());
        self.type_count += 1;
        index
    }

    pub fn import(
        &mut self,
        module: &str,
        name: &str,
        params: &[ValType],
        results: &[ValType],
    ) -> u32 {
        let key = (module.to_owned(), name.to_owned());
        if let Some(index) = self.imported.get(&key) {
            return *index;
        }
        let ty = self.ty(params, results);
        let index = self.import_count;
        self.imports.import(module, name, EntityType::Function(ty));
        self.import_count += 1;
        self.imported.insert(key, index);
        index
    }

    pub fn instructions(&mut self, instructions: &[I<'static>]) {
        self.body.extend_from_slice(instructions);
    }

    pub fn load_args(&mut self, bytes: &[u8]) {
        let offset = self.next_data;
        self.next_data += i32::try_from(bytes.len()).unwrap() + 1;
        self.data.active(
            0,
            &wasm_encoder::ConstExpr::i32_const(offset),
            bytes.iter().copied(),
        );
        self.instructions(&[
            I::I32Const(0),
            I::I32Const(offset),
            I::I32Const(i32::try_from(bytes.len()).unwrap()),
            I::MemoryCopy {
                src_mem: 0,
                dst_mem: 0,
            },
        ]);
    }

    /// Like `call`, for a method whose `.start` may also be pending: then
    /// it waits in `block` and takes the result from `.finish`.
    pub fn call_waiting(
        &mut self,
        module: &str,
        method: &str,
        args: impl AsRef<[u8]>,
        expected: Vec<u8>,
    ) {
        let args = args.as_ref();
        let start = self.import(
            module,
            &format!("{method}.start"),
            &[ValType::I32],
            &[ValType::I32, ValType::I32],
        );
        let block = self.import("hd:rt", "block", &[], &[ValType::I32]);
        let finish = self.import(
            module,
            &format!("{method}.finish"),
            &[ValType::I32],
            &[ValType::I32],
        );
        self.load_args(args);
        self.instructions(&[
            I::I32Const(i32::try_from(args.len()).unwrap()),
            I::Call(start),
            I::LocalSet(0),
            I::LocalSet(1),
            I::LocalGet(1),
            I::If(BlockType::Empty),
            // The only pending operation, so the first batch holds it.
            I::Call(block),
            I::Drop,
            I::LocalGet(0),
            I::Call(finish),
            I::LocalSet(0),
            I::End,
        ]);
        self.dump();
        self.expected.push(expected);
    }

    /// ABI call with scalar arguments followed by an optional exchange
    /// buffer argument. A waiting call whose `.start` is pending waits in
    /// `block` and takes its result from `.finish`.
    pub fn abi_call(
        &mut self,
        module: &str,
        method: &str,
        scalars: &[i32],
        payload: Option<&[u8]>,
        waits: bool,
        expected: Vec<u8>,
    ) {
        let name = if waits {
            format!("{method}.start")
        } else {
            method.into()
        };
        let mut params = vec![ValType::I32; scalars.len()];
        if payload.is_some() {
            params.push(ValType::I32);
        }
        let results = if waits {
            vec![ValType::I32, ValType::I32]
        } else {
            vec![ValType::I32]
        };
        let index = self.import(module, &name, &params, &results);
        if let Some(bytes) = payload {
            self.load_args(bytes);
        }
        for scalar in scalars {
            self.instructions(&[I::I32Const(*scalar)]);
        }
        if let Some(bytes) = payload {
            self.instructions(&[I::I32Const(i32::try_from(bytes.len()).unwrap())]);
        }
        self.instructions(&[I::Call(index), I::LocalSet(0)]);
        if waits {
            let block = self.import("hd:rt", "block", &[], &[ValType::I32]);
            let finish = self.import(
                module,
                &format!("{method}.finish"),
                &[ValType::I32],
                &[ValType::I32],
            );
            self.instructions(&[
                I::LocalSet(1),
                I::LocalGet(1),
                I::If(BlockType::Empty),
                // The only pending operation, so the first batch holds it.
                I::Call(block),
                I::Drop,
                I::LocalGet(0),
                I::Call(finish),
                I::LocalSet(0),
                I::End,
            ]);
        }
        self.dump();
        self.expected.push(expected);
    }

    pub fn dump(&mut self) {
        // The dump function is the first defined function, whose index is
        // unknown until all imports have been appended. Patch it in finish.
        self.instructions(&[I::LocalGet(0), I::Call(u32::MAX)]);
    }

    pub fn finish(mut self, status: i32) -> (Vec<u8>, String) {
        self.body.push(I::End);
        let dump_type = self.ty(&[ValType::I32], &[]);
        let init_type = self.ty(&[], &[]);
        // `hd.poll(ctx)` takes the driver's context.
        let poll_type = self.ty(&[ValType::I32], &[ValType::I32]);
        let mut functions = FunctionSection::new();
        functions
            .function(dump_type)
            .function(init_type)
            .function(poll_type);
        let mut exports = ExportSection::new();
        exports.export("hd.x", ExportKind::Memory, 0);
        exports.export("hd.init", ExportKind::Func, self.import_count + 1);
        exports.export("hd.poll", ExportKind::Func, self.import_count + 2);
        let mut memory = MemorySection::new();
        memory.memory(MemoryType {
            minimum: 64,
            maximum: Some(64),
            memory64: false,
            shared: false,
            page_size_log2: None,
        });

        let mut dump = Function::new([(2, ValType::I32)]);
        let hex = self.next_data;
        self.data.active(
            0,
            &wasm_encoder::ConstExpr::i32_const(hex),
            b"0123456789abcdef".iter().copied(),
        );
        for instruction in [
            I::I32Const(0),
            I::LocalSet(1),
            I::Block(BlockType::Empty),
            I::Loop(BlockType::Empty),
            I::LocalGet(1),
            I::LocalGet(0),
            I::I32GeU,
            I::BrIf(1),
            I::LocalGet(1),
            I::I32Load8U(MEM),
            I::LocalSet(2),
            I::I32Const(HEX_BASE),
            I::LocalGet(1),
            I::I32Const(2),
            I::I32Mul,
            I::I32Add,
            I::I32Const(hex),
            I::LocalGet(2),
            I::I32Const(4),
            I::I32ShrU,
            I::I32Add,
            I::I32Load8U(MEM),
            I::I32Store8(MEM),
            I::I32Const(HEX_BASE + 1),
            I::LocalGet(1),
            I::I32Const(2),
            I::I32Mul,
            I::I32Add,
            I::I32Const(hex),
            I::LocalGet(2),
            I::I32Const(15),
            I::I32And,
            I::I32Add,
            I::I32Load8U(MEM),
            I::I32Store8(MEM),
            I::LocalGet(1),
            I::I32Const(1),
            I::I32Add,
            I::LocalSet(1),
            I::Br(0),
            I::End,
            I::End,
            I::I32Const(HEX_BASE),
            I::LocalGet(0),
            I::I32Const(2),
            I::I32Mul,
            I::I32Add,
            I::I32Const(10),
            I::I32Store8(MEM),
            I::I32Const(0),
            I::I32Const(HEX_BASE),
            I::LocalGet(0),
            I::I32Const(2),
            I::I32Mul,
            I::I32Const(1),
            I::I32Add,
            I::MemoryCopy {
                src_mem: 0,
                dst_mem: 0,
            },
            I::LocalGet(0),
            I::I32Const(2),
            I::I32Mul,
            I::I32Const(1),
            I::I32Add,
            I::Call(0),
            I::End,
        ] {
            dump.instruction(&instruction);
        }

        // Locals: result length, status, scratch, and two random i64s.
        let mut init = Function::new([(3, ValType::I32), (2, ValType::I64)]);
        for instruction in self.body {
            let instruction = match instruction {
                I::Call(u32::MAX) => I::Call(self.import_count),
                other => other,
            };
            init.instruction(&instruction);
        }
        let mut poll = Function::new([]);
        poll.instruction(&I::I32Const(status)).instruction(&I::End);
        let mut code = CodeSection::new();
        code.function(&dump).function(&init).function(&poll);
        let mut module = Module::new();
        module
            .section(&self.types)
            .section(&self.imports)
            .section(&functions)
            .section(&memory)
            .section(&exports)
            .section(&code)
            .section(&self.data);
        let expected = self
            .expected
            .iter()
            .map(|bytes| {
                let mut line = String::new();
                for byte in bytes {
                    write!(line, "{byte:02x}").unwrap();
                }
                line.push('\n');
                line
            })
            .collect();
        (module.finish(), expected)
    }
}

pub use hd_testkit::Scratch;

/// A fresh scratch directory under the canonical temporary directory,
/// removed on drop.
pub fn scratch() -> Scratch {
    static ID: AtomicU64 = AtomicU64::new(0);
    let base = hd_run::canonicalize(std::env::temp_dir()).unwrap();
    let name = format!("hd-core-parity-{}", ID.fetch_add(1, Ordering::Relaxed));
    Scratch::new(&base.to_string_lossy(), &name)
}

/// Loopback-only server with bounded connections and an explicit wake-up
/// for its accept loop. Its address stays fixed for both engine runs.
pub struct TcpFixture {
    pub address: std::net::SocketAddr,
    stopped: Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl TcpFixture {
    pub fn new(handler: impl Fn(TcpStream) + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = stopped.clone();
        let thread = std::thread::spawn(move || {
            for incoming in listener.incoming() {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let stream = incoming.unwrap();
                // Generous fixture timeouts: under load (e.g. conformance
                // running alongside) a guest engine can take several seconds
                // to connect and exchange bytes. The tests prove framing and
                // partial-read behaviour, not fast loopback.
                stream
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                stream
                    .set_write_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                handler(stream);
            }
        });
        Self {
            address,
            stopped,
            thread: Some(thread),
        }
    }
}

impl Drop for TcpFixture {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        // Generous wake-up bound under load.
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_secs(5));
        if let Some(thread) = self.thread.take()
            && let Err(error) = thread.join()
            && !std::thread::panicking()
        {
            std::panic::resume_unwind(error);
        }
    }
}
