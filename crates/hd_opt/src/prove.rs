//! Check elimination over owned TIR (step 6 of the backend-neutral TIR
//! record (git history at 1586da9d4), #2175). Per loop, each `std.simd`
//! access whose index the loop's table of interval facts bounds
//! ([`table`], #2730): a lane below the vector's lane count, an offset
//! load within a string, loses its check (`VecOp::UNCHECKED`). Go's
//! `prove.go` folds its explicit `IsInBounds` values the same way, from
//! induction variables it finds per loop (`findIndVar`), as the rising
//! proof here does.
//!
//! In release, each signed `/` and `%` whose operands an integer range
//! proof shows nonnegative divides unsigned ([`signs`], #2922). Where
//! arithmetic is checked, each integer `+`, `-`, `*` and unary `-` whose
//! exact result the same proof keeps within its type loses its overflow
//! check ([`PrimOp::EXACT`], #3370).
//!
//! In release, a loop that writes no memory then reads each load through
//! a reference once before it, and loses each `if i >= n: panic` guard
//! its test decides ([`loop_loads`], #2368).
//!
//! Cost: one pass over the body for its stores,
//! the dominance and loop forest once per body with a loop
//! ([`Nest`]), and per loop the cheap tests, then one walk of its body
//! only once they pass.

use hd_base::SliceSort as _;
use hd_tir::ir::{
    Body, Callee, Coercion, LocalStores, NONE, Nest, PrimOp, Proj, ReadMode, Ref, Step, Tag,
    Topology, loan_word, local_flags,
};
use hd_tir::replay::{Names, PlaceAt, Rec};
use hd_types::{Prim, Ty};

mod clamp;
mod induction;
mod load_reuse;
mod loop_loads;
mod places;
mod readback;
mod signs;
mod table;
pub(crate) mod unroll;
mod vectors;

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

/// `cx`, its answers recorded by `rec`.
struct Asked<'a, 'p> {
    cx: &'a dyn Cx,
    rec: &'a Rec<'p>,
}

macro_rules! asks {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)*) => {$(
        fn $name(&self, $($arg: $ty),*) -> $ret {
            (self.rec).ask(stringify!($name), ($($arg,)*), || self.cx.$name($($arg),*))
        }
    )*};
}

// A question left to its default would answer otherwise than `cx` does.
#[deny(clippy::missing_trait_methods)]
impl Cx for Asked<'_, '_> {
    asks! {
        tracked(t: Ty) -> bool;
        release_effect(t: Ty) -> bool;
        load_name() -> hd_base::Symbol;
        tuple(t: Ty) -> bool;
        ref_target(t: Ty) -> Option<(Ty, bool)>;
        field(t: Ty, k: u32) -> Option<Ty>;
        intrinsic(callee: &Callee) -> Option<String>;
        shared_ref(t: Ty) -> bool;
        mutable_ref(t: Ty) -> bool;
        call_writes(callee: &Callee) -> bool;
        vector_lanes(t: Ty) -> Option<u32>;
        field_max(t: Ty, k: u32) -> Option<u64>;
    }
    fn names(&self) -> Option<Names<'_>> {
        self.cx.names()
    }
    fn target(&self) -> hd_base::WasmTarget {
        self.cx.target()
    }
    fn room_pointer(&self, b: &Body, word: u32) -> bool {
        (self.rec).ask("room_pointer", PlaceAt(b, word), || {
            self.cx.room_pointer(b, word)
        })
    }
    // The profile and the body's item decide it, neither of which a proof
    // changes.
    fn checked_arithmetic(&self, b: &Body) -> bool {
        (self.rec).ask("checked_arithmetic", (), || self.cx.checked_arithmetic(b))
    }
}

/// Clears the bounds check of each access `b` proves in range.
/// `release` enables the release-only proofs. A sub-body with an await point is
/// left alone: a resume enters its blocks in the middle, where the
/// dominance the proofs read does not hold. One with none runs straight
/// through, even as a suspending function's (an entry `main!` that never
/// awaits runs as a plain function).
///
/// # Errors
/// The splice of the header statements failing, a malformed body.
pub fn run(b: &mut Body, cx: &dyn Cx, release: bool) -> Result<(), String> {
    hd_tir::replay::pass(
        || cx.names(),
        "prove",
        b,
        |b, rec| {
            rec.given("release", release);
            if rec.on() {
                clear_checks(b, &Asked { cx, rec }, release)
            } else {
                clear_checks(b, cx, release)
            }
        },
    )
}

fn clear_checks(b: &mut Body, cx: &dyn Cx, release: bool) -> Result<(), String> {
    let mut proven = Vec::new();
    let (divides, sums) = if release {
        signs::census(b)
    } else {
        (false, false)
    };
    // Checked arithmetic's proofs read the profile, and a runtime module
    // wraps in every profile, so ask only for a body with something to
    // prove.
    let checked = sums && cx.checked_arithmetic(b);
    let facts = (divides || checked || b.tags.contains(&Tag::Loop)).then(|| BodyFacts::new(b));
    if let Some(f) = &facts {
        if divides || checked {
            signs::run(b, f, cx, divides, checked);
        }
        for l in (0..b.len()).filter(|&l| b.tags[l] == Tag::Loop) {
            let sub = f.topo.sub[l];
            if f.awaits[sub as usize] {
                continue;
            }
            let cell = |local| stored(b, sub, local);
            let lists = f.lists(b, cx, &cell);
            proven.extend(lists.proofs(hd_tir::ir::u32_of(l), release));
        }
    }
    // Two proofs may clear one access; each record is copied once.
    proven.sort_stable();
    proven.dedup();
    for i in proven {
        // A vector access's check is its operation's (`vectors`).
        b.data[i][0] |= hd_tir::ir::VecOp::UNCHECKED;
    }
    if release {
        loop_loads::run(b, cx)?;
        load_reuse::run(b, cx)?;
    }
    Ok(())
}

/// Each local's stores and empties, the locals a `Ref` names, and the
/// vector accesses (built on first use).
/// One pass over the body; reference shapes walk each distinct place once.
struct Sets {
    /// Each local's stores, with the value of a store into all of it
    /// (`NONE` for a field's).
    stores: LocalStores,
    /// Each local's `move` reads and `Drop`s of a place rooted at it, in
    /// instruction order.
    empties: Vec<Vec<u32>>,
    referenced: Vec<bool>,
    /// The pointer locals an exclusive loan goes through (a `LoanBegin`
    /// with `EXCL`, or a two-phase one's `ACTIVATE`). For a counted
    /// pointer only a read through that local is the loan's own; a read
    /// through another pointer conflicts with it
    /// (`ref.excl.alias.conflict`). A key must not swap the local for
    /// the one its one store copied, an equal pointer the run-time loan
    /// would then reject (`*mut I.next` inlined into `Iterator.last`).
    /// A shared loan conflicts with no read.
    loan_roots: Vec<bool>,
    /// Each block's number of `Break`s to its label.
    breaks: Vec<u32>,
    /// The vector accesses, each with its preorder number,
    /// sorted by it: a loop's are a slice per block it runs.
    accesses: std::sync::OnceLock<Vec<(u32, u32)>>,
}

impl Sets {
    fn new(b: &Body) -> Self {
        let locals = b.local_ty.len();
        let mut empties = vec![Vec::new(); locals];
        let mut referenced = vec![false; locals];
        let mut loan_roots = vec![false; locals];
        let mut breaks = vec![0; b.len()];
        let mut shapes = hd_base::HashMap::default();
        for i in 0..b.len() {
            if b.tags[i] == Tag::Break
                && let Some(&blk) = b.label_inst.get(b.data[i][0] as usize)
                && let Some(n) = breaks.get_mut(blk as usize)
            {
                *n += 1;
            }
            let empties_place = b.tags[i] == Tag::Drop
                || b.tags[i] == Tag::Read && b.data[i][1] == ReadMode::Move as u32;
            if empties_place && let Some(l) = b.view(b.data[i][0]).local() {
                empties[l as usize].push(hd_tir::ir::u32_of(i));
            }
            if b.tags[i] == Tag::LoanBegin
                && b.data[i][1] & (loan_word::EXCL | loan_word::ACTIVATE) != 0
                && let Some(l) = hd_tir::own::loans::site_pointer(b, b.data[i][0], true)
            {
                loan_roots[l as usize] = true;
            }
            if b.tags[i] == Tag::Ref {
                scans(1);
                let word = b.data[i][0];
                let view = b.view(word);
                let local = if view.whole() {
                    view.local()
                } else {
                    *shapes.entry(word).or_insert_with(|| {
                        scans((view.to - view.from) as usize);
                        view.local()
                            .filter(|_| view.steps(b).all(|s| matches!(s, Proj::Field(_))))
                    })
                };
                if let Some(l) = local {
                    referenced[l as usize] = true;
                }
            }
        }
        Sets {
            stores: LocalStores::new(b),
            empties,
            referenced,
            loan_roots,
            breaks,
            accesses: std::sync::OnceLock::new(),
        }
    }

