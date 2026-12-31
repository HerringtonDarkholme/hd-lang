//! `hd_driver::wasm`: what the compiler knows in Rust of the linear-memory backend
//! (`docs/compiler/wasm.md` §23), the sole code generator. The backend is
//! written in hd: the emitter (`selfhost/src/emit`), the optimizer of its code
//! (`selfhost/src/wasm_opt`) and the linker (`selfhost/src/link`), whose one
//! job makes a program's module (`crate::link`). Here are the module's
//! limits, the engine's features, what a REPL session keeps, and what tools
//! read of a module.

mod origins;
pub mod views;

use std::collections::BTreeSet;

use hd_base::Hash128;

pub use origins::{FunctionOrigins, InstructionOrigin, StaticData, read_origins};

/// What instruction selection may use beside what every engine runs, which is
/// the default, independently of optimizer tuning.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WasmFeatures {
    /// Only hd's own engine runs the module: it has the wide arithmetic
    /// proposal, and takes functions in hd's low-level IR (`pkg.emit.direct`),
    /// which no other engine reads.
    pub native: bool,
}

impl WasmFeatures {
    /// Those of a module for one engine.
    #[must_use]
    pub const fn for_target(target: hd_base::EngineTarget) -> Self {
        Self {
            native: matches!(target, hd_base::EngineTarget::Native),
        }
    }

    /// The complete feature set for artifact and unit keys.
    #[must_use]
    pub fn bits(self) -> u8 {
        let Self { native } = self;
        u8::from(native)
    }
}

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
