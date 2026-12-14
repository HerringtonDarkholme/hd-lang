//! The compiler's limits on input-shaped work (`crates/hd_tir/DESIGN.md`
//! §4.15): each counts language-level units and reports its diagnostic
//! past its value, so a program passes or fails the same way on every
//! run. A walk bounded by one of these stops at it only on input the
//! checker has already rejected.

/// Type constructors on the longest path from a type down to a leaf
/// (`hd_types::Types::depth`, kept in each type's meta word). A body
/// value or a written type that nests deeper is `type-too-large`
/// (`types.limit.type-size.error`). A walk over a type's structure stops
/// at this depth, which bounds its work, not its native stack: the limit
/// never licenses native recursion (AGENTS.md "Performant"), so a walk
/// keeps its own stack and takes no native frame per level, as
/// `hd_check::dep_results::Layout::walk` does. The value was set when
/// walks recursed, from the browser build's engine stack: V8 overflowed
/// between 1,500 and 1,750 levels of an inferred type. A written type
/// reaches it through aliases (`type A1 = List[A0]`, ...); inference grows
/// one as `x1 := [x0]`, `x2 := [x1]`, ... does. Owner decision 2026-11-13.
pub const TYPE_DEPTH: u32 = 1_000;

/// Origin slots one type holds (`types.limit.references`): each local
/// reference, function type and suspension in it, outside function
/// types, a part counted at each of its uses
/// (`hd_check::dep_results::SlotCounts`). The dependent-result checks
/// give each slot its own origin set (`ref.dep.position`), so a type's
/// layout is as long as its count, and a type that doubles a tuple of
/// references at each level (`x1 := (x0, x0)`, ...) doubles it: 20
/// levels laid out a million slots and did not check in a minute. A
/// slot is a position the language keeps apart, so no shared encoding
/// is cheaper (#1887). A body value or a written type past it is
/// `type-too-large` (`types.limit.references.error`). rustc's
/// `type_length_limit` bounds a type's expanded length the same way.
/// Owner decision 2026-11-14.
pub const REFERENCES: u32 = 1_024;

/// Bytes one value of a type may take (`types.limit.value-size`):
/// wasm32's `isize::MAX`, the bound rustc's `TargetDataLayout::
/// obj_size_bound` sets on a 32-bit target. A type whose values would be
/// larger is `type-too-large` (`types.limit.value-size.error`), reported
/// where the backend first lays it out, as rustc's
/// `LayoutError::SizeOverflow` is. It is the target's address space, not
/// a chosen cap. Orchestrator decision 2026-11-17 (#2111).
pub const VALUE_SIZE: u32 = 0x7fff_ffff;

/// Associated-type bindings one normalization follows, one after another
/// (`trait.assoc.projection.depth`): normalizing `T::Out` through `impl
/// Walk for A: type Out = U::Out` takes one, and a chain that needs more
/// than this many is `trait-resolution-depth`, as a bound proof past its
/// depth is (`trait.bound.depth.limit`). The checker's normalizers and
/// `hd_types::solver::normalize_concrete` stop at it; rustc's
/// `recursion_limit` (E0275) plays the same part.
pub const PROJECTION_DEPTH: u32 = 64;

/// The work of one match's coverage and reachability checks
/// (`flow.match.limit`): each state of the usefulness work stack
/// (`hd_check` `Ck::useful`) costs one plus the matrix rows it holds, as
/// rustc's pattern complexity counts. Usefulness is exponential in the
/// worst case (a match over a tuple of `bool`s can encode a SAT
/// formula), and a match past this is `match-too-complex`, reported on
/// the match. The work also charges the body's fuel. Flat matches cost a
/// few rows per arm; the largest of std's 560 matches costs 239.
pub const MATCH_WORK: u32 = 1 << 22;

/// Bytes in one source file (`lex.limit.file-size`). `hd_syntax::lex`
/// reports a larger file as `file-too-large` and lexes none of it, so
/// every offset, span and token index a stage keeps fits its `u32`, with
/// room to spare for the browser build's memory. The largest file in std
/// is far below it.
pub const FILE_SIZE: u32 = 16 << 20;

