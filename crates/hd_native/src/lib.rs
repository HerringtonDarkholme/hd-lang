//! hd's front stage as machine code, in the `hd` that users get
//! (`hd_command`'s feature `dist`). `codegen/translate.rs` writes the stage's
//! Wasm module as Rust, and `rustc` compiles it with the rest of `hd`, so it
//! runs faster than Cranelift's code for the module and no user's machine
//! compiles it.
//!
//! An [`Instance`] is one run of the stage's `main`, as
//! `hd_run_wasmtime::Resident` is on Wasmtime: it has its own memory, and its
//! own stack on the thread that has the job. The same fiber as Wasmtime's
//! switches to it.
//!
//! Prior art: Zig's bootstrap and Firefox's `RLBox` run wasm2c's output. As
//! they do, it reserves the addresses that a 32-bit address and its offset
//! reach, so a load needs no bounds check.

// Its build script gives this one's the module.
use hd_stages as _;
use hd_syntax::columns::Column;
#[cfg(not(native))]
use wasmtime_internal_fiber as _;

#[cfg(native)]
#[allow(unsafe_code)]
mod fault;
#[cfg(native)]
mod instance;
#[cfg(native)]
pub use instance::Instance;

/// What the driver answers a stage's calls with. Each runs on the thread
/// that resumed the instance, on the instance's stack.
pub trait Host: Send {
    /// The length of the answer to `request`, or none for the next job while
    /// there is none, where the instance waits.
    ///
    /// # Errors
    /// Why the request has no answer, which stops the instance.
    fn ask(&mut self, request: &[u8]) -> Result<Option<usize>, String>;

    /// Fills `into`, as long as the last answer, with it.
    ///
    /// # Errors
    /// Why there is none, which stops the instance.
    fn answer(&mut self, into: &mut [u8]) -> Result<(), String>;

    /// Takes column `tag` of the running job.
    ///
    /// # Errors
    /// Why the column cannot be taken, which stops the instance.
    fn give(&mut self, tag: u32, column: Column<'_>) -> Result<(), String>;
}

/// Whether this build holds the stage: only one that optimizes this crate does
/// (`codegen/main.rs`).
pub const BUILT: bool = cfg!(native);

/// The instance of a build without the stage: there is none.
#[cfg(not(native))]
pub enum Instance {}

#[cfg(not(native))]
impl Instance {
    /// # Errors
    /// Always: this build has no stage.
    pub fn new(_: Box<dyn Host>) -> Result<Instance, String> {
        Err("this build of hd has no front stage of its own".to_owned())
    }

    /// # Errors
    /// Never called.
    pub fn resume(&mut self) -> Result<bool, String> {
        match *self {}
    }
}
