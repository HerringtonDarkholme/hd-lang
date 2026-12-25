//! One lowering path for bulk copies and fills, including generated runtime
//! code. Constants up to 31 bytes use scalar operations, exact widths up to
//! 16 and the helper's `[16, 32)` class above; dynamic sizes share a helper
//! per memory pair (Wasm memory indices are instruction immediates).

use crate::module::Ins;
use crate::op::Op as I;

#[must_use]
pub fn copy(src_mem: u32, dst_mem: u32) -> Ins {
    Ins::Op(I::MemoryCopy { src_mem, dst_mem })
}

#[must_use]
pub fn fill(memory: u32) -> Ins {
    Ins::Op(I::MemoryFill(memory))
}
