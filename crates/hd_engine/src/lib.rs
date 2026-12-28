//! hd's own engine for WebAssembly on x86-64 Linux: QBE makes machine code of
//! a module (`compile`), and this runs it, with the names and the shapes of
//! Wasmtime's embedding API, so one host serves both engines
//! (`crates/hd_run_wasmtime`). For any other target the crate is empty.
//!
//! - `layout.rs` says where code finds what is not in the guest's memory.
//! - `switch.rs` is the way in and out of code, `signal.rs` its traps, and
//!   `call.rs` the calls both ways.
//! - `code.rs` is a compiled module and its image on disk, `memory.rs` a
//!   memory, `store.rs`, `instance.rs` and `linker.rs` what runs.

#![cfg(all(target_arch = "x86_64", target_os = "linux"))]
#![allow(
    clippy::cast_possible_truncation,
    reason = "an address has 64 bits here, and a value's type is its low bits"
)]
#![allow(
    clippy::cast_ptr_alignment,
    reason = "x86-64 reads an unaligned number; `signal.rs` has what must be aligned"
)]

// Its build script gives `build.rs` the translation's files.
use hd_stages as _;

mod call;
mod code;
mod compile;
mod engine;
mod error;
mod instance;
mod layout;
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
pub use code::{Module, counted};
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
    ExportType, ExternType, FuncType, GlobalType, ImportType, MemoryType, MemoryTypeBuilder,
    Mutability, Ref, TableType, V128, Val, ValType,
};
