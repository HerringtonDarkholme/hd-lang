//! hd's own engine for WebAssembly on the systems that
//! `build.rs` names: QBE makes machine code of a module (`compile`), and this
//! runs it for the host (`crates/hd_host`).
//!
//! - `layout.rs` says where code finds what is not in the guest's memory.
//! - `arch` has what differs by processor, and `os` what differs by system:
//!   mappings, waits and traps.
//! - `switch.rs` is the way in and out of code, and `call.rs` the calls both
//!   ways.
//! - `code.rs` is a compiled module and its image on disk, `memory.rs` a
//!   memory, `store.rs`, `instance.rs` and `linker.rs` what runs.

#![cfg_attr(not(feature = "compiler"), allow(dead_code))]
#![allow(
    clippy::cast_possible_truncation,
    reason = "an address has 64 bits here, and a value's type is its low bits"
)]
#![allow(
    clippy::cast_ptr_alignment,
    reason = "guest memory accesses may be unaligned; alignment traps are checked explicitly"
)]

mod arch;
mod call;
mod code;
mod compile;
mod engine;
mod error;
mod instance;
mod layout;
mod linker;
mod memory;
pub mod os;
#[cfg(feature = "compiler")]
mod profile;
mod rodata;
mod store;
mod switch;
#[cfg(feature = "compiler")]
mod symbols;
mod trace;
mod trap;
mod types;
pub mod vmctx;

pub use call::{Func, TypedFunc, WasmParams, WasmResults};
pub use code::{Module, NativeExport, NativeModuleSpec};
#[cfg(feature = "compiler")]
pub use compile::{StageFiles, check, keep_stage, stage_image};
pub use engine::{CodeStore, Config, Engine, Profiler};
pub use error::{Error, OutOfMemory, Result};
pub use instance::{Export, Extern, Global, Instance, Memory, MemoryAccessError, Table};
pub use layout::{REQUEST, Request, beside};
pub use linker::{DirectImport, InstancePre, Linker};
pub use memory::{SharedMemory, WaitResult};
pub use os::{os_notify, os_wait_u32};
#[cfg(feature = "compiler")]
pub use profile::GuestProfiler;
pub use rodata::{Fixup, FixupTarget, MappedRodata, Rodata};
pub use store::{
    AsContext, AsContextMut, Caller, Store, StoreContext, StoreContextMut, UpdateDeadline,
};
pub use trace::{FrameInfo, WasmBacktrace};
pub use trap::{Trap, TrapTable};
pub use types::{
    CCaller, ExportType, ExternType, FuncType, GlobalType, ImportType, MemoryType,
    MemoryTypeBuilder, Mutability, Ref, TableType, V128, Val, ValType,
};
pub use vmctx::{VmCtx, VmCtxLayout};
