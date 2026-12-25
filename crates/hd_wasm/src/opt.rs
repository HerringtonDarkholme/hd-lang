//! A function's local cleanup before encoding (`crates/hd_wasm/DESIGN.md`
//! §23.22): emission gives every TIR value a fresh local, so most values
//! pass through a `local.set` and a `local.get` that follow each other.
//! Each rule below keeps what every path through the function computes:
//!
//! 1. `local.set t; local.get t`, where that get is `t`'s only read, is the
//!    value left on the stack;
//! 2. another `local.set t; local.get t` is `local.tee t`;
//! 3. a `local.set t` of a local no instruction reads is a `drop`, and a
//!    constant or `local.get` it drops goes too;
//! 4. a copy `P; local.set t`, where `P` pushes a local, a global or a
//!    constant and that set is `t`'s only write, moves to `t`'s only read
//!    when the read follows in the same straight-line run of
//!    instructions and nothing between writes what `P` reads;
//!    constant bulk widths may also enter empty blocks on that run;
//! 5. `if A else br N end`, with `N` past the `if` and no branch in `A`
//!    to the `if` itself, is `i32.eqz; br_if N-1; A`, and `if br N else A
//!    end` is `br_if N-1; A`, `A` empty when there is no `else`: the shape
//!    of a `while` loop's test. The first form stays an `if` where `A`
//!    reaches its end and `N` is a block inside the innermost loop around
//!    it whose code goes on to that loop's backedge: the arms meet before
//!    it, and the `if` keeps `A` the arm Cranelift lays out next to where
//!    they meet ([`branch_shapes`], #3040);
//! 6. `if A; local.set x else B; local.set x end; local.get x`, where
//!    those are `x`'s only writes and that get its only read and neither
//!    arm branches to the `if` itself, is `if (result T) A else B end`;
//! 7. constants fold: a nonzero constant's zero check goes, two constants
//!    joined by `+`, `-` or `*` are one constant, adding 0 on either side
//!    goes, `+ a ± b` is one addition, `x == 0` is `i32.eqz`, a test or a
//!    zero check of `x != 0`, `x >u 0` or `!!x` is one of `x`, a
//!    multiplication, quotient or remainder by
//!    a power of two is a shift or a mask, a constant added to a load's
//!    address is its offset (a store's is rule 8's), an `if (result
//!    i32)` whose arms are the constants 1 and 0 is its test as a `bool`
//!    (an integer comparison inverted where the arms are 0 and 1), and a
//!    `bool`'s `!= 0` is the `bool`;
//! 8. `i32.const c; i32.add; R; store`, where `R` is a straight-line run
//!    that pushes one value over what it found, is `R` and the store at
//!    `c` more offset; through a later `R; i32.add` (`x + c + y` is
//!    `x + y + c`) the constant reaches a store or a load of the sum;
//! 9. `X; local.set a; P; local.get a`, where those are `a`'s only write
//!    and read, `X` is a straight-line run that pushes one value and `P`
//!    pushes a local, a global or a constant that `X` cannot change, is
//!    `P; X`;
//! 10. a local no instruction names is not declared, and the others are
//!     numbered again in order;
//! 11. a release of zero, a redundant store of zero and an `if` with no
//!     `else` on a local of zero go when forward local facts prove them
//!     zero on every path, including loop backedges;
//! 12. a `local.set` or `local.tee` of a local that no path reads before
//!     its next write goes, a set's value dropped: the zero a move leaves
//!     in a local stays only where some release still reads it;
//! 13. in `local.set t; R; local.get t`, with that get the first access
//!     of `t` after the set and `R` a straight-line run (panic guards
//!     included), a pure push before the set moves to the get when `t`
//!     is dead after it; else, when `R` leaves the stack as it found it,
//!     the get goes, the value staying under `R`, and the set goes too,
//!     or becomes a tee when `t` is read again;
//! 14. once the rules are done ([`coalesce`]), locals of one type whose
//!     values are never live at once share one local, and a copy between
//!     two locals that share one goes;
//! 15. a `drop` takes back the instruction that pushed its value when
//!     that instruction has no other effect: a push without operands goes
//!     with it, a load or another operation that cannot trap becomes the
//!     drop of its operands, and `local.tee t; drop` is `local.set t`. A
//!     load cannot trap here: emitted code loads only from a place it
//!     holds or an index it checked ([`facts::ACCESSES_IN_BOUNDS`]; what
//!     an instruction does is one table, [`facts`]). An `if` with nothing
//!     in it drops its test. The instruction may also stand earlier in the
//!     `drop`'s straight-line run, under values sets took off since, as a
//!     struct read's unread leaves do ([`buried`], #2928);
//! 16. a count whose every operand is a constant, pushed directly, held
//!     in a local that only constants are written to, or received by a
//!     closed-world function at only constant call sites, goes
//!     ([`static_values`], [`static_counts`]): a constant address is null
//!     or static data;
//! 17. `local.set r_k; ...; local.set r_1; br L`, where `L` is a block
//!     whose `end` only `local.get r_1; ...; local.get r_k` follows to the
//!     function's end, is `return`: the values the exit would read back
//!     are on the stack already ([`exits`]);
//! 18. a `br 0` straight before the `end` or `else` of a block or an `if`
//!     goes when the stack holds exactly the label's values there, or no
//!     more of them in unreachable code: it jumps where falling through
//!     goes.
//!     An `else` straight before the `end` of a void `if` goes, and a void
//!     block that loses its last branch this way goes too ([`blocks`]);
//! 19. a short-circuit value `if (result i32) X else i32.const K end`
//!     (`&&` for K = 0, `||` for K = 1) whose result only feeds a
//!     `br_if`, an `if`, or either after an `i32.eqz` is a chain of
//!     branches: no join of the two arms, and no test of the joined value
//!     ([`chains`]);
//! 20. a local whose only write is the frame base plus a constant, and
//!     whose every read that write dominates, is read as that sum, so the
//!     constant reaches a load's or a store's offset ([`frame`]);
//! 21. a mask `x & m` that keeps every bit a narrow store writes goes when
//!     it feeds the store, or a local only narrow stores read. A wrapping
//!     update used only by a narrow store and an equality test can test
//!     the original load against an adjusted constant ([`narrow`]);
//! 22. in an innermost loop, a local `b` the loop never writes and reads
//!     only as an operand of the address of accesses at offsets `k >= c >
//!     0` is `b + c`, computed once before the loop, and each offset is
//!     `k - c`: an `AArch64` memory operand takes an index register or an
//!     offset, not both, so the offset costs an extended add on the path
//!     from the index to the access ([`bases`]);
//! 23. an innermost loop that only steps an index over bytes until one is
//!     in a constant set or equals an invariant byte skips ahead 16 bytes
//!     at a time in SIMD128 before its backedge ([`byte_search`]);
//! 24. `T; if A else B end; R; block*; local.get x; i32.eqz*; br_if`
//!     (or `br_table`), where each arm leaves `x` a constant (or, for an
//!     `if (result i32)` that `R` sets into `x`, its value), `x` changes
//!     nowhere else and `R` is a straight-line run of at most
//!     [`threads::SHARED`] instructions, is `block*; T; if A R [br] else
//!     B R [br] end`: each arm branches where its constant sent the
//!     test, which goes, as an optional's tag that a map probe sets and
//!     a `match` tests ([`threads`]);
//! 25. a retain and a later release of one value in one block, with no
//!     call, count, load, store, trap or branch between, are two drops:
//!     the release never frees (`count_pairs`);
//! 26. a frame on the local stack whose base every use reads in one
//!     region that some path skips is reserved at that region's start and
//!     given back at its end, out of every loop, when no frame address
//!     outlives it ([`shrink_wrap`]);
//! 27. an invariant load that dominates the only backedge of an
//!     innermost read-only loop runs on the first trip. Later trips
//!     reuse its value without speculating past exits ([`peel`]).
//!
//! Across functions, [`constants`] reads a top-level binding that only
//! its init writes, with a constant, as that constant.

mod structure;
pub(crate) use structure::Structure;

pub(crate) mod constant;
pub(crate) mod facts;
pub(crate) mod live_set;

/// Propagate literal local values after instruction scheduling exposes
/// them, and fold loads from immutable static data, `words`
/// ([`constant::StaticWords`]); with `double`, write a float times 2.0
/// as an add.
pub fn fold_local_constants(
    f: &mut crate::module::Func,
    words: &constant::StaticWords<'_>,
    double: bool,
) -> bool {
    constant::run(f, words, double)
}

use hd_base::SliceSort as _;
use live_set::{Set, Sets};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use crate::op::Op as I;

use crate::module::{Func, Ins};
use crate::origins::Remap;

/// Local zero facts at structured control-flow edges. Branches meet by
/// intersection; loop backedges participate in the same fixed point.
pub enum ZeroEdges {
    Next,
    Exit,
    Jump(usize),
    Either(usize, usize),
    Table(Vec<usize>),
}

