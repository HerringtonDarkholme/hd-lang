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
/// the checker's walk of a type's origin slots does. The value was set when
/// walks recursed, from the browser build's engine stack: V8 overflowed
/// between 1,500 and 1,750 levels of an inferred type. A written type
/// reaches it through aliases (`type A1 = List[A0]`, ...); inference grows
/// one as `x1 := [x0]`, `x2 := [x1]`, ... does. Owner decision 2026-11-13.
pub const TYPE_DEPTH: u32 = 1_000;

/// Bytes one value of a type may take (`types.limit.value-size`):
/// wasm32's `isize::MAX`, the bound rustc's `TargetDataLayout::
/// obj_size_bound` sets on a 32-bit target. A type whose values would be
/// larger is `type-too-large` (`types.limit.value-size.error`), reported
/// where the backend first lays it out, as rustc's
/// `LayoutError::SizeOverflow` is. It is the target's address space, not
/// a chosen cap. Orchestrator decision 2026-11-17 (#2111).
pub const VALUE_SIZE: u32 = 0x7fff_ffff;

/// The work of one match's coverage and reachability checks
/// (`flow.match.limit`): each state of the usefulness work stack
/// (`selfhost/src/check`) costs one plus the matrix rows it holds, as
/// rustc's pattern complexity counts. Usefulness is exponential in the
/// worst case (a match over a tuple of `bool`s can encode a SAT
/// formula), and a match past this is `match-too-complex`, reported on
/// the match. The work also charges the body's fuel. Flat matches cost a
/// few rows per arm; the largest of std's 560 matches costs 239.
pub const MATCH_WORK: u32 = 1 << 22;

/// Bytes in one source file (`lex.limit.file-size`). The lexer
/// reports a larger file as `file-too-large` and lexes none of it, so
/// every offset, span and token index a stage keeps fits its `u32`, with
/// room to spare for the browser build's memory. The largest file in std
/// is far below it.
pub const FILE_SIZE: u32 = 16 << 20;

/// Value parameters a function, method, local function or closure
/// declares, and inputs a function type has (`fn.limit.parameters`), a
/// receiver and a vararg among them. `hd_iface` reports an item's 33rd
/// parameter and a function type's 33rd input, and the checker a local
/// function's or a closure's 33rd parameter, as `too-many-parameters`
/// (`fn.limit.parameters.error`). A local function's default lends the
/// earlier parameters it views in one word of bits
/// (`pkg.tir.body.Body.call_lends`): the last parameter's default lends
/// at most the 31 before it. Owner decision 2026-12-13 (#3074).
///
/// A parameter past the limit is left out of its declaration or type, so
/// a body's own parameters are at most these and two the compiler adds,
/// a call-site record (`fn.caller.site-argument`) and a closure copy's
/// callee (`pkg.inline`). Ownership and inlining keep a parameter's
/// facts in one `u64` bit mask indexed by its position, which this bound
/// fits with no check of its own.
pub const FN_PARAMS: u32 = 32;
const _: () = assert!(FN_PARAMS + 2 <= u64::BITS);