    /// Whether a move or drop at an instruction from `lo` to `hi` empties
    /// a place of local `r` that overlaps the place `proj` steps to from
    /// `r`: one is a prefix of the other, or they part anywhere but at two
    /// fields (an element index may be any). The verifier's invariant 23
    /// rejects a read after such an empty, so a key's root must not take
    /// one between the read that names it and the read made of it.
    ///
    /// Cost: a binary search, then per empty in the range one walk of the
    /// two places' common steps; `proj` is listed only when one is there.
    fn emptied(
        &self,
        b: &Body,
        r: usize,
        lo: u32,
        hi: u32,
        proj: impl FnOnce() -> Vec<Proj>,
    ) -> bool {
        let row = &self.empties[r];
        let from = row.partition_point(|&e| e < lo);
        let mut range = row[from..].iter().take_while(|&&e| e <= hi).peekable();
        if range.peek().is_none() {
            return false;
        }
        let key = proj();
        range.any(|&e| {
            let mut steps = key.iter();
            for step in b.view(b.data[e as usize][0]).steps(b) {
                match (steps.next(), step) {
                    (None, _) => return true,
                    (Some(&k), step) if k == step => {}
                    (Some(Proj::Field(_)), Proj::Field(_)) => return false,
                    (Some(_), _) => return true,
                }
            }
            true
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Counter {
    Local(usize),
    Field(induction::Field),
}

/// A unit recurrence guarded by a strict same-width integer comparison.
struct Induction {
    /// The block left by a failing prefix test, if it rejoins the loop.
    exit_block: Option<u32>,
    initial: u32,
    test: u32,
    outcome: bool,
    /// The whole local or its independently updated field.
    current: Counter,
    /// The loop test's condition.
    cond: u32,
    /// The store of `i + 1`.
    step: u32,
    /// The `i + 1` it stores, which cannot overflow: `i` is below a bound
    /// of its own type.
    increment: u32,
    /// The bound's source.
    len: u32,
}

/// One body's shapes for the loop proofs: its blocks, dominance and loop
/// forest, stores, which locals live in storage, and the type facts.
struct Lists<'a> {
    facts: &'a BodyFacts,
    b: &'a Body,
    topo: &'a Topology,
    nest: &'a Nest,
    cx: &'a dyn Cx,
    /// Whether a local lives in a cell or slot, where a call may reach it.
    cell: &'a dyn Fn(usize) -> bool,
    sets: &'a Sets,
}

/// What each pass of a prove run reads of a body: its blocks, loop
/// forest, stores and the sub-bodies with an await. A splice makes it
/// stale, so each pass builds its own.
struct BodyFacts {
    topo: Topology,
    nest: Nest,
    sets: Sets,
    awaits: Vec<bool>,
    counters: std::cell::OnceCell<induction::Counters>,
    conditions: Conditions,
}

type Edge = (u32, bool);

/// The leading comparison implied by each boolean outcome. Like LLVM's
/// `IndVarSimplify`, reason from the edge the loop follows. True `a && b`
/// implies `a`, false `a || b` implies `!a`. Memoize each traversed edge
/// once per body. A shared condition of arbitrary depth costs O(depth +
/// queries) expected work, without recursion or a depth limit.
#[derive(Default)]
struct Conditions(std::cell::RefCell<hd_base::HashMap<Edge, Edge>>);

impl Conditions {
    fn strict(&self, b: &Body, edge: Edge) -> Option<[u32; 2]> {
        let (_, pair, 1) = ordered_bound(b, self.implied(b, edge))? else {
            return None;
        };
        Some(pair)
    }

    fn implied(&self, b: &Body, mut edge: Edge) -> Edge {
        let mut path = Vec::new();
        while let Some(row) = Ref(edge.0).as_inst() {
            let i = row.0 as usize;
            scans(1);
            let [a, w] = b.data[i];
            let next = match b.tags[i] {
                Tag::And if edge.1 => (a, true),
                Tag::Or if !edge.1 => (a, false),
                Tag::Prim if PrimOp::from_u32(a) == Some(PrimOp::Not) => {
                    let &[inner] = b.record(w) else { break };
                    (inner, !edge.1)
                }
                _ => break,
            };
            if let Some(&known) = self.0.borrow().get(&edge) {
                edge = known;
                break;
            }
            path.push(edge);
            edge = next;
        }
        for item in path {
            self.0.borrow_mut().insert(item, edge);
        }
        edge
    }
}

/// Return the comparison, ordered operands and guaranteed gap (0 or 1).
/// Callers require integer operands before using this fact.
fn ordered_bound(b: &Body, (condition, outcome): Edge) -> Option<(u32, [u32; 2], u64)> {
    let at = Ref(condition).as_inst()?.0 as usize;
    if b.tags[at] != Tag::Prim {
        return None;
    }
    let op = PrimOp::from_u32(b.data[at][0])?;
    let &[a, z] = b.record(b.data[at][1]) else {
        return None;
    };
    match (op, outcome) {
        (PrimOp::Lt, true) | (PrimOp::Ge, false) => Some((condition, [a, z], 1)),
        (PrimOp::Gt, true) | (PrimOp::Le, false) => Some((condition, [z, a], 1)),
        (PrimOp::Le, true) | (PrimOp::Gt, false) => Some((condition, [a, z], 0)),
        (PrimOp::Ge, true) | (PrimOp::Lt, false) => Some((condition, [z, a], 0)),
        _ => None,
    }
}

// Folding keeps a constant if for the backend. Its selected block is
// unconditional just like a scope, even if it ends with a transfer.
fn selected_arm(b: &Body, i: usize) -> Option<u32> {
    let [cond, arms] = b.data[i];
    if b.tags[i] != Tag::If || cond & Ref::CONST_BIT == 0 {
        return None;
    }
    let &(Ty::BOOL, bit @ 0..=1) = b.consts.get((cond & !Ref::CONST_BIT) as usize)? else {
        return None;
    };
    b.record(arms)
        .get(usize::from(bit == 0))
        .copied()
        .filter(|&arm| arm != NONE)
}

/// A comparison reached on entry, including through scopes left by
/// inlining. Every statement before the test must fall through or trap.
/// In particular a break to a surrounding scope could bypass the test.
/// Only descend through the leading scopes: each statement belongs to at
/// most one loop prefix, and there is no stack proportional to nesting.
fn induction_guard(
    b: &Body,
    l: u32,
    conditions: &Conditions,
) -> Option<(u32, [u32; 2], bool, u32)> {
    let (test, first, target) = loop_guard(b, l)?;
    let pair = conditions.strict(b, (b.data[test as usize][0], !first))?;
    Some((test, pair, first, target))
}

fn loop_guard(b: &Body, l: u32) -> Option<(u32, bool, u32)> {
    if let Some((test, _, [first, second])) = hd_tir::own::loop_test(b, l)
        && first != second
        // A literal outer branch may wrap the actual induction test.
        // Follow its selected arm in the same prefix walk as a scope.
        && selected_arm(b, test as usize).is_none()
    {
        return Some((test, first, l));
    }
    let mut block = b.data[l as usize][0];
    'prefix: loop {
        for &x in b.record(b.data[block as usize][0]) {
            scans(1);
            let [a, w] = b.data[x as usize];
            match b.tags[x as usize] {
                // A store falls through. Its value still participates in the
                // same place census that rules out clobbered inductions.
                Tag::Store | Tag::Block | Tag::Read | Tag::Coerce | Tag::Prim => {}
                Tag::Scope if b.record(w).is_empty() => {
                    block = a;
                    continue 'prefix;
                }
                Tag::If => {
                    if let Some(arm) = selected_arm(b, x as usize) {
                        block = arm;
                        continue 'prefix;
                    }
                    let arms = b.record(w);
                    let exits = |arm: usize| {
                        let &blk = arms.get(arm).filter(|&&v| v != NONE)?;
                        let &[exit] = b.record(b.data[blk as usize][0]) else {
                            return None;
                        };
                        (b.tags[exit as usize] == Tag::Break)
                            .then(|| b.label_inst[b.data[exit as usize][0] as usize])
                    };
                    let (first, target) = match (exits(0), exits(1)) {
                        (Some(target), None) => (true, target),
                        (None, Some(target)) => (false, target),
                        _ => return None,
                    };
                    return Some((x, first, target));
                }
                _ => return None,
            }
        }
        return None;
    }
}

impl BodyFacts {
    fn new(b: &Body) -> Self {
        let topo = Topology::new(b);
        let (nest, sets) = (Nest::new(b, &topo), Sets::new(b));
        scans(2 * b.len());
        let mut awaits = vec![false; b.sub_root.len()];
        for i in (0..b.len()).filter(|&i| b.tags[i].is_await()) {
            awaits[topo.sub[i] as usize] = true;
        }
        Self {
            topo,
            nest,
            sets,
            awaits,
            counters: std::cell::OnceCell::new(),
            conditions: Conditions::default(),
        }
    }

    fn lists<'a>(
        &'a self,
        b: &'a Body,
        cx: &'a dyn Cx,
        cell: &'a dyn Fn(usize) -> bool,
    ) -> Lists<'a> {
        let (topo, nest, sets) = (&self.topo, &self.nest, &self.sets);
        Lists {
            facts: self,
            b,
            topo,
            nest,
            cx,
            cell,
            sets,
        }
    }
}

/// Whether `t` is a counted pointer, `*T`: the one kind whose loans the
/// run time checks at each access through another pointer
/// (`ref.excl.alias.counted-access`). A local reference's are static.
fn counted_pointer(cx: &dyn Cx, t: Ty) -> bool {
    cx.ref_target(t).is_some() && !cx.shared_ref(t) && !cx.mutable_ref(t)
}