impl ZeroEdges {
    fn each(&self, next: usize, mut visit: impl FnMut(usize)) {
        match self {
            Self::Next => visit(next),
            Self::Exit => {}
            Self::Jump(to) => visit(*to),
            Self::Either(a, b) => {
                visit(*a);
                visit(*b);
            }
            Self::Table(targets) => targets.iter().copied().for_each(visit),
        }
    }
}

/// The CFG of the closed set of control instructions the backend emits.
/// Its compact IR has no exception, reference-branch or tail-call opcodes.
#[must_use]
pub fn zero_edges(body: &[Ins], label_lists: &[Vec<u32>]) -> Option<Vec<ZeroEdges>> {
    indexed_edges(body, &Structure::scan(body, Some(label_lists), &mut || {}))
}

fn indexed_edges(body: &[Ins], s: &Structure) -> Option<Vec<ZeroEdges>> {
    if !s.valid {
        return None;
    }
    let target = |name: u32| {
        let open = name as usize;
        if name == structure::FUNC {
            body.len()
        } else if matches!(body[open], Ins::Op(I::Loop(_))) {
            open + 1
        } else {
            s.end[open] + 1
        }
    };
    let mut edges = Vec::with_capacity(body.len());
    for (at, ins) in body.iter().enumerate() {
        let edge = match ins {
            Ins::Op(I::If(_)) => ZeroEdges::Either(at + 1, s.close(at) + 1),
            Ins::Op(I::Else) => ZeroEdges::Jump(s.end[at] + 1),
            Ins::Op(I::Br(_)) => ZeroEdges::Jump(target(s.of[at])),
            Ins::Op(I::BrIf(_)) => ZeroEdges::Either(at + 1, target(s.of[at])),
            Ins::Op(I::BrTable(..)) => {
                let (list, d) = &s.tables[s.of[at] as usize];
                ZeroEdges::Table(list.iter().chain([d]).map(|&o| target(o)).collect())
            }
            Ins::Op(I::Return | I::Unreachable) => ZeroEdges::Exit,
            _ => ZeroEdges::Next,
        };
        edges.push(edge);
    }
    Some(edges)
}

/// The words of a dense row of `locals` bits, when `rows` of them (a
/// pass's rows per block and per loop) take at most four words per
/// instruction of a body of `len`: storage and a pass's work linear in
/// the body, where persistent sets pay `log2 n` nodes per access. Above
/// it the persistent sets keep a huge body from holding `n²` facts.
fn row_words(rows: usize, locals: usize, len: usize) -> Option<usize> {
    let words = locals.div_ceil(64);
    (rows.checked_mul(words)? <= 4 * len).then_some(words)
}

/// A body's basic blocks and their edges ([`zero_edges`],
/// [`basic_blocks`]), made once per sweep of [`locals`] for Zero and
/// Live while neither rule has edited the body.
pub struct Cfg {
    edges: Vec<ZeroEdges>,
    point_at: Vec<usize>,
    starts: Vec<usize>,
    /// Every edge leads to a later block ([`forward_only`]).
    forward: bool,
}

impl Cfg {
    /// `f`'s blocks, from `cfg` or made there; `None` when its labels
    /// do not nest.
    fn of<'a>(f: &Func, cfg: &'a mut Option<Self>) -> Option<&'a Self> {
        if cfg.is_none() {
            let edges = zero_edges(&f.body, &f.labels)?;
            let (point_at, starts) = basic_blocks(&edges, f.body.len());
            let forward = forward_only(&edges, &point_at, &starts, f.body.len());
            *cfg = Some(Self {
                edges,
                point_at,
                starts,
                forward,
            });
        }
        cfg.as_ref()
    }
}

/// Whether every edge of a body's basic blocks leads to a later block, so
/// that blocks in order see each predecessor first.
fn forward_only(edges: &[ZeroEdges], point_at: &[usize], starts: &[usize], len: usize) -> bool {
    let mut forward = true;
    for p in 0..starts.len() {
        let end = starts.get(p + 1).copied().unwrap_or(len);
        edges[end - 1].each(end, |to| {
            if point_at.get(to).is_some_and(|&next| next <= p) {
                forward = false;
            }
        });
    }
    forward
}

/// The basic blocks of a body whose control edges are `edges`: each
/// instruction's block, and each block's first instruction. A
/// terminator ends its block and every branch target starts one.
#[must_use]
pub fn basic_blocks(edges: &[ZeroEdges], len: usize) -> (Vec<usize>, Vec<usize>) {
    let mut point_at = vec![usize::MAX; len];
    if let Some(first) = point_at.first_mut() {
        *first = 0;
    }
    for (at, edge) in edges.iter().enumerate() {
        if !matches!(edge, ZeroEdges::Next) {
            if let Some(next) = point_at.get_mut(at + 1) {
                *next = 0;
            }
            edge.each(at + 1, |to| {
                if let Some(target) = point_at.get_mut(to) {
                    *target = 0;
                }
            });
        }
    }
    let mut starts = Vec::new();
    for (at, point) in point_at.iter_mut().enumerate() {
        if *point == 0 {
            *point = starts.len();
            starts.push(at);
        } else {
            *point = starts.len() - 1;
        }
    }
    (point_at, starts)
}

/// The locals live into and out of each basic block of a body, exactly,
/// in one pass with no round per level of loops ([`Live::solve`]). Each
/// block's set is a persistent set ([`live_set`]) that shares every
/// subtree its block leaves alone with the sets it was built from: `n`
/// locals live across `n` blocks take about `n log n` nodes, not `n²`
/// entries.
///
/// A block is summarised once, as the textbook `UEVar` and `VarKill` sets
/// are (Cooper and Torczon, "Engineering a Compiler", 8.6.1): the
/// first access of each local it touches, a read putting the local in
/// and a write taking it out. A visit then costs one path per local the
/// block touches, not one per access, and the pass never walks the
/// instructions again. Dead accesses come from each block's live-out
/// set and the next access in the block, as LLVM's `LiveVariables`
/// marks kills within a block. [`Live::dead_accesses`] and [`coalesce`] run the same
/// pass on dense bit rows ([`Rows`]) when they fit.
pub struct Live {
    edges: Vec<ZeroEdges>,
    point_at: Vec<usize>,
    pub starts: Vec<usize>,
    /// Every edge leads to a later block: the body has no loop.
    pub forward: bool,
    pub sets: Sets,
    #[cfg(feature = "testing")]
    pub into: Vec<Set>,
    /// What is live out of each block: the union of its successors'
    /// `into`.
    #[cfg(feature = "testing")]
    pub outs: Vec<Set>,
    /// The first access of each local block `p` touches, in
    /// `firsts[first[p]..first[p + 1]]`: the local, and whether it reads.
    first: Vec<usize>,
    firsts: Vec<(u32, bool)>,
}

impl Drop for Live {
    fn drop(&mut self) {
        crate::work::liveness(self.starts.len() + self.firsts.len() + self.sets.work());
    }
}

/// Where [`Live::solve`] keeps its sets, by slot: block `p`'s live-in
/// set in slot `p` and its live-out set in slot `B + p`, for `B` blocks,
/// then one per loop and one per loop exit ([`Forest::slots`]).
/// Persistent sets ([`Persistent`]) and dense bit rows ([`Rows`]) both
/// keep them, so one pass serves both.
trait Slots {
    /// The first `limit` locals in a but not b, in ascending order.
    fn difference(&mut self, a: usize, b: usize, out: &mut Vec<u32>, limit: usize);
    /// Adds slot `from`'s locals to slot `to`'s.
    fn union(&mut self, to: usize, from: usize);
    fn insert(&mut self, slot: usize, l: u32);
    fn remove(&mut self, slot: usize, l: u32);
    fn clear(&mut self, slot: usize);
    fn has(&self, slot: usize, l: u32) -> bool;
    /// Keeps in slot `to` only the locals slot `from` holds too.
    fn intersect(&mut self, to: usize, from: usize);
    /// Keeps in slot `to` only the locals slot `a` or slot `b` holds.
    fn intersect_union(&mut self, to: usize, a: usize, b: usize);
    /// Adds to slot `to` the locals of slot `a` that slot `b` lacks.
    fn union_minus(&mut self, to: usize, a: usize, b: usize);
}

/// Persistent sets in slots: their arena, and each slot's set.
struct Persistent {
    sets: Sets,
    slots: Vec<Set>,
}

impl Slots for Persistent {
    fn difference(&mut self, a: usize, b: usize, out: &mut Vec<u32>, limit: usize) {
        if limit == usize::MAX {
            self.sets.difference(self.slots[a], self.slots[b], out);
        } else {
            self.sets
                .difference_upto(self.slots[a], self.slots[b], out, limit);
        }
    }

