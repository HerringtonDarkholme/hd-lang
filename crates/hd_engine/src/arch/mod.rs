//! CPU-specific runtime and linking primitives: stack switching, relocations,
//! unwinding, CPU feature checks, instruction-cache flushing, and QBE target
//! selection. Every other module in `hd_engine` is CPU-neutral.

#[cfg(target_arch = "x86_64")]
mod x86_64;
#[cfg(target_arch = "x86_64")]
pub use x86_64::*;

#[cfg(target_arch = "aarch64")]
mod aarch64;
#[cfg(target_arch = "aarch64")]
pub use aarch64::*;