/// A new local of type `ty` named `name`, at syntax `syn`, that a pass
/// stores and reads.
fn new_local(b: &mut Body, ty: Ty, name: hd_base::Symbol, syn: hd_base::NodeIdx) -> u32 {
    b.local_ty.push(ty);
    b.local_name.push(name);
    b.local_syn.push(syn);
    b.local_flags
        .push(local_flags::ASSIGNED | local_flags::READ);
    hd_tir::ir::u32_of(b.local_ty.len() - 1)
}

/// Whether local `local` of sub-body `sub` lives in a cell or slot.
fn stored(b: &Body, sub: u32, local: usize) -> bool {
    b.storage
        .binary_search_by(|&(s, x, _)| (s.idx(), x.idx()).cmp(&(sub as usize, local)))
        .is_ok()
}

/// Each comparison's negation, on `usize` operands.
const NEGATION: [(PrimOp, PrimOp); 6] = [
    (PrimOp::Lt, PrimOp::Ge),
    (PrimOp::Le, PrimOp::Gt),
    (PrimOp::Gt, PrimOp::Le),
    (PrimOp::Ge, PrimOp::Lt),
    (PrimOp::Eq, PrimOp::Ne),
    (PrimOp::Ne, PrimOp::Eq),
];

fn usize_ty() -> Ty {
    Ty::prim(Prim::Usize)
}

/// The local that value `r` reads when it is a plain local read.
#[must_use]
pub fn read_local(b: &Body, r: u32) -> Option<usize> {
    let i = Ref(r).as_inst()?.0 as usize;
    (i < b.len())
        .then(|| b.local_read(i))
        .flatten()
        .map(hd_base::LocalId::idx)
}

impl Lists<'_> {
    fn dominates(&self, d: u32, j: u32) -> bool {
        self.nest.dominates(self.topo, d, j)
    }

    fn in_loop(&self, i: u32, l: u32) -> bool {
        self.nest.in_loop(i, l)
    }

    /// The instructions of `marked` in loop `l`'s body, in index order
    /// ([`Nest::loop_members`]).
    fn loop_members(&self, l: u32, marked: &[(u32, u32)]) -> Vec<u32> {
        let out = self.nest.loop_members(l, marked);
        scans(out.len());
        out
    }

    /// Loop `l`'s vector accesses, in index order: the
    /// body's are listed once in preorder, and a loop's are a slice of
    /// them, so a nest asks each loop only for its accesses, not every
    /// instruction below it.
    fn loop_accesses(&self, l: u32) -> Vec<u32> {
        let (b, nest) = (self.b, self.nest);
        let marked = self.sets.accesses.get_or_init(|| {
            let mut marked: Vec<(u32, u32)> = (0..b.len())
                .filter(|&x| b.tags[x] == Tag::Vector)
                .map(|x| (nest.entry(hd_tir::ir::u32_of(x)), hd_tir::ir::u32_of(x)))
                .filter(|&(e, _)| e != NONE)
                .collect();
            marked.sort_stable();
            scans(b.len());
            marked
        });
        self.loop_members(l, marked)
    }

    fn ty_of(&self, r: u32) -> Ty {
        if r == NONE {
            return Ty::VOID;
        }
        self.b.value_ty(r).unwrap_or(Ty::POISON)
    }

    /// The value of `usize` constant `r`.
    fn const_usize(&self, r: u32) -> Option<u64> {
        if r == NONE || Ref(r).as_inst().is_some() {
            return None;
        }
        let (ty, bits) = self.b.consts[(r & !Ref::CONST_BIT) as usize];
        (ty == usize_ty()).then_some(bits & 0xffff_ffff)
    }

    /// Whether `r` is a `tag` instruction of operation word `op`; a
    /// `Prim`'s, past the bits a proof sets ([`PrimOp::from_u32`]).
    fn is_op(&self, r: u32, tag: Tag, op: u32) -> bool {
        if Ref(r).as_inst().is_none() || self.b.tags[r as usize] != tag {
            return false;
        }
        let word = self.b.data[r as usize][0];
        if tag == Tag::Prim {
            PrimOp::from_u32(word).is_some_and(|w| w as u32 == op)
        } else {
            word == op
        }
    }

    /// Whether read `i` projects a struct or newtype field of a value.
    fn field_read(&self, i: usize) -> bool {
        matches!(self.b.read_step(i), Some((base, Step::Field(_))) if !self.cx.tuple(self.ty_of(base)))
    }

    fn scalar_loop_test(&self, i: u32, budget: &mut usize) -> bool {
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        let b = self.b;
        let [a, w] = b.data[i as usize];
        if self.cx.tracked(b.ty[i as usize]) {
            return false;
        }
        match b.tags[i as usize] {
            Tag::Read if let Some(l) = b.local_read(i as usize) => !(self.cell)(l.idx()),
            Tag::Read => self.field_read(i as usize),
            Tag::Prim | Tag::Coerce => true,
            // A string's byte length, as an inlined `text.len()`: its
            // scope's block, a statement before it, ends in a `Break` to
            // itself.
            Tag::Call => self.intrinsic(i).as_deref() == Some("bytes_len"),
            Tag::Scope => b.wrapper_value(i as usize).is_some(),
            Tag::Break => b.label_inst.get(a as usize) == Some(&self.topo.blk[i as usize]),
            Tag::And | Tag::Or => self.scalar_loop_test(w, budget),
            Tag::Block => b
                .record(a)
                .iter()
                .filter(|&&x| b.tags[x as usize] != Tag::Block)
                .all(|&x| self.scalar_loop_test(x, budget)),
            _ => false,
        }
    }

    /// A canonical loop test, before its body: the `If` after a scalar
    /// prefix one of whose branches only breaks out of the loop, and
    /// whether that branch is the first.
    fn loop_guard(&self, l: u32) -> Option<(u32, bool)> {
        let (test, prefix, [first, second]) = hd_tir::own::loop_test(self.b, l)?;
        let mut budget = self.b.len();
        let scalar = hd_tir::own::loop_statements(self.b, l)
            .take(prefix)
            .all(|x| self.scalar_loop_test(x, &mut budget));
        (first != second && scalar).then_some((test, first))
    }

    /// Follow immutable scalar aliases and fields of a just-built struct.
    /// A changed or addressable binding never supplies a fact.
    fn source(&self, mut r: u32) -> u32 {
        let b = self.b;
        for _ in 0..32 {
            let Some(i) = Ref(r).as_inst() else { break };
            let i = i.0 as usize;
            let [a, w] = b.data[i];
            match b.tags[i] {
                Tag::Read
                    if let Some(l) = read_local(b, r)
                        && !(self.cell)(l)
                        && b.local_flags[l]
                            & (local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED)
                            == 0 =>
                {
                    let [(set, value)] = &self.sets.stores[l] else {
                        break;
                    };
                    if !self.dominates(*set, r) {
                        break;
                    }
                    r = *value;
                }
                Tag::Coerce if b.record(w).first() == Some(&(Coercion::Identity as u32)) => r = a,
                // An inlined call's value: its scope's one way out.
                Tag::Scope
                    if let Some(v) = b.wrapper_value(i)
                        && self.sets.breaks.get(a as usize) == Some(&1) =>
                {
                    r = v;
                }
                Tag::Read
                    if self.field_read(i)
                        && let Some((from, Step::Field(k))) = b.read_step(i) =>
                {
                    let Some(bi) = Ref(self.source(from)).as_inst() else {
                        break;
                    };
                    if b.tags[bi.0 as usize] != Tag::NewStruct {
                        break;
                    }
                    let Some(&value) = b.record(b.data[bi.0 as usize][1]).get(k as usize) else {
                        break;
                    };
                    r = value;
                }
                _ => break,
            }
        }
        r
    }

    /// A guard comparing indexes needs a stable length or a load
    /// available on this iteration. Sign proofs do not require that.
    fn induction(&self, l: u32) -> Option<Induction> {
        let ind = self.facts.induction_of(self.b, l)?;
        if self.ty_of(ind.len) != usize_ty()
            || matches!(ind.current, Counter::Local(k) if (self.cell)(k))
        {
            return None;
        }
        let len = ind.len;
        (Ref(len).as_inst().is_none()
            || self.computed_before(len, l)
            || self.computed_before(len, ind.test))
        .then_some(ind)
    }

    /// Whether value `v` is computed on every path to `j` before it: it
    /// dominates `j`, or it is the one way out of an inlined call's
    /// scope that does, as `n` in `for i in 0..xs.len()`.
    fn computed_before(&self, v: u32, j: u32) -> bool {
        let b = self.b;
        let mut v = v;
        for _ in 0..8 {
            if self.dominates(v, j) {
                return true;
            }
            let blk = self.topo.blk[v as usize];
            let s = blk.wrapping_add(1) as usize;
            if blk == NONE
                || b.tags.get(s) != Some(&Tag::Scope)
                || b.data[s][0] != blk
                || b.wrapper_value(s) != Some(v)
                || self.sets.breaks.get(blk as usize) != Some(&1)
            {
                return false;
            }
            v = hd_tir::ir::u32_of(s);
        }
        false
    }

    /// A strict entry comparison can leave an enclosing scope. Its
    /// successful edge still dominates later siblings inside that scope:
    /// `induction_guard` follows only a single-entry prefix and the failing
    /// arm contains only its exit. Never extend the fact past the join.
    fn guarded_by(&self, ind: &Induction, at: u32) -> bool {
        let Some(exit) = ind.exit_block else {
            return self.after_test(ind.test, ind.outcome, at);
        };
        let pos = self.nest.entry(at);
        self.nest.entry(exit) < pos
            && pos <= self.nest.exit(exit)
            && (self.nest.exit(ind.test) < pos || self.after_test(ind.test, ind.outcome, at))
    }

    /// Whether `index` is induction `ind`'s value where `x` reads it:
    /// read after the test and before the step.
    fn induction_index(&self, ind: &Induction, index: u32) -> bool {
        // Follow the saved value to the read before the update.
        // A fresh read after that store can no longer use the guard.
        let counters = self.facts.counters(self.b);
        let read = counters.source(index);
        counters.place(self.b, read) == Some(ind.current)
            && self.dominates(ind.cond, read)
            && self.dominates(read, ind.step)
    }

    /// Whether `usize` local `l` changes only by its own stores.
    fn plain_index_local(&self, l: usize) -> bool {
        !(self.cell)(l)
            && self.b.local_flags[l] & (local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED) == 0
            && !self.sets.referenced[l]
    }

    /// Whether instruction `x` runs only on the continuing edge of the loop test.
    fn after_test(&self, test: u32, outcome: bool, x: u32) -> bool {
        let go_on = self
            .b
            .record(self.b.data[test as usize][1])
            .get(usize::from(!outcome))
            .copied();
        self.dominates(test, x)
            || go_on.is_some_and(|arm| arm != NONE && self.nest.child_above(arm, x).is_some())
    }

    /// The operand that `Prim` condition `c` shows above zero when it
    /// comes out `outcome`, on `usize`: `a < n` puts `n` above `a`, so
    /// above zero, and `n != 0` and `n >= 1` do directly; a failed
    /// comparison is its negation, as is `!c`.
    fn positive_operand(&self, c: u32, outcome: bool) -> Option<u32> {
        let b = self.b;
        let (c, outcome) = self.facts.conditions.implied(b, (c, outcome));
        let at = Ref(c).as_inst()?.0 as usize;
        if b.tags[at] != Tag::Prim {
            return None;
        }
        let op = PrimOp::from_u32(b.data[at][0])?;
        let &[x, y] = b.record(b.data[at][1]) else {
            return None;
        };
        if self.ty_of(x) != usize_ty() {
            return None;
        }
        // On `usize` operands every `bool` operation is a comparison.
        let op = if outcome {
            op
        } else {
            NEGATION.iter().find(|(o, _)| *o == op)?.1
        };
        let at_least_one = |r: u32| self.const_usize(r).is_some_and(|k| k >= 1);
        match op {
            PrimOp::Lt => Some(y),
            PrimOp::Gt => Some(x),
            PrimOp::Le if at_least_one(x) => Some(y),
            PrimOp::Ge if at_least_one(y) => Some(x),
            PrimOp::Ne if self.const_usize(y) == Some(0) => Some(x),
            PrimOp::Ne if self.const_usize(x) == Some(0) => Some(y),
            PrimOp::Eq if at_least_one(y) => Some(x),
            PrimOp::Eq if at_least_one(x) => Some(y),
            _ => None,
        }
    }

    /// The intrinsic call `s` makes, if it calls one.
    fn intrinsic(&self, s: u32) -> Option<String> {
        let b = self.b;
        (b.tags[s as usize] == Tag::Call)
            .then(|| b.callee(s as usize))
            .flatten()
            .and_then(|c| self.cx.intrinsic(&c))
    }

    /// Whether instruction `s` calls the panic intrinsic.
    fn calls_panic(&self, s: u32) -> bool {
        self.intrinsic(s).as_deref() == Some("panic")
    }

    /// The `x` of instruction `v` when it is `x - 1`, or
    /// `x.wrapping_sub(1)`, which is the same subtraction in a release
    /// build.
    fn minus_one_of(&self, v: u32) -> Option<u32> {
        let b = self.b;
        let i = Ref(v).as_inst()?.0 as usize;
        let [r, one] = match b.tags[i] {
            Tag::Prim if PrimOp::from_u32(b.data[i][0]) == Some(PrimOp::Sub) => {
                *b.record(b.data[i][1]).first_chunk::<2>()?
            }
            // A call's record ends with three words past its arguments.
            Tag::Call if self.intrinsic(v).as_deref() == Some("int_wrapping_sub") => {
                *b.record(b.data[i][1]).first_chunk::<2>()?
            }
            _ => return None,
        };
        (self.const_usize(one) == Some(1)).then_some(r)
    }
}