    fn union(&mut self, to: usize, from: usize) {
        self.slots[to] = self.sets.union(self.slots[to], self.slots[from]);
    }

    fn insert(&mut self, slot: usize, l: u32) {
        self.slots[slot] = self.sets.insert(self.slots[slot], l);
    }

    fn remove(&mut self, slot: usize, l: u32) {
        self.slots[slot] = self.sets.remove(self.slots[slot], l);
    }

    fn clear(&mut self, slot: usize) {
        self.slots[slot] = Set::EMPTY;
    }

    fn has(&self, slot: usize, l: u32) -> bool {
        self.sets.contains(self.slots[slot], l)
    }

    fn intersect(&mut self, to: usize, from: usize) {
        self.slots[to] = self.sets.intersection(self.slots[to], self.slots[from]);
    }

    fn intersect_union(&mut self, to: usize, a: usize, b: usize) {
        let either = self.sets.union(self.slots[a], self.slots[b]);
        self.slots[to] = self.sets.intersection(self.slots[to], either);
    }

    fn union_minus(&mut self, to: usize, a: usize, b: usize) {
        let rest = self.sets.subtract(self.slots[a], self.slots[b]);
        self.slots[to] = self.sets.union(self.slots[to], rest);
    }
}

/// Dense bit rows in slots, `words` u64 each, as the live sets of
/// production allocators are bit rows: an operation costs `words` or one
/// word, with no allocation, where a persistent set pays a path of
/// `log2 n` nodes per access. [`row_words`] admits them when they take at
/// most four words per instruction of the body.
struct Rows {
    words: usize,
    bits: Vec<u64>,
    /// The words the operations touched.
    work: usize,
}

impl Rows {
    fn row(&mut self, slot: usize) -> &mut [u64] {
        self.work += self.words;
        &mut self.bits[slot * self.words..][..self.words]
    }

    fn word(&mut self, slot: usize, l: u32) -> (&mut u64, u64) {
        self.work += 1;
        (
            &mut self.bits[slot * self.words + l as usize / 64],
            1 << (l % 64),
        )
    }
}

impl Slots for Rows {
    fn difference(&mut self, a: usize, b: usize, out: &mut Vec<u32>, limit: usize) {
        // cost: one row scan plus one step per reported local.
        for (i, base) in (0..self.words).zip((0..=u32::MAX).step_by(64)) {
            if out.len() == limit {
                break;
            }
            self.work += 1;
            let mut bits = self.bits[a * self.words + i] & !self.bits[b * self.words + i];
            while bits != 0 && out.len() < limit {
                // The row has one bit per Wasm local, numbered by u32.
                out.push(base + bits.trailing_zeros());
                bits &= bits - 1;
            }
        }
    }

    fn union(&mut self, to: usize, from: usize) {
        let words = self.words;
        self.work += words;
        for i in 0..words {
            self.bits[to * words + i] |= self.bits[from * words + i];
        }
    }

    fn insert(&mut self, slot: usize, l: u32) {
        let (word, bit) = self.word(slot, l);
        *word |= bit;
    }

    fn remove(&mut self, slot: usize, l: u32) {
        let (word, bit) = self.word(slot, l);
        *word &= !bit;
    }

    fn clear(&mut self, slot: usize) {
        self.row(slot).fill(0);
    }

    fn has(&self, slot: usize, l: u32) -> bool {
        let l = l as usize;
        self.bits[slot * self.words + l / 64] >> (l % 64) & 1 != 0
    }

    fn intersect(&mut self, to: usize, from: usize) {
        let words = self.words;
        self.work += words;
        for i in 0..words {
            self.bits[to * words + i] &= self.bits[from * words + i];
        }
    }

    fn intersect_union(&mut self, to: usize, a: usize, b: usize) {
        let words = self.words;
        self.work += words;
        for i in 0..words {
            self.bits[to * words + i] &= self.bits[a * words + i] | self.bits[b * words + i];
        }
    }

    fn union_minus(&mut self, to: usize, a: usize, b: usize) {
        let words = self.words;
        self.work += words;
        for i in 0..words {
            self.bits[to * words + i] |= self.bits[a * words + i] & !self.bits[b * words + i];
        }
    }
}

/// No loop, in [`Forest`]'s tables.
const NO_LOOP: usize = usize::MAX;

/// The loops of a body's blocks ([`Live::forest`]): each a header and
/// its natural loop, the blocks that reach one of its backedges without
/// passing the header, nested as a forest; and their exits.
struct Forest {
    /// Each loop's header block, ascending. A loop's header comes after
    /// the headers of the loops around it, so a loop comes after them.
    headers: Vec<usize>,
    /// The innermost loop holding each block, or [`NO_LOOP`].
    loop_of: Vec<usize>,
    /// The loop around each loop, or [`NO_LOOP`].
    parent: Vec<usize>,
    /// The target block of each exit, an edge and a loop it leaves: by
    /// source block, then edge, then loop, innermost first
    /// ([`Forest::left`]).
    exits: Vec<usize>,
    /// Each loop's exits.
    of_loop: Vec<Vec<usize>>,
}

impl Forest {
    /// The slots [`Live::solve`] uses for a body of `blocks` blocks: a
    /// live-in and a live-out set per block, one set per loop and per
    /// exit, and what any header holds.
    fn slots(&self, blocks: usize) -> usize {
        2 * blocks + self.headers.len() + self.exits.len() + 1
    }

    /// The loop whose header step 2 measures block `b`'s paths from: its
    /// innermost loop, or for a header, the loop around the loop it heads.
    fn frame(&self, b: usize) -> usize {
        match self.loop_of[b] {
            k if k != NO_LOOP && self.headers[k] == b => self.parent[k],
            k => k,
        }
    }

    /// Calls `each` with each loop that holds block `q` and not block
    /// `b`, innermost first: the loops an edge from `q` to `b` leaves.
    /// A forward edge to a block measured from no loop, such as a
    /// suspension's `return` inside many loops, leaves none that matter:
    /// step 1 settled that block along forward edges, and so found what
    /// it holds at every header with a forward path to it. The walk climbs
    /// from both blocks' innermost loops to the loop holding both, the
    /// later loop first, as Cooper, Harvey and Kennedy's dominator
    /// `intersect` climbs: a loop comes after the loops around it, so the
    /// later of two is not around the other. The target's side climbs at
    /// most once, out of the loop it heads.
    fn left(&self, q: usize, b: usize, mut each: impl FnMut(usize)) {
        if b > q && self.frame(b) == NO_LOOP {
            return;
        }
        // [`NO_LOOP`] holds every loop, so it comes first.
        let (mut x, mut y) = (self.loop_of[q], self.loop_of[b]);
        while x != y {
            if x.wrapping_add(1) > y.wrapping_add(1) {
                each(x);
                x = self.parent[x];
            } else {
                y = self.parent[y];
            }
        }
    }
}

/// The root of `x`'s tree in a union-find of loops: the outermost loop
/// found so far that holds `x`, halving the path on the way.
fn loop_root(rep: &mut [usize], mut x: usize) -> usize {
    while rep[x] != x {
        rep[x] = rep[rep[x]];
        x = rep[x];
    }
    x
}

impl Live {
    #[cfg(feature = "testing")]
    pub fn new(f: &Func, sets: Sets) -> Option<Self> {
        let mut me = Self::blocks(f, None, sets)?;
        me.settle_with(f, || {});
        Some(me)
    }

    /// Expose every persistent set for the liveness reference tests.
    #[cfg(feature = "testing")]
    pub fn settle_with(&mut self, f: &Func, mut visit: impl FnMut()) {
        let forest = self.forest(f.body.len());
        let Persistent { sets, mut slots } = self.persistent(f.body.len(), &forest, &mut visit);
        self.sets = sets;
        self.outs = slots.split_off(self.starts.len());
        self.outs.truncate(self.starts.len());
        self.into = slots;
    }

    fn persistent(&mut self, len: usize, forest: &Forest, visit: &mut impl FnMut()) -> Persistent {
        let mut slots = Persistent {
            sets: std::mem::take(&mut self.sets),
            slots: vec![Set::EMPTY; forest.slots(self.starts.len())],
        };
        self.solve(len, forest, &mut slots, visit);
        slots
    }

    /// Both consumers use the same solved live-out slots. Dense storage
    /// and row scans are bounded by [`row_words`], otherwise share subtrees.
    fn with_slots<T>(&mut self, f: &Func, use_slots: impl FnOnce(&Self, &mut dyn Slots) -> T) -> T {
        let len = f.body.len();
        let forest = self.forest(len);
        let slots = forest.slots(self.starts.len());
        if let Some(words) = row_words(slots, f.params.len() + f.locals.len(), len) {
            let mut rows = Rows {
                words,
                bits: vec![0; slots * words],
                work: 0,
            };
            self.solve(len, &forest, &mut rows, &mut || {});
            let result = use_slots(self, &mut rows);
            crate::work::liveness(rows.work);
            result
        } else {
            let mut sets = self.persistent(len, &forest, &mut || {});
            let result = use_slots(self, &mut sets);
            self.sets = sets.sets;
            result
        }
    }

