#![deny(unsafe_code)]
#![cfg_attr(not(feature = "compiler"), allow(dead_code, unused_imports))]
//! `hd_host`: hd's own engine and the default profile's host
//! (`docs/compiler/back-half.md` §11.4; `docs/compiler/engines-and-test-runner.md` §18; `crates/hd_host/DESIGN.md`
//! §17.5).
//!
//! A program runs in-process: its RC module is compiled by Cranelift, instantiated with the imports of `host/`, and driven by
//! `hd.init`, then `hd.poll` and `hd.wake` until it is done, as the Node
//! host (`host/core.ts`) drives it. Its standard output, error
//! and status are the Node host's: a panic stub's report and status 3, an
//! entry's own status (1 for `.Err`), and `internal error: ...` with
//! status 3 for any other trap. Two traps Node cannot report are panics
//! here, as the spec asks: a stack overflow is `stack-exhausted`
//! (`flow.panic.stack-exhausted`), a refused heap allocation is
//! `heap-exhausted`, and a wall deadline is `time-limit`.
//!
//! A REPL session (`NativeSession`, `session.rs`) runs its program the
//! same way, one input after another, replaying the inputs before the new
//! one from its journal.
//!
//! The host traits of the default profile that run here are `Console`,
//! `ConsoleInput`, `Clock`, `Args`, `Env`, `FsRead`, `FsWrite`, `Process`,
//! `Random`, `Sys`, `Http`, `Net`, their handle traits, the `hd:rt` runtime
//! imports and the `hd:prim` primitives. Each trait's provider is one
//! module with one `call` entry point (`console`, `sys`, `fs`, `process`,
//! `http`, `net`, `testing::provider`, and the fixtures' `profiles`), which
//! `host/call.rs` routes to; what they share (the reactor, the
//! threads for calls that block, the epoch ticker, native error categories) is `runtime/`.
//! A module that imports any other is refused at
//! load with a message naming it; `hd` runs those on Node. A package host
//! trait its contract describes is refused at instantiation instead, unless
//! a Rust embedder registered a native provider for it through `native`, by
//! the companion `hd build --engine native` writes (`host/package.rs`).

pub mod abi;
mod cache;
mod cancel;
mod checked_report;
#[cfg(feature = "compiler")]
mod code_cache;
#[cfg(feature = "compiler")]
mod code_store;
mod codec;
mod console;
mod engine;
mod fs;
mod host;
#[cfg(windows)]
mod http;
mod instance;
#[cfg(feature = "testing")]
pub mod internals;
mod limits;
pub mod native;
#[cfg(windows)]
mod net;
mod network;
#[allow(unsafe_code)]
mod precompiled;
mod process;
mod profiles;
mod request_clients;
mod run;
mod runtime;
#[cfg(feature = "compiler")]
mod sampling;
#[cfg(feature = "compiler")]
pub mod scenario;
#[cfg(unix)]
pub mod served;
#[cfg(windows)]
mod server;
#[cfg(feature = "compiler")]
mod session;
#[cfg(feature = "compiler")]
mod stage;
pub mod standalone;
mod steps;
mod sys;
#[cfg(feature = "compiler")]
mod test_engine;
#[cfg(feature = "compiler")]
pub mod testing;
mod time;
mod workers;

pub use cancel::HostInterrupt;
#[cfg(feature = "compiler")]
pub use code_cache::{
    CodeCache, CodeCacheStats, code_cache_stats, install_code_cache, owned as private_code,
};
#[cfg(feature = "compiler")]
pub use code_store::{LockFile, LooseStore};
pub use engine::{EngineConfig, Module, NativeEngine, profiler, thread_stack};
pub(crate) use engine::{engine_config, new_store};
pub use hd_engine::Loaded;
pub use host::{GuestMemory, HostIo, Wrapped};
pub use instance::NativeInstance;
pub use network::Network;
pub use profiles::RuntimeProfile;
pub(crate) use run::Shared;
#[cfg(feature = "compiler")]
pub use run::{Captured, run_captured, run_captured_with_profile, run_wasm};
pub use run::{RunOptions, run_native};
pub use runtime::pool::pool_started;
#[cfg(feature = "compiler")]
pub use sampling::Samples;
#[cfg(feature = "compiler")]
pub use session::{NativeSession, Ran, SessionInfo, Stopper};
#[cfg(feature = "compiler")]
pub use stage::{Resident, SendBindings, Stage};
#[cfg(feature = "compiler")]
pub use test_engine::{
    NamedProgram, NativeBodyRunner, PreparedTest, TestEngine, TestEnvironment, TestHostKind,
    TestModule,
};

#[cfg(feature = "compiler")]
pub use hd_engine::{StageFiles, keep_stage, stage_image};
#[cfg(feature = "compiler")]
pub use hd_engine::{beside as place_beside, check as check_module, os::page_size};
pub use precompiled::load as load_native;
#[cfg(feature = "compiler")]
pub use precompiled::{
    compatibility, kept_stage, precompile, precompile_key, precompile_program, precompile_reusing,
    precompile_stage, stage_key,
};