/// A local's two stores (`Sets::sets`), the one `in_loop` rejects first:
/// an induction variable's start and step, when it has exactly two.
fn init_and_step(
    stores: &[(u32, u32)],
    in_loop: impl FnOnce(u32) -> bool,
) -> Option<[(u32, u32); 2]> {
    let [a, c] = stores else { return None };
    Some(if in_loop(a.0) { [*c, *a] } else { [*a, *c] })
}

thread_local! {
    static SCANS: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Counts, on this thread while `run` runs, the instructions the loop
/// proofs list: each body's tree and stores once, and each loop's or run
/// of statements' instructions they ask for.
pub fn count_scans<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&SCANS, run)
}

fn scans(n: usize) {
    hd_base::work::add(hd_base::work::Counter::LoopScans, n as u64);
    hd_base::work::tally(&SCANS, n);
}

#[cfg(test)]
mod parameter_alias_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{BodyKind, Place, PlaceRoot, Providers, ReadMode, TirBuilder, VecOp};

    const LIST: Ty = Ty(9000);
    const REF_LIST: Ty = Ty(9001);
    const RECORD: Ty = Ty(9002);
    /// A `Simd` of 8 lanes ([`Facts::vector_lanes`]).
    const VECTOR: Ty = Ty(9004);
    const AT: NodeIdx = NodeIdx::NONE;
    pub(super) struct Facts;
    impl Cx for Facts {
        fn target(&self) -> hd_base::WasmTarget {
            hd_base::WasmTarget::Wasm32
        }
        fn tracked(&self, ty: Ty) -> bool {
            ty == LIST || ty == REF_LIST
        }
        fn load_name(&self) -> Symbol {
            Symbol::NONE
        }
        fn tuple(&self, _: Ty) -> bool {
            false
        }
        fn ref_target(&self, ty: Ty) -> Option<(Ty, bool)> {
            match ty {
                REF_LIST => Some((LIST, false)),
                _ => None,
            }
        }
        fn intrinsic(&self, callee: &Callee) -> Option<String> {
            match callee {
                Callee::Item { def, .. } => match def.raw() {
                    2 => Some("panic".into()),
                    3 => Some("int_wrapping_sub".into()),
                    4 => Some("bytes_len".into()),
                    _ => None,
                },
                Callee::TraitMethod { .. } => None,
            }
        }
        fn call_writes(&self, _: &Callee) -> bool {
            true
        }
        fn vector_lanes(&self, ty: Ty) -> Option<u32> {
            (ty == VECTOR).then_some(8)
        }
    }
    fn inspect<R>(
        body: &Body,
        cell: &dyn Fn(usize) -> bool,
        run: impl FnOnce(&Lists<'_>) -> R,
    ) -> R {
        run(&BodyFacts::new(body).lists(body, &Facts, cell))
    }

    #[test]
    fn strict_entry_test_follows_only_unconditional_scope_prefixes() {
        for (depth, selected) in [(0, None), (12, Some(true)), (120, Some(false))] {
            for (op, first, pass) in [
                (PrimOp::Lt, false, true),
                (PrimOp::Ge, true, true),
                (PrimOp::Le, false, false),
                (PrimOp::Ge, false, false),
            ] {
                let mut b = build();
                let root = b.open_block();
                let lp = b.open_loop();
                let block = b.open_block();
                let scopes: Vec<_> = (0..depth)
                    .map(|_| (b.open_scope(), b.open_block()))
                    .collect();
                let inner_arm = selected.map(|_| b.open_block());
                let counter = local(&mut b, usize_ty());
                let current = b.get(counter, ReadMode::Copy, usize_ty(), AT);
                let end = b.const_value(usize_ty(), 8);
                let compare = b.prim(op as u32, &[current, end], Ty::BOOL, AT);
                let test = branch(&mut b, lp.0.raw(), compare, first);
                if let (Some(inner), Some(taken)) = (inner_arm, selected) {
                    let arm = b.close_block(inner, None, Ty::VOID, AT);
                    let empty = b.open_block();
                    let empty = b.close_block(empty, None, Ty::VOID, AT);
                    let arms = b.refs_record(&if taken { [arm, empty] } else { [empty, arm] });
                    let known = b.const_value(Ty::BOOL, u64::from(taken));
                    b.emit(Tag::If, known.0, arms, Ty::VOID, AT);
                }
                for (scope, inner) in scopes.into_iter().rev() {
                    let suite = b.close_block(inner, None, Ty::VOID, AT);
                    b.close_scope(scope, suite, Ty::VOID, AT);
                }
                let block = b.close_block(block, None, Ty::VOID, AT);
                let l = b.close_loop(lp, block, Ty::VOID, AT);
                let root = b.close_block(root, None, Ty::VOID, AT);
                let body = finish(b, root);
                let (guard, cost) =
                    count_scans(|| induction_guard(&body, l.0, &Conditions::default()));
                assert_eq!(
                    guard,
                    pass.then_some((test.0, [current.0, end.0], first, l.0))
                );
                assert!(cost <= body.len() as u64 + 1);
            }
        }
    }

    #[test]
    fn induction_comparisons_follow_the_continuing_edge() {
        let mut b = build();
        let root = b.open_block();
        let a = b.const_value(usize_ty(), 0);
        let z = b.const_value(usize_ty(), 7);
        let mut cases = Vec::new();
        for (op, args, outcome, ordered) in [
            (PrimOp::Lt, [a, z], true, true),
            (PrimOp::Ge, [a, z], false, true),
            (PrimOp::Gt, [z, a], true, true),
            (PrimOp::Le, [z, a], false, true),
            (PrimOp::Le, [a, z], true, false),
            (PrimOp::Ge, [a, z], true, false),
            (PrimOp::Eq, [a, z], true, false),
            (PrimOp::Ne, [a, z], false, false),
        ] {
            let comparison = b.prim(op as u32, &args, Ty::BOOL, AT);
            cases.push((comparison, outcome, ordered));
            let negated = b.prim(PrimOp::Not as u32, &[comparison], Ty::BOOL, AT);
            cases.push((negated, !outcome, ordered));
        }
        let root = b.close_block(root, None, Ty::VOID, AT);
        let body = finish(b, root);
        inspect(&body, &|_| false, |facts| {
            for (condition, outcome, ordered) in cases {
                assert_eq!(
                    facts
                        .facts
                        .conditions
                        .strict(facts.b, (condition.0, outcome)),
                    ordered.then_some([a.0, z.0]),
                );
            }
        });
    }

    #[test]
    fn shared_boolean_operands_expand_once_per_edge() {
        for (tag, outcome) in [(Tag::And, true), (Tag::Or, false)] {
            for depth in [1, 16, 1024] {
                let mut b = build();
                let root = b.open_block();
                let leaf = b.const_value(Ty::BOOL, u64::from(outcome));
                let mut value = leaf;
                for _ in 0..depth {
                    let rhs = b.open_block();
                    let rhs = b.close_block(rhs, Some(value), Ty::BOOL, AT);
                    value = b.emit(tag, value.0, rhs.0, Ty::BOOL, AT);
                }
                let root = b.close_block(root, None, Ty::VOID, AT);
                let body = finish(b, root);
                let (terms, cost) =
                    count_scans(|| table::terms(&body, value.0, outcome).collect::<Vec<_>>());
                assert_eq!(terms, [leaf.0]);
                assert_eq!(cost, 2 * depth + 1);
            }
        }
    }

    #[test]
    fn induction_polarity_work_is_linear_at_width_and_depth() {
        for width in [100, 1000] {
            for depth in [0, 20, 40] {
                let mut b = build();
                let root = b.open_block();
                let a = b.const_value(usize_ty(), 0);
                let z = b.const_value(usize_ty(), 7);
                let mut conditions = Vec::new();
                for _ in 0..width {
                    let mut condition = b.prim(PrimOp::Lt as u32, &[a, z], Ty::BOOL, AT);
                    for _ in 0..depth {
                        condition = b.prim(PrimOp::Not as u32, &[condition], Ty::BOOL, AT);
                    }
                    conditions.push(condition);
                }
                let root = b.close_block(root, None, Ty::VOID, AT);
                let body = finish(b, root);
                inspect(&body, &|_| false, |facts| {
                    let ((), work) = count_scans(|| {
                        for condition in conditions {
                            for _ in 0..2 {
                                assert_eq!(
                                    facts.facts.conditions.strict(facts.b, (condition.0, true)),
                                    Some([a.0, z.0]),
                                );
                            }
                        }
                    });
                    assert_eq!(work, width * (depth + 2));
                });
            }
        }
    }
    pub(super) fn build() -> TirBuilder {
        TirBuilder::new(DefId::from_raw(1), BodyKind::Fn)
    }
    pub(super) fn local(b: &mut TirBuilder, ty: Ty) -> hd_base::LocalId {
        b.local(ty, Symbol::NONE, local_flags::PARAM, AT)
    }
    pub(super) fn finish(b: TirBuilder, root: Ref) -> Body {
        b.finish_tolerating(root, &[], &[22])
            .expect("structural TIR")
    }
    pub(super) fn read(b: &mut TirBuilder, root: PlaceRoot, proj: Vec<Proj>, ty: Ty) -> Ref {
        let word = b.place(&Place { root, proj });
        b.emit(Tag::Read, word, ReadMode::Use as u32, ty, AT)
    }
    pub(super) fn call(b: &mut TirBuilder, def: u32, args: &[Ref], ty: Ty) -> Ref {
        b.call(
            &Callee::Item {
                def: DefId::from_raw(def),
                targs: hd_types::TyList::EMPTY,
            },
            args,
            Providers::None,
            ty,
            AT,
        )
    }

    #[test]
    fn emptied_places_overlap_by_prefix_and_only_distinct_fields_are_apart() {
        for moving in [false, true] {
            let mut b = build();
            let root = b.open_block();
            let cases = [
                (vec![Proj::Field(0)], vec![], true),
                (
                    vec![Proj::Field(0), Proj::Field(1)],
                    vec![Proj::Field(0)],
                    true,
                ),
                (
                    vec![Proj::Field(0)],
                    vec![Proj::Field(0), Proj::Field(1)],
                    true,
                ),
                (vec![Proj::Field(0)], vec![Proj::Field(0)], true),
                (vec![Proj::Field(0)], vec![Proj::Field(1)], false),
                (
                    vec![Proj::Deref, Proj::Field(0)],
                    vec![Proj::Deref, Proj::Field(1)],
                    false,
                ),
            ];
            let mut queries = Vec::new();
            for (emptied, key, overlaps) in cases {
                let local = local(&mut b, RECORD);
                let place = b.place(&Place {
                    root: PlaceRoot::Local(local),
                    proj: emptied,
                });
                let empty = if moving {
                    b.emit(Tag::Read, place, ReadMode::Move as u32, Ty::I32, AT)
                } else {
                    b.emit(Tag::Drop, place, NONE, Ty::VOID, AT)
                };
                queries.push((local.idx(), empty.0, key, overlaps));
            }
            let root = b.close_block(root, None, Ty::VOID, AT);
            let body = finish(b, root);
            let sets = Sets::new(&body);
            for (local, empty, key, overlaps) in queries {
                let inspected = std::cell::Cell::new(0);
                let projection = || {
                    inspected.set(inspected.get() + 1);
                    key.clone()
                };
                assert_eq!(
                    sets.emptied(&body, local, empty, empty, projection),
                    overlaps
                );
                assert_eq!(
                    inspected.get(),
                    1,
                    "one projection query at an inclusive empty point"
                );
                inspected.set(0);
                assert!(!sets.emptied(&body, local, empty + 1, empty + 1, projection));
                assert_eq!(
                    inspected.get(),
                    0,
                    "a later interval does not inspect the projection"
                );
            }
        }
    }

    #[test]
    fn scalar_aliases_keep_identity_coercions_and_known_constructor_fields_only() {
        let mut b = build();
        let root = b.open_block();
        let one = b.const_value(usize_ty(), 1);
        let scalar = b.coerce(Coercion::Identity, NONE, one, usize_ty(), AT);
        let fields = b.refs_record(&[scalar]);
        let made = b.emit(Tag::NewStruct, NONE, fields, RECORD, AT);
        let known = read(
            &mut b,
            PlaceRoot::Value(made),
            vec![Proj::Field(0)],
            usize_ty(),
        );
        let missing = read(
            &mut b,
            PlaceRoot::Value(made),
            vec![Proj::Field(3)],
            usize_ty(),
        );
        let opaque = call(&mut b, 4, &[], RECORD);
        let unknown = read(
            &mut b,
            PlaceRoot::Value(opaque),
            vec![Proj::Field(0)],
            usize_ty(),
        );
        // A partially built TIR place must not invent a constructor for a constant.
        let not_a_record = read(
            &mut b,
            PlaceRoot::Value(one),
            vec![Proj::Field(0)],
            usize_ty(),
        );
        let root = b.close_block(root, None, Ty::VOID, AT);
        let body = finish(b, root);
        inspect(&body, &|_| false, |facts| {
            assert_eq!(facts.source(scalar.0), one.0);
            assert_eq!(facts.source(known.0), one.0);
            assert_eq!(facts.source(missing.0), missing.0);
            assert_eq!(facts.source(unknown.0), unknown.0);
            assert_eq!(facts.source(not_a_record.0), not_a_record.0);
        });
    }

    #[test]
    fn positive_comparisons_handle_both_outcomes_and_refuse_unknown_predicates() {
        let mut b = build();
        let root = b.open_block();
        let number = local(&mut b, usize_ty());
        let x = b.get(number, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
        let zero = b.const_value(usize_ty(), 0);
        let one = b.const_value(usize_ty(), 1);
        let mut cases = Vec::new();
        for (op, args, outcome, want) in [
            (PrimOp::Lt, [zero, x], true, Some(x.0)),
            (PrimOp::Gt, [x, zero], true, Some(x.0)),
            (PrimOp::Le, [one, x], true, Some(x.0)),
            (PrimOp::Ge, [x, one], true, Some(x.0)),
            (PrimOp::Ne, [x, zero], true, Some(x.0)),
            (PrimOp::Ne, [zero, x], true, Some(x.0)),
            (PrimOp::Eq, [x, one], true, Some(x.0)),
            (PrimOp::Eq, [one, x], true, Some(x.0)),
            (PrimOp::Le, [x, zero], false, Some(x.0)),
            (PrimOp::Lt, [x, zero], true, Some(zero.0)),
            (PrimOp::Eq, [x, zero], true, None),
            (PrimOp::Add, [x, one], false, None),
        ] {
            cases.push((b.prim(op as u32, &args, Ty::BOOL, AT), outcome, want));
        }
        let comparison = b.prim(PrimOp::Le as u32, &[x, zero], Ty::BOOL, AT);
        let negated = b.prim(PrimOp::Not as u32, &[comparison], Ty::BOOL, AT);
        cases.push((negated, true, Some(x.0)));
        let signed = b.const_value(Ty::I32, 1);
        cases.push((
            b.prim(PrimOp::Gt as u32, &[signed, signed], Ty::BOOL, AT),
            true,
            None,
        ));
        cases.push((call(&mut b, 4, &[], Ty::BOOL), true, None));
        cases.push((b.prim(PrimOp::Neg as u32, &[x], usize_ty(), AT), true, None));
        let root = b.close_block(root, None, Ty::VOID, AT);
        let body = finish(b, root);
        inspect(&body, &|_| false, |facts| {
            for (condition, outcome, want) in cases {
                assert_eq!(facts.positive_operand(condition.0, outcome), want);
            }
            assert_eq!(facts.positive_operand(one.0, true), None);
        });
    }

    pub(super) fn test_branch(b: &mut TirBuilder, label: u32, condition: Ref) -> Ref {
        branch(b, label, condition, false)
    }

    fn branch(b: &mut TirBuilder, label: u32, condition: Ref, exits_on_true: bool) -> Ref {
        let yes = b.open_block();
        let yes = b.close_block(yes, None, Ty::VOID, AT);
        let no = b.open_block();
        b.emit(Tag::Break, label, NONE, Ty::NEVER, AT);
        let no = b.close_block(no, None, Ty::NEVER, AT);
        let arms = b.refs_record(&if exits_on_true { [no, yes] } else { [yes, no] });
        b.emit(Tag::If, condition.0, arms, Ty::VOID, AT)
    }

    /// `k` loops after one another over a reference `xs`, each `for i in
    /// 0..n` with `n` loaded from `*xs .0` before it, whose body loads
    /// `*xs .0` and `*xs .1` and guards `i >= *xs .0` with a panic.
    fn read_only_loops(k: usize) -> Body {
        read_only_loops_with_base(k, false, false)
    }

    fn read_only_loops_with_base(k: usize, identity: bool, conditional: bool) -> Body {
        read_only_loops_with_polarity(k, identity, conditional, false)
    }

    fn read_only_loops_with_polarity(
        k: usize,
        identity: bool,
        conditional: bool,
        exits_on_true: bool,
    ) -> Body {
        let mut b = build();
        let root = b.open_block();
        let xs = if conditional {
            let xs = b.local(REF_LIST, Symbol::NONE, 0, AT);
            let flag = local(&mut b, Ty::BOOL);
            let condition = b.get(flag, hd_tir::ir::ReadMode::Copy, Ty::BOOL, AT);
            let mut branches = Vec::new();
            for _ in 0..2 {
                let source = local(&mut b, REF_LIST);
                let branch = b.open_block();
                let source = b.get(source, hd_tir::ir::ReadMode::Copy, REF_LIST, AT);
                b.set(xs, source, AT);
                branches.push(b.close_block(branch, None, Ty::VOID, AT));
            }
            let arms = b.refs_record(&branches);
            b.emit(Tag::If, condition.0, arms, Ty::VOID, AT);
            xs
        } else {
            local(&mut b, REF_LIST)
        };
        let converted = if identity {
            let source = b.get(xs, hd_tir::ir::ReadMode::Copy, REF_LIST, AT);
            Some(b.coerce(Coercion::Identity, NONE, source, REF_LIST, AT))
        } else {
            None
        };
        let zero = b.const_value(usize_ty(), 0);
        let one = b.const_value(usize_ty(), 1);
        let load = |b: &mut TirBuilder, field: u32| {
            let word = b.place(&Place {
                root: converted.map_or(PlaceRoot::Local(xs), PlaceRoot::Value),
                proj: vec![Proj::Deref, Proj::Field(field)],
            });
            b.emit(Tag::Read, word, ReadMode::Copy as u32, usize_ty(), AT)
        };
        for _ in 0..k {
            let index = b.local(usize_ty(), Symbol::NONE, 0, AT);
            let bound = b.local(usize_ty(), Symbol::NONE, 0, AT);
            b.set(index, zero, AT);
            let length = load(&mut b, 0);
            b.set(bound, length, AT);
            let lp = b.open_loop();
            let block = b.open_block();
            let current = b.get(index, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
            let end = b.get(bound, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
            let op = if exits_on_true {
                PrimOp::Ge
            } else {
                PrimOp::Lt
            };
            let condition = b.prim(op as u32, &[current, end], Ty::BOOL, AT);
            branch(&mut b, lp.0.raw(), condition, exits_on_true);
            let at = b.get(index, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
            let len = load(&mut b, 0);
            let out = b.prim(PrimOp::Ge as u32, &[at, len], Ty::BOOL, AT);
            let panic = b.open_block();
            call(&mut b, 2, &[], Ty::VOID);
            let panic = b.close_block(panic, None, Ty::VOID, AT);
            let arms = b.refs_record(&[panic, Ref(NONE)]);
            b.emit(Tag::If, out.0, arms, Ty::VOID, AT);
            load(&mut b, 1);
            let before = b.get(index, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
            let step = b.prim(PrimOp::Add as u32, &[before, one], usize_ty(), AT);
            b.set(index, step, AT);
            let block = b.close_block(block, None, Ty::VOID, AT);
            b.close_loop(lp, block, Ty::VOID, AT);
        }
        let root = b.close_block(root, None, Ty::VOID, AT);
        finish(b, root)
    }

    #[test]
    fn reversed_loop_exit_keeps_the_same_decided_bounds_guards() {
        for exits_on_true in [false, true] {
            let mut body = read_only_loops_with_polarity(3, false, false, exits_on_true);
            assert!(run(&mut body, &Facts, true).is_ok());
            let decided = body
                .tags
                .iter()
                .enumerate()
                .filter(|&(i, &tag)| tag == Tag::If && body.data[i][0] & Ref::CONST_BIT != 0)
                .count();
            assert_eq!(decided, 3, "exits_on_true={exits_on_true}");
        }
    }

    #[test]
    fn read_only_loops_hoist_their_loads_and_drop_decided_guards_in_linear_work() {
        let mut work = Vec::new();
        for k in [8, 16] {
            let mut body = read_only_loops(k);
            let before = body.len();
            let ((), scanned) =
                count_scans(|| run(&mut body, &Facts, true).expect("hoisted loads splice"));
            work.push(scanned);
            // Two insertions per loop and place (`*xs .0`, `*xs .1`) shift
            // each later instruction; the loads become reads of locals.
            // Then each place is read once for every loop
            // (`load_reuse`): two insertions per place.
            assert_eq!(body.len(), before + 4 * k + 4);
            let loads = body
                .tags
                .iter()
                .enumerate()
                .filter(|&(i, &t)| {
                    t == Tag::Read
                        && body
                            .decode_place(body.data[i][0])
                            .is_some_and(|p| p.proj.first() == Some(&Proj::Deref))
                })
                .count();
            // Nothing writes the list, so the loads before each loop and
            // its bound's are all read from the first two.
            assert_eq!(loads, 2, "{k} loops");
            let decided = body
                .tags
                .iter()
                .enumerate()
                .filter(|&(i, &t)| t == Tag::If && body.data[i][0] & Ref::CONST_BIT != 0)
                .count();
            assert_eq!(decided, k, "every guard is decided");
        }
        // Twice the loops, at most twice the work: no loop rescans another.
        assert!(work[1] <= 2 * work[0], "{work:?}");
    }
    /// `k` loops `while i < 1: <the next loop>; i += 1`, each inside the
    /// last, writing only their own counters.
    fn counter_nest(k: usize) -> Body {
        let mut b = build();
        let root = b.open_block();
        let zero = b.const_value(usize_ty(), 0);
        let one = b.const_value(usize_ty(), 1);
        let mut open = Vec::new();
        for _ in 0..k {
            let index = local(&mut b, usize_ty());
            b.set(index, zero, AT);
            let lp = b.open_loop();
            let block = b.open_block();
            let current = b.get(index, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
            let condition = b.prim(PrimOp::Lt as u32, &[current, one], Ty::BOOL, AT);
            test_branch(&mut b, lp.0.raw(), condition);
            open.push((index, lp, block));
        }
        while let Some((index, lp, block)) = open.pop() {
            let before = b.get(index, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
            let step = b.prim(PrimOp::Add as u32, &[before, one], usize_ty(), AT);
            b.set(index, step, AT);
            let block = b.close_block(block, None, Ty::VOID, AT);
            b.close_loop(lp, block, Ty::VOID, AT);
        }
        let root = b.close_block(root, None, Ty::VOID, AT);
        finish(b, root)
    }

    /// A read-only loop walks the loads and guards marked in its body, not
    /// every instruction: the loops of a nest share one census, so a nest
    /// twice as deep costs about twice the work, where a walk of each
    /// loop's body cost four times (#2826 exposed it).
    #[test]
    fn a_read_only_nest_costs_linear_work() {
        let mut work = Vec::new();
        for k in [16, 32] {
            let mut body = counter_nest(k);
            let ((), scanned) = count_scans(|| run(&mut body, &Facts, true).expect("no splice"));
            work.push(scanned);
        }
        assert!(work[1] <= 2 * work[0] + 64, "{work:?}");
    }

    /// `k` loops `i = 0; while i < bound: v.lane(i); i += 1`, one after
    /// another over one vector of 8 lanes, with a bound of 8 for the
    /// first half and 9 for the rest.
    fn lane_loops(k: usize) -> (Body, Vec<u32>) {
        let mut b = build();
        let root = b.open_block();
        let v = local(&mut b, VECTOR);
        let zero = b.const_value(usize_ty(), 0);
        let one = b.const_value(usize_ty(), 1);
        let mut lanes = Vec::new();
        for n in 0..k {
            let index = local(&mut b, usize_ty());
            b.set(index, zero, AT);
            let bound = b.const_value(usize_ty(), if n < k / 2 { 8 } else { 9 });
            let lp = b.open_loop();
            let block = b.open_block();
            let current = b.get(index, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
            let reversed = n % 2 != 0;
            let op = if reversed { PrimOp::Ge } else { PrimOp::Lt };
            let condition = b.prim(op as u32, &[current, bound], Ty::BOOL, AT);
            branch(&mut b, lp.0.raw(), condition, reversed);
            let vector = b.get(v, hd_tir::ir::ReadMode::Copy, VECTOR, AT);
            let at = b.get(index, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
            let args = b.refs_record(&[vector, at]);
            let lane = b.emit(Tag::Vector, VecOp::Lane as u32, args, Ty::I32, AT);
            lanes.push(lane.0);
            let before = b.get(index, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
            let step = b.prim(PrimOp::Add as u32, &[before, one], usize_ty(), AT);
            b.set(index, step, AT);
            let block = b.close_block(block, None, Ty::VOID, AT);
            b.close_loop(lp, block, Ty::VOID, AT);
        }
        let root = b.close_block(root, None, Ty::VOID, AT);
        (finish(b, root), lanes)
    }

    #[test]
    fn a_lane_read_below_a_constant_bound_is_unchecked_in_linear_work() {
        let mut work = Vec::new();
        for k in [8, 16] {
            let (mut body, lanes) = lane_loops(k);
            let ((), scanned) = count_scans(|| run(&mut body, &Facts, true).expect("no splice"));
            work.push(scanned);
            // `i < 8` proves `i` a lane of 8; `i < 9` does not.
            for (n, &lane) in lanes.iter().enumerate() {
                let unchecked = VecOp::unchecked(body.data[lane as usize][0]);
                assert_eq!(unchecked, n < k / 2, "loop {n} of {k}");
            }
        }
        // Twice the loops, at most twice the work: no loop rescans another.
        assert!(work[1] <= 2 * work[0], "{work:?}");
    }

    /// `k` loops `i = 0; while i < 8: v.lane(i); i += 1` that all reuse
    /// one local `i`, which so has `2k` stores.
    fn reused_index_loops(k: usize) -> (Body, Vec<u32>) {
        let mut b = build();
        let root = b.open_block();
        let v = local(&mut b, VECTOR);
        let index = local(&mut b, usize_ty());
        let zero = b.const_value(usize_ty(), 0);
        let one = b.const_value(usize_ty(), 1);
        let bound = b.const_value(usize_ty(), 8);
        let mut lanes = Vec::new();
        for _ in 0..k {
            b.set(index, zero, AT);
            let lp = b.open_loop();
            let block = b.open_block();
            let current = b.get(index, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
            let condition = b.prim(PrimOp::Lt as u32, &[current, bound], Ty::BOOL, AT);
            test_branch(&mut b, lp.0.raw(), condition);
            let vector = b.get(v, hd_tir::ir::ReadMode::Copy, VECTOR, AT);
            let at = b.get(index, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
            let args = b.refs_record(&[vector, at]);
            lanes.push(b.emit(Tag::Vector, VecOp::Lane as u32, args, Ty::I32, AT).0);
            let before = b.get(index, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
            let step = b.prim(PrimOp::Add as u32, &[before, one], usize_ty(), AT);
            b.set(index, step, AT);
            let block = b.close_block(block, None, Ty::VOID, AT);
            b.close_loop(lp, block, Ty::VOID, AT);
        }
        let root = b.close_block(root, None, Ty::VOID, AT);
        (finish(b, root), lanes)
    }

    /// A test row reads only its loop's stores of the local (#2730):
    /// twice the loops over one reused index, at most twice the work.
    #[test]
    fn a_reused_index_costs_each_loop_only_its_own_stores() {
        let mut work = Vec::new();
        for k in [64, 128] {
            let (mut body, lanes) = reused_index_loops(k);
            let ((), scanned) = count_scans(|| run(&mut body, &Facts, true).expect("no splice"));
            work.push(scanned);
            assert!(
                lanes
                    .iter()
                    .all(|&lane| VecOp::unchecked(body.data[lane as usize][0]))
            );
        }
        assert!(work[1] <= 2 * work[0], "{work:?}");
    }

    /// `n` loops over one string, each `if k < c: while size - at >= 64`
    /// around `load_str(text, at + k)` of 8 lanes and `at += 16`, `k` a
    /// parameter: the first half with `c` 32 (`k + 8 <= 39`), the rest
    /// with `c` 60 (`k + 8` may reach 67). The first loads at `offset`,
    /// set from `k` before its test, which bounds `k`, not `offset`.
    fn offset_loops(n: usize) -> (Body, Vec<u32>) {
        let mut b = build();
        let root = b.open_block();
        let text = local(&mut b, Ty::STRING);
        let size = b.local(usize_ty(), Symbol::NONE, 0, AT);
        let whole = b.get(text, hd_tir::ir::ReadMode::Copy, Ty::STRING, AT);
        let length = call(&mut b, 4, &[whole], usize_ty());
        b.set(size, length, AT);
        let zero = b.const_value(usize_ty(), 0);
        let (step, wide) = (b.const_value(usize_ty(), 16), b.const_value(usize_ty(), 64));
        let mut loads = Vec::new();
        for m in 0..n {
            let (k, at) = (
                local(&mut b, usize_ty()),
                b.local(usize_ty(), Symbol::NONE, 0, AT),
            );
            let offset = b.local(usize_ty(), Symbol::NONE, 0, AT);
            let value = b.get(k, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
            b.set(offset, value, AT);
            b.set(at, zero, AT);
            let bound = b.const_value(usize_ty(), if m < n / 2 { 32 } else { 60 });
            let read = b.get(k, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
            let condition = b.prim(PrimOp::Lt as u32, &[read, bound], Ty::BOOL, AT);
            let arm = b.open_block();
            let lp = b.open_loop();
            let block = b.open_block();
            let (whole, current) = (
                b.get(size, hd_tir::ir::ReadMode::Copy, usize_ty(), AT),
                b.get(at, hd_tir::ir::ReadMode::Copy, usize_ty(), AT),
            );
            let left = b.prim(PrimOp::Sub as u32, &[whole, current], usize_ty(), AT);
            let fits = b.prim(PrimOp::Ge as u32, &[left, wide], Ty::BOOL, AT);
            test_branch(&mut b, lp.0.raw(), fits);
            let string = b.get(text, hd_tir::ir::ReadMode::Copy, Ty::STRING, AT);
            let base = b.get(at, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
            let by = b.get(
                if m == 0 { offset } else { k },
                hd_tir::ir::ReadMode::Copy,
                usize_ty(),
                AT,
            );
            let index = b.prim(PrimOp::Add as u32, &[base, by], usize_ty(), AT);
            let args = b.refs_record(&[string, index]);
            let load = b.emit(Tag::Vector, VecOp::LoadStr as u32, args, VECTOR, AT);
            loads.push(load.0);
            let before = b.get(at, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
            let next = b.prim(PrimOp::Add as u32, &[before, step], usize_ty(), AT);
            b.set(at, next, AT);
            let block = b.close_block(block, None, Ty::VOID, AT);
            b.close_loop(lp, block, Ty::VOID, AT);
            let arm = b.close_block(arm, None, Ty::VOID, AT);
            let other = b.open_block();
            let other = b.close_block(other, None, Ty::VOID, AT);
            let arms = b.refs_record(&[arm, other]);
            b.emit(Tag::If, condition.0, arms, Ty::VOID, AT);
        }
        let root = b.close_block(root, None, Ty::VOID, AT);
        (finish(b, root), loads)
    }

    #[test]
    fn a_load_at_a_bounded_offset_is_unchecked_in_linear_work() {
        let mut work = Vec::new();
        for n in [8, 16] {
            let (mut body, loads) = offset_loops(n);
            let ((), scanned) = count_scans(|| run(&mut body, &Facts, true).expect("no splice"));
            work.push(scanned);
            for (m, &load) in loads.iter().enumerate() {
                let unchecked = VecOp::unchecked(body.data[load as usize][0]);
                assert_eq!(unchecked, m > 0 && m < n / 2, "loop {m} of {n}");
            }
        }
        // Twice the loops, at most twice the work: no loop rescans another.
        assert!(work[1] <= 2 * work[0], "{work:?}");
    }

    /// A chain of `n` copies of a reference, `c1 = xs`, `c2 = c1`, ..,
    /// then `for i in 0..*cn .0`, whose body loads `*cj .1` through every
    /// copy `cj`, and after it `*cj .1` again through every copy.
    fn copy_chain(n: usize) -> Body {
        let mut b = build();
        let root = b.open_block();
        let xs = local(&mut b, REF_LIST);
        let mut copies = Vec::new();
        let mut from = xs;
        for _ in 0..n {
            let copy = b.local(REF_LIST, Symbol::NONE, 0, AT);
            let value = b.get(from, hd_tir::ir::ReadMode::Copy, REF_LIST, AT);
            b.set(copy, value, AT);
            copies.push(copy);
            from = copy;
        }
        let load = |b: &mut TirBuilder, via: hd_base::LocalId, field: u32| {
            let word = b.place(&Place {
                root: PlaceRoot::Local(via),
                proj: vec![Proj::Deref, Proj::Field(field)],
            });
            b.emit(Tag::Read, word, ReadMode::Copy as u32, usize_ty(), AT)
        };
        let zero = b.const_value(usize_ty(), 0);
        let one = b.const_value(usize_ty(), 1);
        let index = b.local(usize_ty(), Symbol::NONE, 0, AT);
        let bound = b.local(usize_ty(), Symbol::NONE, 0, AT);
        b.set(index, zero, AT);
        let length = load(&mut b, from, 0);
        b.set(bound, length, AT);
        let lp = b.open_loop();
        let block = b.open_block();
        let current = b.get(index, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
        let end = b.get(bound, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
        let condition = b.prim(PrimOp::Lt as u32, &[current, end], Ty::BOOL, AT);
        test_branch(&mut b, lp.0.raw(), condition);
        for &copy in &copies {
            load(&mut b, copy, 1);
        }
        let before = b.get(index, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
        let step = b.prim(PrimOp::Add as u32, &[before, one], usize_ty(), AT);
        b.set(index, step, AT);
        let block = b.close_block(block, None, Ty::VOID, AT);
        b.close_loop(lp, block, Ty::VOID, AT);
        for &copy in &copies {
            load(&mut b, copy, 1);
        }
        let root = b.close_block(root, None, Ty::VOID, AT);
        finish(b, root)
    }

    #[test]
    fn a_long_copy_chain_hoists_and_reuses_in_linear_work() {
        let mut work = Vec::new();
        for n in [40, 80] {
            let mut body = copy_chain(n);
            let ((), scanned) =
                count_scans(|| run(&mut body, &Facts, true).expect("hoisted loads splice"));
            work.push(scanned);
            let loads = |body: &Body, field: u32| {
                (0..body.len())
                    .filter(|&i| {
                        body.tags[i] == Tag::Read
                            && body.decode_place(body.data[i][0]).is_some_and(|p| {
                                p.proj == [Proj::Deref, Proj::Field(field)]
                                    && p.root == PlaceRoot::Local(hd_base::LocalId::from_raw(0))
                            })
                    })
                    .count()
            };
            // Every copy names `*xs .1`, more than 16 definitions deep: the
            // loop's `n` loads leave it as one read of `*xs .1`, and the
            // `n` loads after it reuse that read. The bound's load stays.
            assert_eq!(loads(&body, 1), 1, "{n} copies");
            let through_copies = (0..body.len())
                .filter(|&i| {
                    body.tags[i] == Tag::Read
                        && body
                            .decode_place(body.data[i][0])
                            .is_some_and(|p| p.proj.first() == Some(&Proj::Deref))
                })
                .count();
            assert_eq!(through_copies, 2, "{n} copies");
        }
        // Twice the chain, at most twice the work: each definition once.
        assert!(work[1] <= 2 * work[0], "{work:?}");
    }

    #[test]
    fn read_only_loop_follows_identity_reference_conversions() {
        let mut body = read_only_loops_with_base(1, true, false);
        let before = body.len();
        run(&mut body, &Facts, true).expect("identity reference loads hoist");
        assert_eq!(body.len(), before + 4);
    }

    #[test]
    fn branch_defined_references_stay_inside_the_loop() {
        let mut body = read_only_loops_with_base(1, false, true);
        let before = body.len();
        run(&mut body, &Facts, true).expect("branch-defined base is retained");
        assert_eq!(
            body.len(),
            before,
            "neither branch's definition dominates the loop"
        );
    }

    #[test]
    fn a_malformed_comparison_is_not_a_decided_bounds_guard() {
        let mut body = read_only_loops(1);
        let comparison = body
            .tags
            .iter()
            .enumerate()
            .find_map(|(i, tag)| {
                (*tag == Tag::Prim && body.data[i][0] == PrimOp::Ge as u32).then_some(i)
            })
            .expect("bounds comparison");
        let first = body.record(body.data[comparison][1])[0];
        body.data[comparison][1] = body.push_record(&[first]);
        run(&mut body, &Facts, true).expect("malformed guard stays conservative");
        assert!(
            body.tags
                .iter()
                .enumerate()
                .any(|(i, tag)| *tag == Tag::Prim
                    && body.data[i][0] == PrimOp::Ge as u32
                    && body.record(body.data[i][1]).len() == 1)
        );
    }

    /// [`Facts`] where `+`, `-` and `*` panic on overflow.
    struct Checked;
    impl Cx for Checked {
        fn target(&self) -> hd_base::WasmTarget {
            hd_base::WasmTarget::Wasm32
        }
        fn tracked(&self, ty: Ty) -> bool {
            Facts.tracked(ty)
        }
        fn load_name(&self) -> Symbol {
            Facts.load_name()
        }
        fn tuple(&self, ty: Ty) -> bool {
            Facts.tuple(ty)
        }
        fn ref_target(&self, ty: Ty) -> Option<(Ty, bool)> {
            Facts.ref_target(ty)
        }
        fn intrinsic(&self, callee: &Callee) -> Option<String> {
            Facts.intrinsic(callee)
        }
        fn call_writes(&self, callee: &Callee) -> bool {
            Facts.call_writes(callee)
        }
        fn checked_arithmetic(&self, _: &Body) -> bool {
            true
        }
    }

    /// `k` loops one after another, `i = 0; while i < 1000: i * 31;
    /// i * 31 + p; i += 1`, `p` a parameter. Each loop's product, sum and
    /// increment, in that order.
    fn scaled_loops(k: usize) -> (Body, Vec<[u32; 3]>) {
        let mut b = build();
        let root = b.open_block();
        let p = local(&mut b, usize_ty());
        let zero = b.const_value(usize_ty(), 0);
        let one = b.const_value(usize_ty(), 1);
        let bound = b.const_value(usize_ty(), 1000);
        let scale = b.const_value(usize_ty(), 31);
        let mut ops = Vec::new();
        for _ in 0..k {
            let index = b.local(usize_ty(), Symbol::NONE, local_flags::ASSIGNED, AT);
            b.set(index, zero, AT);
            let lp = b.open_loop();
            let block = b.open_block();
            let current = b.get(index, ReadMode::Copy, usize_ty(), AT);
            let condition = b.prim(PrimOp::Lt as u32, &[current, bound], Ty::BOOL, AT);
            test_branch(&mut b, lp.0.raw(), condition);
            let at = b.get(index, ReadMode::Copy, usize_ty(), AT);
            let product = b.prim(PrimOp::Mul as u32, &[at, scale], usize_ty(), AT);
            let param = b.get(p, ReadMode::Copy, usize_ty(), AT);
            let sum = b.prim(PrimOp::Add as u32, &[product, param], usize_ty(), AT);
            let before = b.get(index, ReadMode::Copy, usize_ty(), AT);
            let step = b.prim(PrimOp::Add as u32, &[before, one], usize_ty(), AT);
            b.set(index, step, AT);
            let block = b.close_block(block, None, Ty::VOID, AT);
            b.close_loop(lp, block, Ty::VOID, AT);
            ops.push([product.0, sum.0, step.0]);
        }
        let root = b.close_block(root, None, Ty::VOID, AT);
        (finish(b, root), ops)
    }

    /// A counter below a constant bound keeps `i * 31` and `i + 1` within
    /// `usize`, so neither keeps its overflow check; a sum with a
    /// parameter may overflow and keeps it (#3370). Four times the loops
    /// cost about four times the work: the ranges are decided once per
    /// body, and each operation reads its operands' once.
    #[test]
    fn counter_arithmetic_below_a_constant_bound_is_exact_in_linear_work() {
        let mut work = Vec::new();
        for k in [16, 64] {
            let (mut body, ops) = scaled_loops(k);
            let before = body.len();
            let ((), scanned) = count_scans(|| run(&mut body, &Checked, true).expect("no splice"));
            work.push(scanned);
            assert_eq!(body.len(), before, "nothing is spliced");
            for [product, sum, step] in ops {
                let exact = |r: u32| PrimOp::exact(body.data[r as usize][0]);
                assert!(exact(product), "{k} loops: i * 31");
                assert!(!exact(sum), "{k} loops: i * 31 + p");
                assert!(exact(step), "{k} loops: i + 1");
            }
            // Wrapping arithmetic marks nothing: its checks are not there.
            let (mut body, ops) = scaled_loops(k);
            run(&mut body, &Facts, true).expect("no splice");
            assert!(
                ops.iter()
                    .flatten()
                    .all(|&r| !PrimOp::exact(body.data[r as usize][0]))
            );
        }
        assert!(work[1] <= 4 * work[0] + 64, "{work:?}");
    }
}