    /// The body's loops, found as Tarjan's reducibility test finds them
    /// ("Testing Flow Graph Reducibility", 1974; Havlak, "Nesting of
    /// Reducible and Irreducible Loops", 1997): headers innermost first,
    /// a backward search from each one's backedges that stops at its
    /// header and steps over each loop found already through a union-find
    /// of loops. Each block joins its innermost loop once, and each loop
    /// its parent once: `O(E α(B))` for `E` edges and `B` blocks.
    ///
    /// A backedge leads to a block no later than its source. Structured
    /// Wasm is reducible, and its only backedges are branches to a
    /// `loop`'s label, whose header holds the loop's first instruction.
    fn forest(&self, len: usize) -> Forest {
        let blocks = self.starts.len();
        if self.forward {
            return Forest {
                headers: Vec::new(),
                loop_of: vec![NO_LOOP; blocks],
                parent: Vec::new(),
                exits: Vec::new(),
                of_loop: Vec::new(),
            };
        }
        let (first, list) = self.predecessors(len);
        crate::work::liveness(list.len());
        let preds = |p: usize| &list[first[p]..first[p + 1]];
        let headers: Vec<usize> = (0..blocks)
            .filter(|&p| preds(p).iter().any(|&q| q >= p))
            .collect();
        let mut loop_of = vec![NO_LOOP; blocks];
        let mut parent = vec![NO_LOOP; headers.len()];
        let mut rep: Vec<usize> = (0..blocks).collect();
        let mut stack = Vec::new();
        for (k, &h) in headers.iter().enumerate().rev() {
            loop_of[h] = k;
            stack.extend(preds(h).iter().copied().filter(|&q| q >= h));
            while let Some(x) = stack.pop() {
                let x = loop_root(&mut rep, x);
                if x == h {
                    continue;
                }
                rep[x] = h;
                match loop_of[x] {
                    NO_LOOP => loop_of[x] = k,
                    inner => parent[inner] = k,
                }
                // A block's predecessors, or a loop's entries: its
                // header's predecessors but its backedges.
                stack.extend(preds(x).iter().copied().filter(|&q| q < x));
            }
        }
        let mut forest = Forest {
            of_loop: vec![Vec::new(); headers.len()],
            headers,
            loop_of,
            parent,
            exits: Vec::new(),
        };
        let (mut exits, mut of_loop) = (Vec::new(), std::mem::take(&mut forest.of_loop));
        for q in (0..blocks).filter(|&q| forest.loop_of[q] != NO_LOOP) {
            self.succs(q, len, |b| {
                forest.left(q, b, |k| {
                    of_loop[k].push(exits.len());
                    exits.push(b);
                });
            });
        }
        forest.exits = exits;
        forest.of_loop = of_loop;
        forest
    }

    /// The locals live into and out of each block, exactly, into
    /// `slots`, with each block visited at most three times, not once
    /// more per loop around it.
    ///
    /// A worklist fixed point (regalloc2's `compute_liveness`, a FIFO
    /// seeded in postorder) finds a local read at an outer loop's header
    /// live in an inner loop's blocks one level per round, so each level
    /// walks the inner body again (#2453). The pass here settles the
    /// headers first, outer loops first, as the loop-forest liveness of
    /// Brandner et al. does ("Computing Liveness Sets for SSA-Form
    /// Programs", INRIA RR-7503, 2011), and takes each header from its
    /// loop's exits, as elimination methods summarise a loop by its exits
    /// (Sharir, "Structural Analysis", 1980), so no walk of a loop's body
    /// repeats per loop around it (#2454):
    ///
    /// 1. One backward pass over the forward edges, blocks last to first,
    ///    so each block's successors are final when it is visited: what
    ///    is live along paths that take no backedge.
    /// 2. One forward pass over the blocks inside loops, first to last:
    ///    what every forward path from the header of a block's loop to the
    ///    block's end writes first, a must-write set met by intersection
    ///    as [`live_after`] carries it, of the locals step 1 found live
    ///    into some header, the only ones live into any. An edge out of
    ///    loops keeps that set for each loop it leaves, an outer loop's
    ///    being the inner one's and what every path from the outer header
    ///    to the inner header writes.
    /// 3. Each loop, outer first, visits its own blocks last to first,
    ///    every edge, and takes each inner loop's header as it passes it:
    ///    its step 1 set and, for each exit of the inner loop, what the
    ///    exit's target holds less the exit's must-write set. Each
    ///    block's successors are then final when it is visited.
    ///
    /// Exact: take a shortest path from the header `h` of a loop `L` to a
    /// read of a local that writes it nowhere first. Inside `L` it takes
    /// no backedge: one of `L` or of a loop inside `L` returns to a header
    /// the path passed. So either it stays inside `L`, and step 1 finds
    /// it, or it leaves `L` along an exit whose target holds the local,
    /// after a forward path that writes it nowhere, so the exit's set
    /// lacks it. Conversely an exit's set lacks only locals that some
    /// forward path from `h` leaves unwritten. An exit's target is
    /// settled before `h` is: it lies in a loop around `L`, whose visit
    /// took its blocks after `h` first and whose own header came earlier,
    /// or it is the header of a loop beside `L`, taken there too, or it
    /// lies outside every loop, which step 1 settled.
    ///
    /// Cost: three visits per block in a loop and one per other block, a
    /// step per edge, and a set per loop an edge leaves toward a block
    /// some loop's paths reach first ([`Forest::left`]): a branch out of
    /// `k` loops keeps `k` sets, and no block is visited once per loop
    /// around it.
    fn solve(&self, len: usize, forest: &Forest, slots: &mut impl Slots, visit: &mut impl FnMut()) {
        let blocks = self.starts.len();
        let firsts = |p: usize| &self.firsts[self.first[p]..self.first[p + 1]];
        // Block `p`'s live-out set, from its successors' live-in sets
        // (`back`: and its backedges'), and its live-in set from that.
        let settle = |slots: &mut _, p: usize, back: bool| {
            let slots: &mut _ = slots;
            Slots::clear(slots, blocks + p);
            self.succs(p, len, |q| {
                if back || q > p {
                    Slots::union(slots, blocks + p, q);
                }
            });
            Slots::clear(slots, p);
            Slots::union(slots, p, blocks + p);
            for &(l, reads) in firsts(p) {
                if reads {
                    Slots::insert(slots, p, l);
                } else {
                    Slots::remove(slots, p, l);
                }
            }
        };
        for p in (0..blocks).rev() {
            visit();
            settle(&mut *slots, p, false);
        }
        let Forest {
            headers,
            loop_of,
            parent,
            exits,
            of_loop,
            ..
        } = forest;
        if headers.is_empty() {
            return;
        }
        // Step 2's sets: a block's in its live-out slot, until step 3
        // settles it; what every path from the loop around a header to the
        // header writes, in the header's loop slot; and each exit's, in its
        // slot. They keep only the locals step 1 found live into some
        // header (`headed`), as only those are live into any header: a
        // shortest path from one to a read either takes no backedge or
        // first takes one to an outer header that holds the local.
        let entry = |k: usize| 2 * blocks + k;
        let exit = |e: usize| 2 * blocks + headers.len() + e;
        let headed = exit(exits.len());
        for &h in headers {
            slots.union(headed, h);
        }
        // Whether some forward path reaches a block from the header of its
        // loop, or a header from the header of the loop around it; and
        // whether one reaches each exit from its loop's header.
        let mut reached = vec![false; blocks];
        let mut open = vec![false; exits.len()];
        let mut e = 0;
        for q in (0..blocks).filter(|&q| loop_of[q] != NO_LOOP) {
            visit();
            let out = blocks + q;
            let from = headers[loop_of[q]] == q || reached[q];
            if headers[loop_of[q]] == q {
                slots.clear(out);
            }
            if from {
                for &(l, reads) in firsts(q) {
                    if !reads && slots.has(headed, l) {
                        slots.insert(out, l);
                    }
                }
            }
            self.succs(q, len, |b| {
                let (mut held, mut outer) = (from, NO_LOOP);
                forest.left(q, b, |k| {
                    if outer != NO_LOOP {
                        held &= reached[headers[outer]];
                    }
                    if held {
                        slots.clear(exit(e));
                        if outer == NO_LOOP {
                            slots.union(exit(e), out);
                        } else {
                            slots.union(exit(e), exit(e - 1));
                            slots.union(exit(e), entry(outer));
                        }
                    }
                    open[e] = held;
                    e += 1;
                    outer = k;
                });
                if b <= q || forest.frame(b) == NO_LOOP || !held {
                    return;
                }
                let to = match loop_of[b] {
                    k if headers[k] == b => entry(k),
                    _ => blocks + b,
                };
                // What every path from the frame's header writes: the last
                // exit's set and what reaching the loop it leaves writes.
                let (last, reach) = match outer {
                    NO_LOOP => (out, out),
                    k if reached[headers[k]] => (exit(e - 1), entry(k)),
                    _ => return,
                };
                if std::mem::replace(&mut reached[b], true) {
                    slots.intersect_union(to, last, reach);
                } else {
                    slots.clear(to);
                    slots.union(to, last);
                    slots.union(to, reach);
                }
            });
        }
        // Step 3's visits: each loop's own blocks and its inner loops'
        // headers, last to first.
        let mut visits = vec![Vec::new(); headers.len()];
        for p in (0..blocks).rev().filter(|&p| loop_of[p] != NO_LOOP) {
            let k = loop_of[p];
            visits[k].push(p);
            if headers[k] == p && parent[k] != NO_LOOP {
                visits[parent[k]].push(p);
            }
        }
        for (k, own) in visits.iter().enumerate() {
            for &p in own {
                let inner = loop_of[p];
                if inner == k {
                    visit();
                    settle(&mut *slots, p, true);
                    continue;
                }
                let mut grew = false;
                for &x in &of_loop[inner] {
                    if open[x] {
                        slots.union_minus(p, exits[x], exit(x));
                        grew = true;
                    }
                }
                // An exit's set lacks the locals no header holds, which
                // its target may hold.
                if grew {
                    slots.intersect(p, headed);
                }
            }
        }
        crate::work::liveness(exits.len() + blocks);
    }

