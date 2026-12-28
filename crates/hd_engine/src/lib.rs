//! hd's own engine for WebAssembly on x86-64 Linux: QBE makes machine code of
//! a module (`compile`), and this runs it, with the names and the shapes of
//! Wasmtime's embedding API, so one host serves both engines
//! (`crates/hd_run_wasmtime`).
//!
//! - `layout.rs` says where code finds what is not in the guest's memory.
//! - `switch.rs` is the way in and out of code, `signal.rs` its traps, and
//!   `call.rs` the calls both ways.
//! - `code.rs` is a compiled module and its image on disk, `memory.rs` a
//!   memory, `store.rs`, `instance.rs` and `linker.rs` what runs.

// Its build script gives `build.rs` the translation's files.
use hd_stages as _;

mod call;
mod code;
#[doc(hidden)]
pub mod compile;
mod engine;
mod error;
mod instance;
#[doc(hidden)]
pub mod layout;
mod linker;
mod map;
mod memory;
mod profile;
mod signal;
mod store;
mod switch;
mod trace;
mod trap;
mod types;

pub use call::{Func, TypedFunc, WasmParams, WasmResults};
pub use code::Module;
pub use engine::{
    CacheStore, Config, Engine, Inlining, InstanceAllocationStrategy, OptLevel,
    PoolingAllocationConfig, ProfilingStrategy,
};
pub use error::{Error, OutOfMemory, Result};
pub use instance::{Export, Extern, Global, Instance, Memory, MemoryAccessError, Table};
pub use linker::{InstancePre, Linker};
pub use memory::{SharedMemory, WaitResult};
pub use profile::GuestProfiler;
pub use store::{
    AsContext, AsContextMut, Caller, Store, StoreContext, StoreContextMut, UpdateDeadline,
};
pub use trace::{FrameInfo, WasmBacktrace};
pub use trap::Trap;
pub use types::{
    ExportType, ExternType, FuncType, GlobalType, ImportType, MemoryType, Mutability, Ref,
    TableType, V128, Val, ValType,
};
