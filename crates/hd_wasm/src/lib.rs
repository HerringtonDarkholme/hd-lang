#![forbid(unsafe_code)]
//! `hd_wasm`: what the compiler knows in Rust of the linear-memory backend
//! (`crates/hd_wasm/DESIGN.md` §23), the sole code generator. The backend is
//! written in hd: the emitter (`selfhost/src/emit`), the optimizer of its code
//! (`selfhost/src/wasm_opt`) and the linker (`selfhost/src/link`), whose one
//! job makes a program's module (`hd_driver::link`). Here are the module's
//! limits, the engine's features, what a REPL session keeps, and what tools
//! read of a module.

#[cfg(feature = "checked-report")]
mod count_audit;
mod origins;
pub mod views;
pub mod work;

use std::collections::BTreeSet;

use hd_base::Hash128;

#[cfg(feature = "checked-report")]
pub use count_audit::resolve as resolve_count_audit;
pub use origins::{FunctionOrigins, InstructionOrigin, StaticData, read_origins};

/// WebAssembly extensions available to instruction selection. Raw Wasm
/// defaults to the baseline, independently of optimizer tuning.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WasmFeatures {
    /// The target implements the wide arithmetic proposal.
    pub wide_arithmetic: bool,
}

impl WasmFeatures {
    /// Extensions guaranteed by a fixed engine.
    #[must_use]
    pub const fn for_target(target: hd_base::EngineTarget) -> Self {
        Self {
            wide_arithmetic: matches!(target, hd_base::EngineTarget::Wasmtime),
        }
    }

    /// The complete feature set for artifact and unit keys.
    #[must_use]
    pub fn bits(self) -> u8 {
        let Self { wide_arithmetic } = self;
        u8::from(wide_arithmetic)
    }
}

/// The most bytes `std.rt.memory`'s `room` gives one room, its
/// `ROOM_BYTES`: the block's pages, with the 128 KiB the allocator keeps,
/// fit a 4 GiB heap. A test in `hd_driver` compares the two.
pub const ROOM_BYTES: u64 = 0xfffe_0000;

/// The most pages a shared heap declares (`rt:heap_init`). The owner table
/// of std's allocator has an entry for each (`shared_pages` in
/// `std.rt.alloc`); a test in `hd_driver` compares the two.
#[must_use]
pub const fn shared_heap_pages(target: hd_base::WasmTarget) -> u64 {
    match target {
        hd_base::WasmTarget::Wasm32 => 1 << 16,
        hd_base::WasmTarget::Wasm64 => 1 << 18,
    }
}

/// What the modules of a REPL session define, for a later one to import.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    /// The linker's own form of it (`pkg.link.session.Session`), which only a
    /// later link reads; empty before the first module.
    form: Vec<u8>,
    /// The initializers that they ran.
    ran: BTreeSet<Hash128>,
}

impl Session {
    /// The session `self` with one module more, after which the linker's form
    /// is `form`, and which ran `inits`.
    #[must_use]
    pub fn with(&self, form: Vec<u8>, inits: &[Hash128]) -> Self {
        let ran = self.ran().chain(inits.iter().copied()).collect();
        Session { form, ran }
    }

    /// The linker's form of it.
    #[must_use]
    pub fn form(&self) -> &[u8] {
        &self.form
    }

    /// The initializers that its modules ran, which no later one runs again.
    pub fn ran(&self) -> impl Iterator<Item = Hash128> + '_ {
        self.ran.iter().copied()
    }
}

/// Keep layout and instantiation attribution separate. Resolve positions
/// only on failure, preserving any finer location the inner stage supplied.
pub fn locate_instance_layout_error(
    mut error: hd_base::NotImplemented,
    origin: impl FnOnce() -> Option<hd_base::Span>,
    layout: impl FnOnce() -> Option<hd_base::Span>,
) -> hd_base::NotImplemented {
    if error.limit.is_none() || error.span.is_some() {
        return error;
    }
    let origin = origin();
    let layout = layout();
    if let Some(span) = origin.or(layout) {
        if layout != Some(span) {
            error.layout_span = layout;
        }
        return error.at(span);
    }
    error
}