    /// Calls `to` with each successor block of block `p`.
    fn succs(&self, p: usize, len: usize, mut to: impl FnMut(usize)) {
        let end = self.end(p, len);
        self.edges[end - 1].each(end, |at| {
            if let Some(&q) = self.point_at.get(at) {
                to(q);
            }
        });
    }

    /// Each block's predecessors: those of block `p` are
    /// `list[first[p]..first[p + 1]]`.
    fn predecessors(&self, len: usize) -> (Vec<usize>, Vec<usize>) {
        let blocks = self.starts.len();
        let mut first = vec![0usize; blocks + 1];
        for p in 0..blocks {
            self.succs(p, len, |q| first[q + 1] += 1);
        }
        for p in 0..blocks {
            first[p + 1] += first[p];
        }
        let mut list = vec![0usize; first[blocks]];
        let mut next = first.clone();
        for p in 0..blocks {
            self.succs(p, len, |q| {
                list[next[q]] = p;
                next[q] += 1;
            });
        }
        (first, list)
    }

    /// A body's basic blocks, with nothing live into any of them yet,
    /// their sets made in `sets`: hash-consed only for [`coalesce`],
    /// whose differences need one node per content, and an unconsed
    /// arena for passes that only ask membership and union. Each block's
    /// first accesses are found in one forward pass, a local's stamp
    /// telling whether this block met it already: `O(B + n)`.
    pub fn blocks(f: &Func, mut cfg: Option<Cfg>, sets: Sets) -> Option<Self> {
        let n = f.params.len() + f.locals.len();
        if n == 0 || f.body.is_empty() {
            return None;
        }
        Cfg::of(f, &mut cfg)?;
        let Cfg {
            edges,
            point_at,
            starts,
            forward,
        } = cfg?;
        let blocks = starts.len();
        let mut first = Vec::with_capacity(blocks + 1);
        let mut firsts = Vec::new();
        let mut met = vec![usize::MAX; n];
        for (at, ins) in f.body.iter().enumerate() {
            let p = point_at[at];
            if starts[p] == at {
                first.push(firsts.len());
            }
            let Ins::Op(I::LocalGet(l) | I::LocalSet(l) | I::LocalTee(l)) = ins else {
                continue;
            };
            if std::mem::replace(&mut met[*l as usize], p) != p {
                firsts.push((*l, matches!(ins, Ins::Op(I::LocalGet(_)))));
            }
        }
        first.push(firsts.len());
        Some(Self {
            edges,
            point_at,
            starts,
            forward,
            sets,
            #[cfg(feature = "testing")]
            into: Vec::new(),
            #[cfg(feature = "testing")]
            outs: Vec::new(),
            first,
            firsts,
        })
    }

    fn end(&self, p: usize, len: usize) -> usize {
        self.starts.get(p + 1).copied().unwrap_or(len)
    }
}

/// The locals of suspending body `f` live just after its instruction at
/// `at`, ascending, where a `Save`, which returns at once, reads none:
/// what a run from there may read before it writes. `None` when the
/// body's branches are not analysed.
///
/// One query needs no live set per block. A local is live after `at`
/// exactly when some block reachable from there reads it first while
/// some path to that block leaves it unwritten. So one forward pass from
/// `at`, blocks in body order, carries what every path to a block wrote
/// (a must-write set, met by intersection), and a block's first reads
/// outside that set are live. Structured Wasm is reducible and every
/// edge but a loop's backedge leads forward, so a block's forward
/// predecessors are final when it is visited. A backedge to a loop
/// entered at its header after `at` brings nothing: the run through the
/// loop wrote at least what the header's entry facts hold, and a meet
/// with a superset changes nothing (a "fast" framework, Graham and
/// Wegman 1976: a loop's closure of a write-only transfer is the
/// identity). Only a loop holding `at` re-enters at its header with new
/// facts, what every path to its backedges wrote; it is walked once
/// more from its header, innermost first, each header once.
///
/// So the query costs one pass over the blocks after `at` and one per
/// loop holding `at`, with no depth factor for the loops after it, and
/// no set per block, which every block's sets ([`Live`]) build.
#[must_use]
pub fn live_after(f: &Func, at: usize) -> Option<Vec<u32>> {
    let edges = zero_edges(&f.body, &f.labels)?;
    let len = f.body.len();
    let (point_at, starts) = basic_blocks(&edges, len);
    let blocks = starts.len();
    let end = |p: usize| starts.get(p + 1).copied().unwrap_or(len);
    let mut sets = Sets::unconsed();
    let meet = |sets: &mut Sets, slot: &mut Option<Set>, w: Set| {
        *slot = Some(slot.map_or(w, |known| sets.intersection(known, w)));
    };
    let mut live = vec![false; f.params.len() + f.locals.len()];
    // What every path from the source to a block's entry wrote; `None`:
    // not reached from the source.
    let mut written: Vec<Option<Set>> = vec![None; blocks];
    // A loop holding the source: what every path to its backedges
    // wrote, by header block, and the headers still to walk from.
    let mut seeds: Vec<Option<Set>> = vec![None; blocks];
    let mut headers = std::collections::BinaryHeap::new();
    let mut work = 0;
    let mut source = Some((*point_at.get(at)?, at + 1, Set::EMPTY));
    while let Some((first, from, entry)) = source {
        written[first..].fill(None);
        written[first] = Some(entry);
        for p in first..blocks {
            let Some(mut w) = written[p] else {
                continue;
            };
            let start = if p == first { from } else { starts[p] };
            work += 1 + end(p) - start;
            for ins in &f.body[start..end(p)] {
                if let Ins::Op(I::LocalGet(l)) = *ins
                    && !live[l as usize]
                {
                    live[l as usize] = !sets.contains(w, l);
                } else if let Ins::Op(I::LocalSet(l) | I::LocalTee(l)) = *ins {
                    w = sets.insert(w, l);
                }
            }
            edges[end(p) - 1].each(end(p), |to| {
                let Some(&t) = point_at.get(to) else {
                    return; // The function's exit.
                };
                if t > p {
                    meet(&mut sets, &mut written[t], w);
                } else if t < first || (t == first && from != starts[first]) {
                    // A backedge of a loop holding the source.
                    if seeds[t].is_none() {
                        headers.push(t);
                    }
                    meet(&mut sets, &mut seeds[t], w);
                }
            });
        }
        // A pass from header `t` seeds only the loops around it, whose
        // headers come before it: the latest header first sees each of
        // its seeds final.
        source = headers
            .pop()
            .and_then(|t| seeds[t].map(|seed| (t, starts[t], seed)));
    }
    crate::work::liveness(work + sets.work());
    Some(
        (0u32..)
            .zip(live)
            .filter_map(|(l, x)| x.then_some(l))
            .collect(),
    )
}

/// How a local is defined at a position, for [`coalesce`]'s bundles: a
/// write, a copy of a local read at a position, or at the entry, a
/// parameter or the zero every other local starts with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Def {
    Write,
    Copy(u32, u32),
    Param,
    Zero,
}

/// A class of locals that share one: its first local, their type, the
/// pieces of its members' ranges from the scan's position on, in order,
/// its key in its type's pool while no piece holds the scan's position
/// (the next piece's start, or `u32::MAX` when none is left), and a stamp
/// that changes with each change of state, so a heap entry of an older
/// state is skipped when it comes up.
struct Class {
    local: u32,
    ty: crate::module::Val,
    pieces: BTreeMap<u32, u32>,
    pooled: Option<u32>,
    stamp: u32,
}

