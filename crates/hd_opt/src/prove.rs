//! The questions the release proofs (`selfhost/src/opt/prove`) ask of the
//! driver ([`Cx`]).

use hd_tir::ir::{Body, Callee};
use hd_tir::replay::Names;
use hd_types::Ty;

/// The type and call facts the proofs read, which the backend's layout
/// decides: the driver answers them from `hd_layout` and the call record.
pub trait Cx {
    /// The run's tables, by which a recording names its ids
    /// (`hd_tir::replay`); `None` records nothing.
    fn names(&self) -> Option<Names<'_>> {
        None
    }
    /// The build's Wasm target: the width of `usize`, which bounds what a
    /// proof may assume of one (`types.usize.behavior`).
    fn target(&self) -> hd_base::WasmTarget;
    /// Whether the ownership passes track a value of `t`.
    fn tracked(&self, t: Ty) -> bool;
    /// Whether releasing a value can run a finalizer or release storage.
    /// A record holding only local references can be tracked but uncounted.
    fn release_effect(&self, t: Ty) -> bool {
        self.tracked(t)
    }
    /// The name of a hidden local holding a load hoisted out of a loop.
    fn load_name(&self) -> hd_base::Symbol;
    /// Whether `t` is a tuple.
    fn tuple(&self, t: Ty) -> bool;
    /// The type reference type `t` refers to, and whether it is fat.
    fn ref_target(&self, t: Ty) -> Option<(Ty, bool)>;
    /// The type of struct, tuple or newtype field `k` of `t`; `None`
    /// proves nothing behind a field.
    fn field(&self, _t: Ty, _k: u32) -> Option<Ty> {
        None
    }
    /// The intrinsic `callee` names, if it names one.
    fn intrinsic(&self, callee: &Callee) -> Option<String>;
    /// Whether `t` is a shared local reference, `&T`. This describes
    /// the borrow kind, not immutability against aliases outside parameters.
    fn shared_ref(&self, _t: Ty) -> bool {
        false
    }
    /// Whether `t` is a mutable local reference, `&mut T`, rather than
    /// a counted pointer. Distinct borrowed parameters are disjoint.
    fn mutable_ref(&self, _t: Ty) -> bool {
        false
    }
    /// Whether a call of `callee` may write memory its caller reaches
    /// (`hd_tir::own::Summary::writes`).
    fn call_writes(&self, callee: &Callee) -> bool;
    /// The lane count of `std.simd` vector or mask type `t`; `None`
    /// proves nothing of its accesses.
    fn vector_lanes(&self, _t: Ty) -> Option<u32> {
        None
    }
    /// Whether the place `word` of `b` names a `Buffer`'s room pointer, its
    /// `ptr` or that pointer's `address` (`hd_tir::own::OwnCx::room_pointer`).
    fn room_pointer(&self, _b: &Body, _word: u32) -> bool {
        false
    }
    /// Whether `b`'s integer `+`, `-`, `*` and unary `-` panic on overflow
    /// (`types.arith.checked`) rather than wrap: a debug or test build,
    /// outside the runtime modules, whose arithmetic always wraps.
    /// A value after such an operation is then its exact result.
    fn checked_arithmetic(&self, _b: &Body) -> bool {
        false
    }
    /// The largest value field `k` of a value of type `t` can hold, where a
    /// library invariant bounds it below its type's range; `None` for any
    /// other field. A `List[T]`'s `len` is at most its capacity, whose
    /// room of `size_of[T]()` bytes each fits the heap (`std.rt.memory`'s
    /// `room`), as Rust's `RawVec` keeps a capacity of at most `isize::MAX`
    /// bytes.
    fn field_max(&self, _t: Ty, _k: u32) -> Option<u64> {
        None
    }
}
