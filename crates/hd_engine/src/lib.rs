//! hd's own engine on the systems that `build.rs` names: QBE makes machine code of a
//! program that hd linked for it (`compile`), and this runs it for the host
//! (`crates/hd_host`). The program's memory is the system's, and its addresses are the
//! process's own. A program for Wasm runs on Node.
//!
//! - `vmctx.rs` says where code finds what is not in that memory.
//! - `arch` has what differs by processor, and `os` what differs by system:
//!   mappings, waits and traps.
//! - `switch.rs` is the way in and out of code, and `call.rs` the calls both
//!   ways.
//! - `code.rs` is a compiled module and its image on disk, `store.rs`,
//!   `instance.rs` and `linker.rs` what runs.

#![cfg_attr(not(feature = "compiler"), allow(dead_code))]
#![allow(
    clippy::cast_possible_truncation,
    reason = "an address has 64 bits here, and a value's type is its low bits"
)]
#![allow(
    clippy::cast_ptr_alignment,
    reason = "a word of an image or a context is where it is aligned"
)]

mod arch;
mod call;
mod code;
mod compile;
mod engine;
mod error;
mod instance;
mod linker;
pub mod os;
mod rodata;
mod rows;
mod store;
mod switch;
mod trace;
mod trap;
mod types;
pub mod vmctx;

pub use call::{Func, TypedFunc, WasmParams, WasmResults};
pub use code::{Module, NativeExport, NativeModuleSpec};
#[cfg(feature = "compiler")]
pub use compile::{StageFiles, keep_stage};
pub use engine::{Config, Engine, Loaded, Profiler};
pub use error::{Error, OtherEngine, OutOfMemory, Result};
pub use instance::{Export, Extern, Global, Instance, Table};
pub use linker::{HostFn, InstancePre, Linker};
pub use os::{os_notify, os_wait_u32};
pub use rodata::{Fixup, FixupTarget, MappedRodata, Rodata};
pub use store::{
    AsContext, AsContextMut, Caller, Store, StoreContext, StoreContextMut, UpdateDeadline,
};
pub use trace::{FrameInfo, WasmBacktrace};
pub use trap::Trap;
pub use types::{
    CCaller, ExportType, ExternType, FuncType, GlobalType, ImportType, Mutability, Ref, TableType,
    V128, Val, ValType,
};
pub use vmctx::{VmCtx, VmCtxLayout, beside};