/// The classes, each type's pool of classes no piece holds at the scan's
/// position, by the start of their next piece, and the positions where a
/// class's state changes next.
struct Scan {
    classes: Vec<Class>,
    pools: BTreeMap<crate::module::Val, BTreeSet<(u32, usize)>>,
    events: BinaryHeap<Reverse<(u32, usize, u32)>>,
    steps: usize,
}

impl Scan {
    /// Brings class `c` to position `at`: drops its pieces that end
    /// before, pools it when no piece holds `at`, and queues its next
    /// change.
    fn refresh(&mut self, c: usize, at: u32) {
        self.steps += 1;
        let class = &mut self.classes[c];
        while class.pieces.first_key_value().is_some_and(|p| *p.1 < at) {
            class.pieces.pop_first();
        }
        let front = class.pieces.first_key_value().map(|(&s, &e)| (s, e));
        let key = match front {
            Some(p) if p.0 <= at => None,
            Some(p) => Some(p.0),
            None => Some(u32::MAX),
        };
        if class.pooled != key {
            let pool = self.pools.entry(class.ty).or_default();
            if let Some(old) = class.pooled {
                pool.remove(&(old, c));
            }
            if let Some(new) = key {
                pool.insert((new, c));
            }
            class.pooled = key;
        }
        class.stamp += 1;
        let next = match front {
            Some(p) if p.0 <= at => Some(p.1 + 1),
            Some(p) => Some(p.0),
            None => None,
        };
        if let Some(next) = next {
            self.events.push(Reverse((next, c, class.stamp)));
        }
    }

    /// Brings every class whose state changes at or before `at` to `at`.
    fn advance(&mut self, at: u32) {
        while let Some(&Reverse((when, c, stamp))) = self.events.peek()
            && when <= at
        {
            self.events.pop();
            if self.classes[c].stamp == stamp {
                self.refresh(c, at);
            }
        }
    }
}