/// Bytes in one const string value (`types.limit.const-string`): a
/// string literal or a string `+` in a const generic argument, or in a
/// named constant it reads. A named constant is read wherever it is
/// used, so `A1 := A0 + A0`, `A2 := A1 + A1`, ... doubles the value per
/// line, and 26 lines made a 512 MiB string. Const evaluation
/// (`hd_resolve::const_eval`) checks the length before it builds a
/// concatenation and reports a longer value as `const-evaluation-failed`
/// (`types.limit.const-string.error`), so no const string it builds is
/// longer than this. Owner decision 2026-12-04 (#2681).
pub const CONST_STRING: usize = 64 << 10;

/// Generic parameters one declaration has in scope
/// (`types.limit.generic-params`): its own list's and those it takes
/// from around it, a local item's enclosing lists and a trait's `Self`
/// among them. Lifetime parameters are counted apart from type, const
/// and row parameters, and each count has this limit. `hd_resolve`
/// reports the first parameter past it as `too-many-generic-parameters`.
/// A parameter past the limit is left out of the declaration (a type,
/// const or row parameter's name binds the poison type), so every
/// parameter number, a `u16` from `hd_resolve` on, stays far below
/// `u16::MAX`: without the limit the 65,535th lifetime and every later
/// one silently shared a number, and a trait's 65,535th type parameter
/// overflowed its index. Each use of a parameter looks it up by name
/// among those in scope, so the limit also bounds that work. C++ asks an
/// implementation for at least 1,024 template parameters (\[implimits\]).
pub const GENERIC_PARAMS: u32 = 1_024;

/// Value parameters a function, method, local function or closure
/// declares, and inputs a function type has (`fn.limit.parameters`), a
/// receiver and a vararg among them. `hd_resolve` reports an item's 33rd
/// parameter and a function type's 33rd input, and `hd_check` a local
/// function's or a closure's 33rd parameter, as `too-many-parameters`
/// (`fn.limit.parameters.error`). A local function's default lends the
/// earlier parameters it views in one word of bits
/// (`hd_tir::ir::Body::call_lends`): the last parameter's default lends
/// at most the 31 before it. Owner decision 2026-12-13 (#3074).
///
/// A parameter past the limit is left out of its declaration or type, so
/// a body's own parameters are at most these and two the compiler adds,
/// a call-site record (`fn.caller.site-argument`) and a closure copy's
/// callee (`hd_tir::inline`). Ownership and inlining keep a parameter's
/// facts in one `u64` bit mask indexed by its position, which this bound
/// fits with no check of its own.
pub const FN_PARAMS: u32 = 32;
const _: () = assert!(FN_PARAMS + 2 <= u64::BITS);

/// Lanes a `std.simd` vector may have (`types.simd.lane-count`): `N` of
/// `Simd[T, N]` and `Mask[T, N]` is a power of two from 1 to this, the
/// same on every target. The cap is Rust's `SupportedLaneCount`: a
/// shuffle index fits a `u8`, a mask's bits a `u64`, and a vector's code
/// grows with a small bound. Owner decision 2026-11-30 (the SIMD record's question 1,
/// git history at d07db5771).
pub const SIMD_LANES: u64 = 64;

/// Whether `n` is a lane count [`SIMD_LANES`] allows.
#[must_use]
pub const fn simd_lanes(n: u64) -> bool {
    n.is_power_of_two() && n <= SIMD_LANES
}

/// The `simd-lane-count` message for `n` lanes of `ty`
/// (`types.simd.lane-count`).
#[must_use]
pub fn simd_lane_count_message(ty: &str, n: u64) -> String {
    format!("`{ty}` has {n} lanes, but a lane count is 1, 2, 4, 8, 16, 32 or 64")
}

#[cfg(test)]
mod tests {
    #[test]
    fn lane_counts_are_the_powers_of_two_to_64() {
        let allowed: Vec<u64> = (0..=5000).filter(|&n| super::simd_lanes(n)).collect();
        assert_eq!(allowed, [1, 2, 4, 8, 16, 32, 64]);
        for bad in [0, 3, 24, 128, 4096, u64::MAX] {
            assert!(!super::simd_lanes(bad), "{bad}");
        }
    }
}
