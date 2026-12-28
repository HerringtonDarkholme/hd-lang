pub mod compile;
mod error;
pub mod layout;
mod trap;
mod types;
pub use error::*;
pub use trap::*;
pub use types::*;
#[derive(Debug)] pub struct WasmBacktrace;
impl std::fmt::Display for WasmBacktrace { fn fmt(&self, _f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{Ok(())} }
impl std::error::Error for WasmBacktrace {}
pub struct Engine;
#[derive(Clone,Copy,Debug)] pub struct Func;