/// Rule 14: locals of one type whose values are never live at once share
/// one local. Binaryen's `CoalesceLocals` decides this from a pairwise
/// interference matrix, which costs the square of the locals live at once;
/// this is the linear scan with lifetime holes of regalloc2 and of Traub,
/// Holloway and Smith ("Quality and Speed in Linear-scan Register
/// Allocation", 1998), which keeps the same gaps without the pairs.
///
/// Positions: 0 is the entry, where the parameters are written and every
/// other local holds zero, and instruction `at` is at `at + 1`. A local's
/// ranges cover each position where it is written or live just after.
/// One backward walk over the basic blocks ([`Live`]) builds them: a read
/// opens a range, a write closes it, and at a block's end the locals open
/// and not live after it may close (a hole), and those live after it and
/// not open open. A block's end closes at most as many holes as the block
/// has local accesses, since a range fits a hole only if it begins or ends
/// at an access inside it; what it leaves open stays open until a block
/// that pays for its hole or a write. So `m` values read past the `n` arms
/// of an else-if chain make holes only where an arm has accesses, not
/// `m n`, and a panic guard's arm with no access makes none.
/// Dense rows fit the linear budget of [`row_words`]. Above it the sets
/// are hash-consed persistent sets, so each difference costs the locals it finds.
///
/// Each range carries a value number ([`value_numbers`]): a copy's range
/// holds its source's value. Then, as regalloc2 does before it allocates,
/// copies join their two locals' bundles, the most repeated copy first,
/// when wherever the bundles' ranges overlap they hold one value, which
/// is Binaryen's rule that a copy does not interfere with its source:
/// the smaller bundle's ranges are probed in the larger's ordered map and
/// moved into it. Two parameters hold different values at the entry, so
/// they never join.
///
/// Last, bundles go in order of their first position, parameters first,
/// each into a class of its type whose pieces leave a hole holding all of
/// it, the one whose next piece starts soonest after it, else a class of
/// its own. A copy between two locals of one class then goes, a pair of a
/// multi-value copy too ([`same_local_copies`]). Existing self-copies go
/// even when every local keeps its original index.
///
/// The one probe is a priced limit (#2025): a bundle that fits only a
/// free class other than the one it probes opens a class, so 13 stage
/// baselines declare one or two locals more than the quadratic first fit
/// did, with no code bytes. An exact fit needs a probe per class. Putting
/// the bundles of several ranges in a sweep before those of one range, as
/// regalloc2 allocates by priority, left the stage baselines' locals equal
/// in total and made the 38 bench builds 8 bytes larger, so the order
/// stays by first position.
///
/// Cost, for a body of `B` instructions, `n` locals, `c` copies and `R`
/// ranges (at most the writes, the reads, `n`, and two per access a hole
/// is paid by): the liveness pass and the walk, `O((B + R) log n)`; a
/// probe of the smaller bundle per copy and each range moved `log R`
/// times, `O((c + R log R) log R)`; and a pool and heap step per piece,
/// `O(R log n)`.
pub fn coalesce(f: &mut Func) {
    if f.raw.is_some() {
        return;
    }
    let Some(mut live) = Live::blocks(f, None, Sets::default()) else {
        return;
    };
    let np = f.params.len();
    let n = np + f.locals.len();
    let body = &f.body;
    let len = body.len();
    // ruled out: a body past `u32::MAX` instructions or locals; Wasm
    // counts both in u32, so no function reaches here larger.
    let n32 = u32::try_from(n).expect("locals");
    let pos = |at: usize| u32::try_from(at + 1).expect("body");
    let sources = copy_sources(body, n);
    // Each copy's two locals, the copied one second.
    let mut copies: Vec<(u32, u32)> = Vec::new();
    for (at, ins) in body.iter().enumerate() {
        if let (Ins::Op(I::LocalSet(x) | I::LocalTee(x)), Some((y, _))) = (*ins, sources[at])
            && y != x
        {
            copies.push((x, y));
        }
    }
    // The ranges: each local's, and the end of the one open in the walk,
    // or `NONE`.
    let mut ranges: Vec<(u32, u32, u32)> = Vec::new();
    let mut open = vec![NONE; n];
    let mut found = Vec::new();
    live.with_slots(f, |live, slots| {
        // The open ranges' locals, in a spare live-in slot: those live, and those
        // not live whose hole no access paid for yet.
        let now = 0;
        slots.clear(now);
        for p in (0..live.starts.len()).rev() {
            let (start, end) = (live.starts[p], live.end(p, len));
            // What is open and not live after this block has a hole from here
            // back to where it is live again, as many of them as the block
            // has local accesses: a range that fits a hole begins or ends at
            // an access in it, so more holes than accesses hold no range. So
            // `m` values read past `n` arms of an else-if chain make no `m n`
            // holes, and a panic guard `if ... unreachable end` with no
            // access makes none. The others stay open, and an earlier block's
            // accesses may pay for theirs. What is live after it and not open
            // opens.
            let out = live.starts.len() + p;
            let accesses = body[start..end]
                .iter()
                .filter(|i| matches!(i, Ins::Op(I::LocalGet(_) | I::LocalSet(_) | I::LocalTee(_))))
                .count();
            found.clear();
            slots.difference(now, out, &mut found, accesses);
            for &x in &found {
                let e = std::mem::replace(&mut open[x as usize], NONE);
                ranges.push((x, pos(end), e));
                slots.remove(now, x);
            }
            found.clear();
            slots.difference(out, now, &mut found, usize::MAX);
            for &x in &found {
                open[x as usize] = pos(end - 1);
                slots.insert(now, x);
            }
            for at in (start..end).rev() {
                match body[at] {
                    Ins::Op(I::LocalGet(x)) => {
                        if open[x as usize] == NONE {
                            open[x as usize] = pos(at);
                        }
                        slots.insert(now, x);
                    }
                    Ins::Op(I::LocalSet(x) | I::LocalTee(x)) => {
                        slots.remove(now, x);
                        let e = std::mem::replace(&mut open[x as usize], NONE);
                        ranges.push((x, pos(at), if e == NONE { pos(at) } else { e }));
                    }
                    _ => {}
                }
            }
        }
    });
    // What is open at the entry holds a parameter or a zero there, and
    // a parameter is written there whether it is read or not.
    for (x, e) in (0..n32).zip(&open) {
        if *e != NONE || (x as usize) < np {
            ranges.push((x, 0, if *e == NONE { 0 } else { *e }));
        }
    }
    // Each local's ranges, by start, and its definitions: its writes, by
    // position and local, each with the local and get it copies when it
    // copies one, and its value at the entry, a parameter's or a zero.
    let mut occ: Vec<BTreeMap<u32, u32>> = vec![BTreeMap::new(); n];
    let mut defs: Vec<BTreeMap<(u32, u32), Def>> = vec![BTreeMap::new(); n];
    for &(x, s, e) in &ranges {
        occ[x as usize].insert(s, e);
        if s == 0 && x as usize >= np {
            defs[x as usize].insert((0, x), Def::Zero);
        }
    }
    // cost: the same parameter scan within the validated total-local range.
    for p in (0..n32).take(np) {
        defs[p as usize].insert((0, p), Def::Param);
    }
    for (at, ins) in body.iter().enumerate() {
        if let Ins::Op(I::LocalSet(x) | I::LocalTee(x)) = *ins {
            let def = match sources[at] {
                Some((y, get)) if y != x => Def::Copy(y, pos(get)),
                _ => Def::Write,
            };
            defs[x as usize].insert((pos(at), x), def);
        }
    }
    let mut steps = ranges.len() + defs.iter().map(BTreeMap::len).sum::<usize>();
    // Bundles, as regalloc2 makes them before it allocates: locals joined
    // by copies that never hold two values at once. Each local's bundle is
    // found through `root`; a bundle's ranges, merged where they overlap,
    // and its definitions are kept at its root.
    let mut root: Vec<u32> = (0..n32).collect();
    let mut members: Vec<Vec<u32>> = root.iter().map(|&x| vec![x]).collect();
    let ty = |l: usize| {
        if l < np {
            f.params[l]
        } else {
            f.locals[l - np]
        }
    };
    // Each copy once, the most repeated first, as Binaryen ranks them.
    copies.sort_stable();
    let mut ranked: Vec<(u32, u32, usize)> = Vec::new();
    for &(x, y) in &copies {
        match ranked.last_mut() {
            Some((a, b, k)) if (*a, *b) == (x, y) => *k += 1,
            _ => ranked.push((x, y, 1)),
        }
    }
    ranked.sort_stable_by_key(|&(.., k)| Reverse(k));
    let find = |root: &mut [u32], mut x: u32| {
        while root[x as usize] != x {
            let up = root[root[x as usize] as usize];
            root[x as usize] = up;
            x = up;
        }
        x
    };
    for &(x, y, _) in &ranked {
        let (a, b) = (find(&mut root, x), find(&mut root, y));
        if a == b || ty(x as usize) != ty(y as usize) {
            continue;
        }
        let size = |c: u32| occ[c as usize].len() + defs[c as usize].len();
        let (small, big) = if size(a) <= size(b) { (a, b) } else { (b, a) };
        // Two values live at once means one's definition lies where the
        // other is live (Chaitin; Budimlić et al., "Fast Copy Coalescing
        // and Live-Range Identification", 2002), so each side's
        // definitions are probed where the other is live: the small
        // side's by a lookup each, the big side's by a range query per
        // small range.
        let clash = |def: (u32, Def), other: u32, root: &mut [u32]| {
            let (at, kind) = def;
            match kind {
                Def::Param => true,
                Def::Zero => defs[other as usize]
                    .values()
                    .next()
                    .is_some_and(|d| *d == Def::Param),
                Def::Write => true,
                Def::Copy(src, get) => {
                    find(root, src) != other
                        || defs[other as usize]
                            .range((get + 1, 0)..(at, 0))
                            .next()
                            .is_some()
                }
            }
        };
        let mut apart = true;
        'probe: {
            for (&(at, _), &kind) in &defs[small as usize] {
                steps += 1;
                let live = occ[big as usize]
                    .range(..=at)
                    .next_back()
                    .is_some_and(|(_, &e)| e >= at);
                if live && clash((at, kind), big, &mut root) {
                    apart = false;
                    break 'probe;
                }
            }
            for (&s, &e) in &occ[small as usize] {
                for (&(at, _), &kind) in defs[big as usize].range((s, 0)..=(e, u32::MAX)) {
                    steps += 1;
                    if clash((at, kind), small, &mut root) {
                        apart = false;
                        break 'probe;
                    }
                }
            }
        }
        if !apart {
            continue;
        }
        let (si, bi) = (small as usize, big as usize);
        // Ranges that overlap become one.
        for (s, e) in std::mem::take(&mut occ[si]) {
            let theirs = &mut occ[bi];
            let (mut lo, mut hi) = (s, e);
            while let Some((&bs, &be)) = theirs.range(..=e).next_back()
                && be >= s
            {
                steps += 1;
                theirs.remove(&bs);
                (lo, hi) = (lo.min(bs), hi.max(be));
            }
            theirs.insert(lo, hi);
        }
        let moved = std::mem::take(&mut defs[si]);
        defs[bi].extend(moved);
        let moved = std::mem::take(&mut members[si]);
        members[bi].extend(moved);
        root[si] = big;
    }
    // The bundles, by their first position, parameters first.
    let mut order: Vec<u32> = (0..n32)
        .filter(|&x| root[x as usize] == x && !occ[x as usize].is_empty())
        .collect();
    order.sort_stable_by_key(|&x| occ[x as usize].first_key_value().map(|(&s, _)| s));
    let mut scan = Scan {
        classes: Vec::new(),
        pools: BTreeMap::new(),
        events: BinaryHeap::new(),
        steps,
    };
    let mut to: Vec<u32> = (0..n32).collect();
    for &b in &order {
        let bi = b as usize;
        let mine = &occ[bi];
        let (Some((&s, _)), Some((_, &e))) = (mine.first_key_value(), mine.last_key_value()) else {
            continue;
        };
        // A root's members hold the root itself.
        let local = members[bi].iter().copied().min().unwrap_or(b);
        let t = ty(local as usize);
        scan.advance(s);
        // A parameter keeps its own local; another bundle takes the class
        // whose next piece starts soonest after its last position, else,
        // as Traub et al.'s binpacking fills a lifetime hole, the free
        // class whose next piece starts latest when the bundle's ranges
        // fit between its pieces: one probe per range of the bundle.
        let found = if (local as usize) < np {
            None
        } else {
            scan.pools.get(&t).and_then(|pool| {
                if let Some(&(_, c)) = pool.range((e + 1, 0)..).next() {
                    return Some(c);
                }
                let &(_, c) = pool.last()?;
                let theirs = &scan.classes[c].pieces;
                scan.steps += mine.len();
                mine.iter()
                    .all(|(&s, &e)| theirs.range(..=e).next_back().is_none_or(|(_, &te)| te < s))
                    .then_some(c)
            })
        };
        let pieces = mine.iter().map(|(&start, &end)| (start, end));
        let c = if let Some(c) = found {
            scan.classes[c].pieces.extend(pieces);
            c
        } else {
            scan.classes.push(Class {
                local,
                ty: t,
                pieces: pieces.collect(),
                pooled: None,
                stamp: 0,
            });
            scan.classes.len() - 1
        };
        scan.steps += mine.len();
        scan.refresh(c, s);
        for &m in &members[bi] {
            to[m as usize] = scan.classes[c].local;
        }
    }
    crate::work::liveness(scan.steps);
    let renamed_any = to.iter().enumerate().any(|(x, t)| *t as usize != x);
    let self_copy = sources.iter().enumerate().any(|(at, source)| {
        matches!(body[at], Ins::Op(I::LocalSet(x) | I::LocalTee(x))
            if source.is_some_and(|(y, _)| x == y))
    });
    if !renamed_any && !self_copy {
        return;
    }
    let renamed: Vec<Ins> = body
        .iter()
        .map(|ins| match *ins {
            Ins::Op(I::LocalGet(l)) => Ins::Op(I::LocalGet(to[l as usize])),
            Ins::Op(I::LocalSet(l)) => Ins::Op(I::LocalSet(to[l as usize])),
            Ins::Op(I::LocalTee(l)) => Ins::Op(I::LocalTee(to[l as usize])),
            other => other,
        })
        .collect();
    let gone = if renamed_any {
        drop(sources);
        same_local_copies(&renamed, &copy_sources(&renamed, n))
    } else {
        same_local_copies(&renamed, &sources)
    };
    let mut origins = Remap::new(f.origins.as_deref());
    let mut out: Vec<Ins> = Vec::with_capacity(body.len());
    for (at, ins) in renamed.into_iter().enumerate() {
        if gone[at] {
            continue;
        }
        if let (Some(Ins::Op(I::LocalGet(a))), Ins::Op(I::LocalSet(b) | I::LocalTee(b))) =
            (out.last(), ins)
            && *a == b
        {
            if matches!(ins, Ins::Op(I::LocalSet(_))) {
                out.pop();
                origins.pop();
            }
            continue;
        }
        out.push(ins);
        origins.copy(at..at + 1);
    }
    f.body = out;
    origins.finish(f);
    if let Some(names) = &mut f.local_names {
        let mut merged = BTreeMap::new();
        for (l, name) in std::mem::take(names) {
            merged.entry(to[l as usize]).or_insert(name);
        }
        *names = merged;
    }
    renumber(f);
}

/// For each `local.set` or `local.tee`, the local whose value it writes
/// when a `local.get` pushed it, and that get's index: the get just
/// before it, or, for the `j`th set of a run of sets, the `j`th get back
/// from the end of the run of gets before them, a multi-value copy, so
/// long as no set of the run before it writes that local. One pass: each
/// run's sets stamp the locals they write with the run's start, so the
/// check is one probe, not a rescan of the run per set.
#[must_use]
pub fn copy_sources(body: &[Ins], locals: usize) -> Vec<Option<(u32, usize)>> {
    let mut out = vec![None; body.len()];
    // Where the run of gets, and of sets, ending at each index began.
    let mut gets_from = 0;
    let mut sets_from = 0;
    let mut stamp = vec![usize::MAX; locals];
    for (at, ins) in body.iter().enumerate() {
        let get = matches!(ins, Ins::Op(I::LocalGet(_)));
        let after_get = at > 0 && matches!(body[at - 1], Ins::Op(I::LocalGet(_)));
        let after_set = at > 0 && matches!(body[at - 1], Ins::Op(I::LocalSet(_)));
        if get && !after_get {
            gets_from = at;
        }
        let Ins::Op(I::LocalSet(x) | I::LocalTee(x)) = *ins else {
            continue;
        };
        let start = if after_set { sets_from } else { at };
        let gets_end = start;
        if let Some(first) = start.checked_sub(1 + at - start)
            && gets_end > 0
            && matches!(body[gets_end - 1], Ins::Op(I::LocalGet(_)))
            && gets_from <= first
            && let Ins::Op(I::LocalGet(y)) = body[first]
            && stamp[y as usize] != start
        {
            out[at] = Some((y, first));
        }
        if matches!(ins, Ins::Op(I::LocalSet(_))) {
            if !after_set {
                sets_from = at;
            }
            stamp[x as usize] = start;
        }
    }
    out
}

/// The pairs of multi-value copies `local.get a ...; ... local.set a`
/// whose two ends name one local and that no set of the run before writes
/// over: each such pair is a no-op, and taking both ends out leaves every
/// other pair matched. A self-copying tee loses only its write, keeping
/// the pushed value. One scan of [`copy_sources`]'s stamped metadata.
fn same_local_copies(body: &[Ins], sources: &[Option<(u32, usize)>]) -> Vec<bool> {
    let mut gone = vec![false; body.len()];
    // Reuse the linear stamped-copy walk, including its clobber check.
    // A tee loses only its write: the source value stays on the stack.
    for (at, source) in sources.iter().copied().enumerate() {
        if let Some((y, get)) = source
            && matches!(body[at], Ins::Op(I::LocalSet(x) | I::LocalTee(x)) if x == y)
        {
            gone[at] = true;
            if matches!(body[at], Ins::Op(I::LocalSet(_))) {
                gone[get] = true;
            }
        }
    }
    gone
}

/// No row, in a `u32` table of [`live_once`].
const NONE: u32 = u32::MAX;

/// Rule 15: each `drop` takes back what pushed its value while that has
/// no other effect, so a discarded read leaves no code.
pub fn drops(f: &mut Func) -> bool {
    let mut origins = Remap::new(f.origins.as_deref());
    let b = std::mem::take(&mut f.body);
    let mut out: Vec<Ins> = Vec::with_capacity(b.len());

    let mut changed = false;
    // The `end` of an `if` taken for a `drop`, which goes with it.
    let mut empty_end = None;
    for (k, ins) in b.iter().enumerate() {
        if empty_end == Some(k) {
            continue;
        }
        let end = matches!(ins, Ins::Op(I::If(wasm_encoder::BlockType::Empty)))
            .then_some(k + 1)
            .filter(|&e| matches!(b.get(e), Some(Ins::Op(I::End))));
        if end.is_some() {
            empty_end = end;
            changed = true;
        } else if !matches!(ins, Ins::Op(I::Drop)) {
            out.push(*ins);
            origins.copy(k..k + 1);
            continue;
        }
        // The values still to drop, the last one on top.
        let mut n = 1usize;
        while n > 0 {
            let Some(last) = out.last() else { break };
            let operands = match last {
                Ins::Op(I::I64MulWideU) => {
                    // As LLVM's overflow-result extraction, a discarded upper
                    // result leaves ordinary wrapping multiplication. cost:
                    // one replacement in this existing linear drop walk.
                    out.pop();
                    origins.pop();
                    out.push(Ins::Op(I::I64Mul));
                    origins.copy(k..k + 1);
                    n -= 1;
                    changed = true;
                    continue;
                }
                Ins::Op(I::LocalTee(t)) => {
                    let t = *t;
                    out.pop();
                    origins.pop();
                    out.push(Ins::Op(I::LocalSet(t)));
                    origins.copy(k..k + 1);
                    n -= 1;
                    changed = true;
                    break;
                }
                other => match facts::facts(other).pure() {
                    Some(m) => m,
                    None => break,
                },
            };
            out.pop();
            origins.pop();
            n = n - 1 + operands;
            changed = true;
        }
        for _ in 0..n {
            out.push(Ins::Op(I::Drop));
            origins.copy(k..k + 1);
        }
    }
    f.body = out;
    origins.finish(f);
    changed
}

/// `ins` with each branch depth `d` it names replaced by `depth(d)`; a
/// branch table keeps its list when no depth in it moves.
fn relabel(f: &mut Func, ins: Ins, mut depth: impl FnMut(u32) -> u32) -> Ins {
    match ins {
        Ins::Op(I::Br(d)) => Ins::Op(I::Br(depth(d))),
        Ins::Op(I::BrIf(d)) => Ins::Op(I::BrIf(depth(d))),
        Ins::Op(I::BrTable(table, default)) => {
            let list: Vec<u32> = f.label_list(table).iter().map(|&d| depth(d)).collect();
            let default = depth(default);
            let table = if list == f.label_list(table) {
                table
            } else {
                f.intern_labels(list)
            };
            Ins::Op(I::BrTable(table, default))
        }
        other => other,
    }
}

/// Drops the locals past the parameters that no instruction names, and
/// numbers the others again in order.
pub(crate) fn renumber(f: &mut Func) {
    let np = f.params.len();
    let mut used = vec![false; f.locals.len()];
    for i in &f.body {
        if let Ins::Op(I::LocalGet(l) | I::LocalSet(l) | I::LocalTee(l)) = i
            && let Some(at) = (*l as usize).checked_sub(np)
        {
            used[at] = true;
        }
    }
    let mut map = Vec::with_capacity(f.locals.len());
    let mut kept = Vec::new();
    for (j, v) in f.locals.iter().enumerate() {
        map.push(u32::try_from(np + kept.len()).expect("locals"));
        if used[j] {
            kept.push(*v);
        }
    }
    let to = |l: u32| -> u32 {
        match (l as usize).checked_sub(np) {
            Some(at) => map[at],
            None => l,
        }
    };
    for i in &mut f.body {
        match i {
            Ins::Op(I::LocalGet(l)) => *l = to(*l),
            Ins::Op(I::LocalSet(l)) => *l = to(*l),
            Ins::Op(I::LocalTee(l)) => *l = to(*l),
            _ => {}
        }
    }
    if let Some(names) = &mut f.local_names {
        *names = hd_base::btree_map(
            std::mem::take(names)
                .into_iter()
                .filter(|(l, _)| (*l as usize).checked_sub(np).is_none_or(|at| used[at]))
                .map(|(l, n)| (to(l), n)),
        );
    }
    f.locals = kept;
}

// A scalar if with an else and no branch/return into or out of its arms
// yields one of those arms' values. Loops and arbitrary block exits remain
// unproved. The map records the else instruction at each qualifying end.
pub(crate) fn constant_joins(body: &[Ins]) -> Vec<Option<usize>> {
    use wasm_encoder::BlockType;
    if !body
        .iter()
        .any(|i| matches!(i, Ins::Op(I::If(BlockType::Result(_)))))
    {
        return Vec::new();
    }
    let mut joins = vec![None; body.len()];
    let mut stack = Vec::new();
    let mut exits = 0usize;
    for (at, ins) in body.iter().enumerate() {
        match ins {
            Ins::Op(I::If(bt)) => stack.push((matches!(bt, BlockType::Result(_)), None, exits)),
            Ins::Op(I::Block(_) | I::Loop(_)) => stack.push((false, None, exits)),
            Ins::Op(I::Else) => {
                if let Some((_, otherwise, _)) = stack.last_mut() {
                    *otherwise = Some(at);
                }
            }
            Ins::Op(I::End) => {
                if let Some((true, Some(otherwise), before)) = stack.pop()
                    && before == exits
                {
                    joins[at] = Some(otherwise);
                }
            }
            Ins::Op(I::Br(_) | I::BrIf(_) | I::BrTable(..) | I::Return | I::Unreachable) => {
                exits += 1;
            }
            _ => {}
        }
    }
    joins
}
