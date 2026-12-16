//! Known-variant folding (#2993), on TIR before the ownership passes, in
//! a release build: a tag test (`SwitchTag`, a `match` arm, an `if` on a
//! `bool` a `match` made) on a place whose variant an earlier test on the
//! same place already established, with nothing between them that may
//! write the place, goes straight to the arm that variant selects.
//! `if s.is_circle(): s.radius()` tests `s` once once both are inlined,
//! and so does a derived walker's `holds` test followed by a field
//! getter's. The same walk folds an integer comparison, and clears a
//! bounds check, that a dominating comparison of the same operands
//! decides ([`compare`], #3015): an ordering is a variant too.
//!
//! This is the dominated-condition fold of LLVM's
//! `CorrelatedValuePropagation` over `PredicateInfo`, which gives each
//! branch's successors a fact about the tested value, and of Swift SIL's
//! `SimplifyCFG`, which folds a `switch_enum` whose operand a dominating
//! `switch_enum` on the same value already decided. Facts are scoped to
//! the dominator tree and killed with memory generations, as LLVM's
//! `EarlyCSE` keeps them. hd differs in three ways:
//! - TIR tests places, not SSA values: a fact is keyed by the place a test
//!   read ([`Keys`]), hash-consed as rustc's move paths and
//!   `hd_opt::prove`'s place tree are, so two reads of one local or one
//!   field through one reference meet at one key. A local written once,
//!   whole, and lent to nothing (an inlined receiver, a reference or a
//!   copy) stands for the place its value came from, as of that read;
//! - a fact flows through the `bool` a `match` of constant arms makes
//!   (`x.is_circle()`, `holds`), through `not`, `and` and `or` and the
//!   inlined body's `Scope`, into each branch of the `if` that tests it,
//!   where `PredicateInfo` needs the compare and the branch in one block;
//! - a fact also holds after a statement whose other ways out never
//!   finish (`let .Some(v) = x else: return`, `x?`), for the rest of its
//!   block, which is dominance in a structured body. A `Scope` left only
//!   by falling off its block's end keeps the facts that hold there; one
//!   left only by its one `Break` (its block never falls through) keeps
//!   the facts that hold at that `Break`, which dominates what follows.
//!   An inlined `variant`'s `if v.holds(x): return .Ok(())` under `?` is
//!   both, so a derived walker's field getter after it knows `x`'s
//!   variant.
//!
//! What may change a place:
//! - a store to, or a move out of, a local a key reads (its root, or an
//!   element's index): the local generation. A local only its initializer
//!   writes is an SSA value ([`fixed_locals`]): no store changes it, so a
//!   key that reads no other local ignores the local generation, and a
//!   loop that stores its index keeps a fact about a length held before
//!   it (#3042);
//! - any write of memory: a store through a dereference, a call that may
//!   write ([`run`]'s `writes`, the declared policy, so the answer does
//!   not depend on the order bodies are owned in), a call of a function
//!   value, a suspension, an intrinsic that changes a collection: the
//!   memory generation, which kills the facts of a place behind a
//!   dereference or rooted at a local a `&mut`, a closure or a cell can
//!   reach. A local nothing lends mutably keeps its facts across a call:
//!   only its own stores change it. A list in such a local keeps its
//!   elements too: a list is a value (`types.coll.clone`), so writing an
//!   element of another copy changes that copy alone.
//!
//! Drops write nothing the caller reads (`module.rt.drop.caller-read`), so
//! the drops the ownership passes add later kill nothing.
//!
//! The walk is the block tree in preorder (`hd_tir::ir::Nest`'s
//! dominance), with each statement's blocks in the order it runs them, so
//! a `match` decides before its arms. Generations follow `EarlyCSE`'s
//! scoping: each alternative (an `if` branch, a switch case, a `match`
//! arm) starts from the generation its test ran in, so a call in one arm
//! kills nothing in another; after a statement with alternatives, the
//! generation is new only when an alternative that finishes, or the
//! decision, may kill; a loop that may kill starts a new generation for
//! its body, for its back edge. A fact keeps the generations of the first
//! read it rests on, and holds where they are still current. A pair's
//! fact rests on a read per generation ([`Since`]): the earliest read of
//! an operand that depends on it, so an operand no write changes rests on
//! none, and a length read through a reference before a loop needs only
//! memory to be unchanged when the loop stores its index (#3015).
//!
//! A test decided to one target keeps only that target, as its default.
//! An arm of a `match` no decision reaches any more holds an
//! `Unreachable`, and the decision folder (`hd_mono::defaults`) then
//! folds a `match` its decision now settles, and removes the code nothing
//! reaches.
//!
//! Variant sets are a mask of the first 64 variants, or its complement: a
//! fact about a variant past 64 is not kept, which loses folds, never
//! soundness.
//!
//! Cost: linear in the body. The topology, the tree and its preorder, the
//! keys of the tested values (one step per place projection and per
//! forwarded read), the kill of each instruction and of each subtree are
//! each one pass. The walk visits each instruction once; a fact is pushed
//! on entering a block and popped once, and each scope keeps a stack per
//! key whose top is the only fact read. Each decision's targets are
//! scanned once for the arms they reach, and each `if` condition's
//! operators once per polarity. A `Scope` left by one `Break` scans the
//! facts recorded since it opened once, at that `Break`, and drops them
//! when it closes; each one still live is recorded again after it, one
//! step per fact per `Scope` it is carried out of, as `PredicateInfo`
//! adds one copy per fact per edge it crosses.

use hd_base::SliceSort as _;
use hd_base::{HashMap, HashSet};
use hd_tir::ir::{
    Body, Callee, Coercion, IntrinsicOp, NONE, Op, Place, PlaceRoot, PrimOp, Proj, ReadMode, Ref,
    Tag, Topology, VecOp, Word, buckets, local_flags, ref_word, slots, u32_of,
};
use hd_types::{Prim, Ty};

mod compare;
#[cfg(test)]
mod tests;

pub use compare::Check;

/// What a call is to [`compare`]: a length, or a check of its arguments.
type Access<'a> = &'a dyn Fn(&Callee) -> Option<Check>;

#[cfg(test)]
thread_local! {
    /// Work units of [`run`] on this thread, for the counted tests.
    static WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn charge(n: usize) {
    #[cfg(test)]
    WORK.with(|w| w.set(w.get() + n));
    #[cfg(not(test))]
    let _ = n;
}

/// The variants a place may hold: a mask of variants below 64, or the
/// complement of one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Set {
    In(u64),
    Out(u64),
}

fn bit(v: u32) -> u64 {
    if v < 64 { 1 << v } else { 0 }
}

impl Set {
    fn may(self, v: u32) -> bool {
        match self {
            Set::In(m) => m & bit(v) != 0,
            Set::Out(m) => m & bit(v) == 0,
        }
    }

    /// Both hold.
    fn meet(self, o: Set) -> Set {
        match (self, o) {
            (Set::In(a), Set::In(b)) => Set::In(a & b),
            (Set::In(a), Set::Out(b)) | (Set::Out(b), Set::In(a)) => Set::In(a & !b),
            (Set::Out(a), Set::Out(b)) => Set::Out(a | b),
        }
    }

    /// Either holds.
    fn join(self, o: Set) -> Set {
        match (self, o) {
            (Set::In(a), Set::In(b)) => Set::In(a | b),
            (Set::In(a), Set::Out(b)) | (Set::Out(b), Set::In(a)) => Set::Out(b & !a),
            (Set::Out(a), Set::Out(b)) => Set::Out(a & b),
        }
    }
}

/// The one block switch record `rec` runs when its operand holds a
/// variant of `s`, `None` when it may run two, or none.
fn target(rec: &[u32], s: Set) -> Option<u32> {
    let (&default, pairs) = rec.split_last()?;
    let mut only = None;
    let mut cases = 0u64;
    let mut take = |blk: u32| {
        if only.is_some_and(|o| o != blk) {
            return false;
        }
        only = Some(blk);
        true
    };
    for case in pairs.as_chunks::<2>().0 {
        charge(1);
        cases |= bit(case[0]);
        if s.may(case[0]) && !take(case[1]) {
            return None;
        }
    }
    // The default runs for a variant no case names. A variant past 64
    // never is in an `In` set.
    let default_runs = match s {
        Set::In(m) => m & !cases != 0,
        Set::Out(_) => true,
    };
    if default_runs && default != NONE && !take(default) {
        return None;
    }
    only
}

/// One step of a key's place. `Len` is the length of the
/// collection the place holds, and `Cmp(other, signed)` the pair of the
/// place and key `other`, ordered in the signed or unsigned domain, whose
/// facts are [`compare`]'s.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Step {
    Field(u32),
    Deref,
    Variant(u32),
    Len,
    Cmp(u32, bool),
}

/// A place a test reads, as a node of the body's place tree: a local or a
/// value, then steps. `mem` says whether memory another name reaches
/// holds it: a step through a dereference, or a root local a `&mut`, a
/// closure or a cell reaches. `loc` says whether it reads a local some
/// store other than its initializer writes ([`fixed_locals`]).
struct Node {
    mem: bool,
    loc: bool,
}

/// The place tree of the tested values (hash-consed: equal places are one
/// node), and the locals any key reads, whose stores kill facts.
struct Keys {
    nodes: Vec<Node>,
    roots: HashMap<(bool, u32), u32>,
    /// An integer constant's node, by its type and bits: no write
    /// changes it.
    consts: HashMap<(Ty, u64), u32>,
    children: HashMap<(u32, Step), u32>,
    watched: Vec<bool>,
    /// The locals only their initializer writes ([`fixed_locals`]).
    fixed: Vec<bool>,
}

impl Keys {
    /// Whether local `l` may change after it is read.
    fn moves(&self, l: u32) -> bool {
        !self.fixed.get(l as usize).copied().unwrap_or(false)
    }

    fn root(&mut self, local: bool, id: u32, exposed: &[bool]) -> u32 {
        let next = u32_of(self.nodes.len());
        let at = *self.roots.entry((local, id)).or_insert(next);
        if at == next {
            let mem = local && exposed.get(id as usize) == Some(&true);
            let loc = local && self.moves(id);
            self.nodes.push(Node { mem, loc });
            if local && let Some(w) = self.watched.get_mut(id as usize) {
                *w = true;
            }
        }
        at
    }

    fn konst(&mut self, ty: Ty, bits: u64) -> u32 {
        let next = u32_of(self.nodes.len());
        let at = *self.consts.entry((ty, bits)).or_insert(next);
        if at == next {
            self.nodes.push(Node {
                mem: false,
                loc: false,
            });
        }
        at
    }

    fn child(&mut self, parent: u32, step: Step) -> u32 {
        let next = u32_of(self.nodes.len());
        let at = *self.children.entry((parent, step)).or_insert(next);
        if at == next {
            let up = &self.nodes[parent as usize];
            // A pair changes when either of its places does.
            let (mem, loc) = match step {
                Step::Cmp(other, _) => {
                    let o = &self.nodes[other as usize];
                    (o.mem, o.loc)
                }
                _ => (false, false),
            };
            let node = Node {
                mem: up.mem || mem || step == Step::Deref,
                loc: up.loc || loc,
            };
            self.nodes.push(node);
        }
        at
    }
}

/// The block tree: a non-block's parent is the block that lists it, a
/// block's the instruction that runs it ([`hd_tir::ir::Nest`]'s), with an
/// instruction's blocks in the order of its operands, so a `match`'s
/// decision comes before its arms.
struct Tree {
    fields: hd_tir::ir::FieldStores,
    parent: Vec<u32>,
    entry: Vec<u32>,
    exit: Vec<u32>,
    order: Vec<u32>,
}

impl Tree {
    fn new(b: &Body, topo: &Topology) -> Self {
        let n = b.len();
        let parent: Vec<u32> = (0..n)
            .map(|i| match (b.tags[i], topo.is_root[i]) {
                (Tag::Block, true) => NONE,
                (Tag::Block, false) => topo.owner[i],
                _ => topo.blk[i],
            })
            .collect();
        // The blocks each instruction runs that its operands do not name
        // (a cancel block, an exit chain's node), in index order.
        let (owned_at, owned) = buckets(n, |i| {
            if b.tags[i] == Tag::Block && !topo.is_root[i] {
                topo.owner[i]
            } else {
                NONE
            }
        });
        let mut kid_at = Vec::with_capacity(n + 1);
        let mut kids = Vec::with_capacity(n);
        let mut seen = vec![false; n];
        for i in 0..n {
            kid_at.push(u32_of(kids.len()));
            if b.tags[i] == Tag::Block {
                for &m in b.record(b.data[i][0]) {
                    charge(1);
                    if (m as usize) < n && parent[m as usize] == u32_of(i) {
                        kids.push(m);
                    }
                }
            } else {
                slots(b, i, |_, x, w| {
                    charge(1);
                    if w == Word::Block
                        && (x as usize) < n
                        && parent[x as usize] == u32_of(i)
                        && !seen[x as usize]
                    {
                        seen[x as usize] = true;
                        kids.push(x);
                    }
                });
            }
            for &x in &owned[owned_at[i] as usize..owned_at[i + 1] as usize] {
                if b.tags[i] != Tag::Block && seen[x as usize] {
                    continue;
                }
                seen[x as usize] = true;
                kids.push(x);
            }
        }
        kid_at.push(u32_of(kids.len()));
        let mut entry = vec![NONE; n];
        let mut order = Vec::with_capacity(n);
        let mut stack = Vec::new();
        for root in (0..n).filter(|&i| topo.is_root[i]) {
            stack.push(u32_of(root));
            while let Some(x) = stack.pop() {
                let x = x as usize;
                if entry[x] != NONE {
                    continue;
                }
                entry[x] = u32_of(order.len());
                order.push(u32_of(x));
                stack.extend(
                    kids[kid_at[x] as usize..kid_at[x + 1] as usize]
                        .iter()
                        .rev(),
                );
            }
        }
        let mut size = vec![1u32; n];
        for &x in order.iter().rev() {
            let p = parent[x as usize] as usize;
            if p < n && entry[p] != NONE {
                size[p] += size[x as usize];
            }
        }
        let exit = (0..n)
            .map(|i| entry[i].saturating_add(size[i] - 1))
            .collect();
        Self {
            fields: hd_tir::ir::FieldStores::with_preorder(b, topo, &entry),
            parent,
            entry,
            exit,
            order,
        }
    }

    /// Whether instruction `j` is in `i`'s subtree.
    fn holds(&self, i: u32, j: u32) -> bool {
        let (e, p) = (self.entry[i as usize], self.entry[j as usize]);
        e != NONE && p != NONE && e <= p && p <= self.exit[i as usize]
    }
}

/// Whether statement `d` runs before `j` on every path to it: a later
/// statement of `d`'s block, or one inside it, holds `j`.
fn dominates(b: &Body, tree: &Tree, d: u32, j: u32) -> bool {
    let blk = tree.parent[d as usize];
    (blk as usize) < b.len()
        && b.tags[blk as usize] == Tag::Block
        && tree.holds(blk, j)
        && tree.entry[j as usize] > tree.exit[d as usize]
}

/// What an instruction may change, as bits.
const MEM: u8 = 1;
const LOC: u8 = 2;

/// The memory and local generations current at a point.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Gen {
    mem: u32,
    loc: u32,
}

/// The reads a fact rests on, one per generation: the earliest whose
/// local generation must still be current (`loc`), and the earliest whose
/// memory generation must (`mem`); `NONE` for no read. A pair's operands
/// rest on their own reads: `i < n`, with `n` a length read before a loop
/// that stores `i`, needs `i`'s read for the local generation and `n`'s
/// only for memory.
#[derive(Clone, Copy)]
struct Since {
    loc: u32,
    mem: u32,
}

impl Since {
    /// Both generations as of read `r`.
    const fn at(r: u32) -> Self {
        Self { loc: r, mem: r }
    }
}

#[derive(Clone, Copy)]
struct Fact {
    set: Set,
    // A proven constructor, for querying a payload's static value only.
    // Its operands may not dominate here, so never splice them as TIR.
    constructor: u32,
    /// The last preorder number of the fact's scope.
    hi: u32,
    at: Gen,
}

/// A statement with blocks, open in the walk.
struct Frame {
    at: u32,
    exit: u32,
    /// The generations its alternatives start from.
    start: Gen,
    /// The generations from before it, which hold after it when nothing it
    /// finishes through may kill.
    before: Gen,
    /// An `if`'s facts for its `then` and its `else`, `truths[lo..mid]` and
    /// `truths[mid..hi]`.
    truths: [usize; 3],
    /// The length of the fact log when it opened.
    log: usize,
}

/// A `match`'s tested place and, per arm, the variants that reach it.
#[derive(Clone, Copy)]
struct MatchInfo {
    key: (u32, u32),
    arms: usize,
}

struct Walk<'a> {
    b: &'a Body,
    tree: &'a Tree,
    /// What a call is to [`compare`]: `None` for a variant-only walk.
    access: Option<Access<'a>>,
    keys: Keys,
    /// The key of each tested value, and the read its fact rests on.
    tested: HashMap<u32, (u32, u32)>,
    // Canonical result of a suite-free scope, and the tag seen at a
    // whole read. A move kills the place but not the value it returned.
    origin: Vec<u32>,
    snapshots: HashMap<u32, Fact>,
    // Last preorder index reached through fall-through scopes.
    through: Vec<u32>,
    kill: Vec<u8>,
    inner_kill: Vec<u8>,
    /// Each block's `Break`s and the value of its last one.
    breaks: Vec<(u32, u32)>,
    now: Gen,
    next: u32,
    stamps: Vec<Gen>,
    facts: HashMap<u32, Vec<Fact>>,
    frames: Vec<Frame>,
    truths: Vec<(u32, Since, Set)>,
    cases: HashMap<u32, Option<Set>>,
    matches: HashMap<u32, MatchInfo>,
    arm_sets: Vec<Option<Set>>,
    arm_of: HashMap<u32, (u32, u32)>,
    seen: Vec<u8>,
    deciders: Vec<(u32, u32)>,
    decided: Vec<(u32, u32, u32)>,
    mapped: Vec<(u32, u64)>,
    /// Per `Scope` that finishes only through one `Break`: the
    /// generations and the facts there, which hold after the `Scope`.
    carried: HashMap<u32, (Gen, Vec<(u32, Fact)>)>,
    /// Each fact in the order it was recorded, with its key: a `Scope`'s
    /// are those recorded since it opened ([`Frame::log`]).
    log: Vec<(u32, Fact)>,
    /// Each open `Scope`'s [`Frame::log`].
    opened: HashMap<u32, usize>,
    /// The variant of each key that is a constructor's value
    /// (`NewVariant`), which no write changes.
    built: HashMap<u32, u32>,
    given_nodes: HashSet<u32>,
    given_generation: Option<Gen>,
    /// [`compare`]'s census and results.
    cmp: compare::State,
    /// Each local's one whole store and its value ([`single_stores`]).
    single: Vec<(u32, u32)>,
    /// The initializing stores ([`initializers`]).
    init: Vec<bool>,
}

/// Folds each tag test a dominating test on the same place decides
/// ([`self`]). `writes` says whether a call of a callee may write memory
/// its caller reaches. Returns whether it changed `b`; the caller then
/// sweeps what nothing reaches (`hd_mono::defaults::fold`).
///
/// It also folds each integer comparison, and clears each bounds check,
/// that a dominating comparison of the same operands decides
/// ([`compare`]); `access` says what an intrinsic call is to that.
pub fn run(
    b: &mut Body,
    writes: &dyn Fn(&Callee) -> bool,
    access: &dyn Fn(&Callee) -> Option<Check>,
) -> bool {
    fold_known(b, writes, &[], Some(access), None, None)
}

/// A variant one call site gives a parameter of its callee: parameter
/// `param` holds variant `variant`, or, with `deref`, refers to a place
/// that does ([`Arguments::given`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Given {
    pub param: u32,
    pub deref: bool,
    pub variant: u32,
}

/// [`run`] on a copy of a callee for one call site, whose arguments give
/// `given`: LLVM's `InlineCost` analysis simplifies a callee under the
/// site's constant arguments the same way. A given fact holds wherever the
/// body reads its parameter: the body never writes the parameter (checked
/// here), and a shared reference's referent is a place no write reaches
/// for the call ([`Arguments`]).
pub fn run_given(b: &mut Body, writes: &dyn Fn(&Callee) -> bool, given: &[Given]) -> bool {
    fold_known(b, writes, given, None, None, None)
}

/// Static payloads exposed by deciding tag tests after inlining. A site
/// can ask about a forwarded value, but must still execute its original
/// read, including moves, and all control leading to it.
pub(crate) fn projections(
    b: &mut Body,
    writes: &dyn Fn(&Callee) -> bool,
    mut inspect: impl FnMut(&Body, &dyn Fn(u32, u32) -> bool),
) -> HashMap<u32, u32> {
    let mut values = HashMap::default();
    fold_known(
        b,
        writes,
        &[],
        None,
        Some(&mut values),
        Some(&mut |body, tree| inspect(body, &|row, at| dominates(body, tree, row, at))),
    );
    values
}

type Inspect<'a> = &'a mut dyn FnMut(&Body, &Tree);

fn fold_known(
    b: &mut Body,
    writes: &dyn Fn(&Callee) -> bool,
    given: &[Given],
    access: Option<Access<'_>>,
    projections: Option<&mut HashMap<u32, u32>>,
    inspect: Option<Inspect<'_>>,
) -> bool {
    // A fold needs a test.
    let compares = access.is_some() && compare::candidates(b);
    let maps = (0..b.len()).any(|i| {
        b.tags[i] == Tag::Intrinsic
            && IntrinsicOp::from_u32(b.data[i][0]) == Some(IntrinsicOp::TagMap)
    });
    if !compares && !maps && !b.tags.contains(&Tag::SwitchTag) {
        return false;
    }
    let (decided, cmp, mapped) = {
        let topo = Topology::new(b);
        let tree = Tree::new(b, &topo);
        let mut walk = Walk::new(b, &tree, access.filter(|_| compares));
        walk.seed(given);
        walk.kills(writes);
        walk.walk();
        if let Some(visit) = inspect {
            visit(b, &tree);
        }
        if let Some(values) = projections {
            for &(switch, arm, _) in &walk.decided {
                if let Some(value) = walk.payload(switch, arm) {
                    values.insert(switch, value);
                }
            }
            // A projection query shares the caller's row numbers. Leave
            // control edits to the fold that also sweeps disconnected arms.
            return false;
        }
        (walk.decided, walk.cmp, walk.mapped)
    };
    let mut changed = cmp.apply(b);
    for (row, bits) in mapped {
        let i = row as usize;
        let Some(bits) = mapped_bits(b.ty[i], bits) else {
            continue;
        };
        let value = Ref::konst(u32_of(b.consts.len())).0;
        b.consts.push((b.ty[i], bits));
        let identity = b.push_record(&[Coercion::Identity as u32, NONE]);
        b.tags[i] = Tag::Coerce;
        b.data[i] = [value, identity];
        changed = true;
    }

    if decided.is_empty() {
        return changed;
    }
    let mut matches = Vec::new();
    for &(s, blk, m) in &decided {
        // A switch that makes a value (`value?`) and is left with a target
        // that never finishes stays as it is: as one arm that never
        // finishes, its value type no longer matches its arm, and as a
        // `never` switch with one arm the ownership passes borrow what
        // the arm moves out of the scrutinee across its drop. A `match`
        // statement, or a switch the checker typed `never`, is decided.
        let made = b.ty[s as usize];
        if b.ty.get(blk as usize) == Some(&Ty::NEVER) && made != Ty::VOID && made != Ty::NEVER {
            continue;
        }
        let rec = b.push_record(&[blk]);
        b.data[s as usize][1] = rec;
        changed = true;
        if m != NONE {
            matches.push(m);
        }
    }
    matches.sort_stable();
    matches.dedup();
    for m in matches {
        unreached_arms(b, m);
    }
    changed
}

// Typed constants use the same sign-extended representation as folded
// integer primitives. Arithmetic itself wraps at the emitted result width.
pub(crate) fn mapped_bits(ty: Ty, bits: u64) -> Option<u64> {
    Some(match *Prim::ALL.get(ty.0 as usize)? {
        Prim::I8 => ((bits << 56).cast_signed() >> 56).cast_unsigned(),
        Prim::I16 => ((bits << 48).cast_signed() >> 48).cast_unsigned(),
        Prim::I32 => ((bits << 32).cast_signed() >> 32).cast_unsigned(),
        Prim::I64 | Prim::U64 => bits,
        Prim::U8 => bits & u64::from(u8::MAX),
        Prim::U16 => bits & u64::from(u16::MAX),
        Prim::U32 | Prim::Usize | Prim::Char => bits & u64::from(u32::MAX),
        Prim::Bool if bits <= 1 => bits,
        _ => return None,
    })
}

/// Makes each arm of `match` `m` that no decision reaches any more hold
/// an `Unreachable` (`hd_mono::defaults::unreachable_arm`). A decision
/// with a statement this does not follow keeps every arm.
fn unreached_arms(b: &mut Body, m: u32) {
    let blocks = b.record(b.data[m as usize][1]).to_vec();
    let Some((&decision, arms)) = blocks.split_first() else {
        return;
    };
    let mut reached = vec![false; arms.len()];
    let mut work = vec![decision];
    let mut seen = HashSet::default();
    while let Some(blk) = work.pop() {
        if blk == NONE || !seen.insert(blk) || b.tags.get(blk as usize) != Some(&Tag::Block) {
            continue;
        }
        for &x in b.record(b.data[blk as usize][0]) {
            charge(1);
            let [a, w] = b.data[x as usize];
            match b.tags[x as usize] {
                Tag::ToArm => {
                    if let Some(r) = reached.get_mut(a as usize) {
                        *r = true;
                    }
                }
                Tag::SwitchTag | Tag::SwitchInt => {
                    let rec = b.record(w);
                    let (default, pairs) = rec.split_last().map_or((NONE, rec), |(&d, p)| (d, p));
                    work.extend(pairs.as_chunks::<2>().0.iter().map(|c| c[1]));
                    work.push(default);
                }
                // `if` the guard holds, its first block, else its second:
                // both run their `ToArm`s.
                Tag::Guard => work.extend_from_slice(b.record(w)),
                Tag::Block
                | Tag::Read
                | Tag::Store
                | Tag::Prim
                | Tag::Coerce
                | Tag::Unreachable
                | Tag::Return => {}
                _ => return,
            }
        }
    }
    for (k, &arm) in arms.iter().enumerate() {
        if !reached[k] {
            hd_mono::defaults::unreachable_arm(b, arm);
        }
    }
}

/// Root of `x`'s class in the union-find `p`, halving the path.
fn find(p: &mut [u32], mut x: u32) -> u32 {
    while p[x as usize] != x {
        p[x as usize] = p[p[x as usize] as usize];
        x = p[x as usize];
    }
    x
}

/// Joins the classes of `a` and `c` under the lower root.
fn union(p: &mut [u32], a: u32, c: u32) {
    let (a, c) = (find(p, a), find(p, c));
    p[a.max(c) as usize] = a.min(c);
}

/// Whether a local may change behind a name other than its own: a
/// closure captures it, a `&mut` of it is taken, or a `&` of it escapes.
/// A `&` lets the program write nothing (`types.mut.no-upgrade.v2`), but
/// std writes the state and value of a `std.sync` atomic or lock through
/// one (`module.rt.memory.store.shared`), so a reference that reaches a
/// call, a return, a capture or a store into memory exposes its local.
/// One that only local copies and the tuples and structs holding it carry
/// to loads does not,
/// such as the one `&.Less` stores its operand in once its `eq` is
/// copied. The checker's `CAPTURED` flags stay as the reference's former
/// closure form left them and say nothing more here.
///
/// Reference: LLVM's `CaptureTracking` (`PointerMayBeCaptured`), with the
/// copies of a reference as one class of a union-find over the values
/// and locals, since TIR locals are not SSA: a copy, a reborrow `&*r`, a
/// constructor's operand and a whole store join two classes, and an
/// escape of any member exposes every local a member lends. cost: one
/// pass over the rows and operand words, then near-constant work per
/// union and per find.
fn exposed(b: &Body) -> Vec<bool> {
    let e = exposure(b);
    (0..e.written.len())
        .map(|l| e.written[l] || e.escape[l] != NONE)
        .collect()
}

/// How a local may change behind a name other than its own ([`exposed`]).
struct Exposure {
    /// Per local: a closure captures it or a `&mut` of it is taken.
    written: Vec<bool>,
    /// Per local: where a `&` of it escapes. `NONE` nowhere, the row when
    /// one row receives every escape, [`MANY`] otherwise.
    escape: Vec<u32>,
}

/// Several rows ([`Exposure::escape`]).
const MANY: u32 = NONE - 1;

/// One escape row from two: `NONE` gives the other; two rows give [`MANY`].
fn merge_escape(a: u32, c: u32) -> u32 {
    match (a, c) {
        (NONE, x) | (x, NONE) => x,
        (x, y) if x == y => x,
        _ => MANY,
    }
}

/// [`exposed`], with each lent local's escape row.
fn exposure(b: &Body) -> Exposure {
    let n = b.len();
    let locals = b.local_ty.len();
    let mut out = vec![false; locals];
    // Union-find over values `0..n` then locals `n..n + locals`.
    let mut parent: Vec<u32> = (0..u32_of(n + locals)).collect();
    let local = |l: usize| u32_of(n + l);
    // Each `&` of a local: the reference's value, and the local.
    let mut lends: Vec<(u32, usize)> = Vec::new();
    // Each escape: the node, and the row it escapes at (`MANY` for a
    // capture).
    let mut escapes: Vec<(u32, u32)> = b.cap_local.iter().map(|l| (local(l.idx()), MANY)).collect();
    for l in &b.cap_local {
        if let Some(o) = out.get_mut(l.idx()) {
            *o = true;
        }
    }
    for i in 0..n {
        charge(1);
        let tag = b.tags[i];
        // A loan guards the reference; it passes it nowhere.
        if matches!(tag, Tag::LoanBegin | Tag::LoanClose) {
            continue;
        }
        if tag == Tag::Coerce && b.same_value_coercion(i) {
            if let Some(v) = Ref(b.data[i][0]).as_inst() {
                union(&mut parent, u32_of(i), v.0);
            }
            continue;
        }
        // A block's value is its tail's; a `Break` gives its target its
        // value; a test reads its operand, and its value is its arms'.
        if tag == Tag::Block {
            if let Some(v) = Ref(b.data[i][1]).as_inst() {
                union(&mut parent, u32_of(i), v.0);
            }
            continue;
        }
        if tag == Tag::Break {
            if let Some(v) = Ref(b.data[i][1]).as_inst()
                && let Some(&t) = b.label_inst.get(b.data[i][0] as usize)
                && (t as usize) < n
            {
                union(&mut parent, t, v.0);
            }
            continue;
        }
        if matches!(tag, Tag::Scope | Tag::Loop) {
            if (b.data[i][0] as usize) < n {
                union(&mut parent, u32_of(i), b.data[i][0]);
            }
            continue;
        }
        if matches!(tag, Tag::If | Tag::Match | Tag::SwitchTag | Tag::SwitchInt) {
            slots(b, i, |_, w, word| {
                if matches!(word, Word::Block) && (w as usize) < n {
                    union(&mut parent, u32_of(i), w);
                }
            });
            continue;
        }
        // A tuple, struct or variant holds its operands: they join it.
        if matches!(tag, Tag::NewTuple | Tag::NewStruct | Tag::NewVariant) {
            slots(b, i, |_, v, w| {
                if matches!(w, Word::Value(_))
                    && let Some(v) = Ref(v).as_inst()
                {
                    union(&mut parent, u32_of(i), v.0);
                }
            });
            continue;
        }
        // The operand word this row's own rule handles.
        let mut handled = NONE;
        let place = if matches!(tag, Tag::Read | Tag::Ref | Tag::Store) {
            b.decode_place(b.data[i][0])
        } else {
            None
        };
        if let Some(p) = place {
            let root = match p.root {
                PlaceRoot::Local(l) => Some(local(l.idx())),
                PlaceRoot::Value(v) => {
                    handled = v.0;
                    Some(v.0)
                }
                _ => None,
            };
            // Through a reference the root or a part of it holds.
            let through = p.proj.contains(&Proj::Deref);
            let shared = tag == Tag::Ref && b.data[i][1] & ref_word::MUT == 0;
            match (tag, root) {
                (_, None) => {}
                // A reborrow `&*r` is a copy of `r`.
                (Tag::Ref, Some(r)) if shared && through => union(&mut parent, u32_of(i), r),
                (Tag::Ref, Some(r)) => {
                    if let PlaceRoot::Local(l) = p.root {
                        if shared {
                            lends.push((u32_of(i), l.idx()));
                        } else if let Some(o) = out.get_mut(l.idx()) {
                            *o = true;
                        }
                    }
                    // A reference to a holder of one.
                    escapes.push((r, u32_of(i)));
                }
                // A load: the value is the referent's, not a reference
                // into the lent local (a reference the referent holds was
                // stored there whole, and a `&` of its holder escapes it).
                (Tag::Read, Some(_)) if through => {}
                // A copy of the root or of a part of it.
                (Tag::Read, Some(r)) => union(&mut parent, u32_of(i), r),
                (Tag::Store, Some(r))
                    if p.proj.is_empty() && matches!(p.root, PlaceRoot::Local(_)) =>
                {
                    handled = b.data[i][1];
                    if let Some(v) = Ref(handled).as_inst() {
                        union(&mut parent, v.0, r);
                    }
                }
                (_, Some(r)) => escapes.push((r, u32_of(i))),
            }
        }
        slots(b, i, |_, v, w| {
            if v != handled
                && matches!(w, Word::Value(_) | Word::Provider | Word::ProviderRef)
                && let Some(v) = Ref(v).as_inst()
            {
                escapes.push((v.0, u32_of(i)));
            }
        });
    }
    // Per class root: the row its escapes reach.
    let mut gone = vec![NONE; n + locals];
    for (e, row) in escapes {
        charge(1);
        if (e as usize) < gone.len() {
            let r = find(&mut parent, e) as usize;
            gone[r] = merge_escape(gone[r], row);
        }
    }
    let mut escape = vec![NONE; locals];
    for (v, l) in lends {
        charge(1);
        let at = gone[find(&mut parent, v) as usize];
        if let Some(o) = escape.get_mut(l) {
            *o = merge_escape(*o, at);
        }
    }
    Exposure {
        written: out,
        escape,
    }
}

impl<'a> Walk<'a> {
    fn new(b: &'a Body, tree: &'a Tree, access: Option<Access<'a>>) -> Self {
        let n = b.len();
        let exposed = exposed(b);
        let mut breaks = vec![(0u32, NONE); n];
        for i in 0..n {
            if b.tags[i] == Tag::Break
                && let Some(&blk) = b.label_inst.get(b.data[i][0] as usize)
                && let Some(e) = breaks.get_mut(blk as usize)
            {
                e.0 += 1;
                e.1 = b.data[i][1];
            }
        }
        let mut walk = Self {
            b,
            tree,
            access,
            keys: Keys {
                nodes: Vec::new(),
                roots: HashMap::default(),
                consts: HashMap::default(),
                children: HashMap::default(),
                watched: vec![false; b.local_ty.len()],
                fixed: Vec::new(),
            },
            tested: HashMap::default(),
            origin: (0..u32_of(n)).collect(),
            snapshots: HashMap::default(),
            through: vec![0; n],
            kill: vec![0; n],
            inner_kill: vec![0; n],
            breaks,
            now: Gen { mem: 0, loc: 0 },
            next: 0,
            stamps: vec![Gen { mem: 0, loc: 0 }; n],
            facts: HashMap::default(),
            frames: Vec::new(),
            truths: Vec::new(),
            cases: HashMap::default(),
            matches: HashMap::default(),
            arm_sets: Vec::new(),
            arm_of: HashMap::default(),
            seen: vec![0; n],
            deciders: Vec::new(),
            decided: Vec::new(),
            mapped: Vec::new(),
            carried: HashMap::default(),
            log: Vec::new(),
            opened: HashMap::default(),
            built: HashMap::default(),
            given_nodes: HashSet::default(),
            given_generation: None,
            cmp: compare::State::default(),
            single: Vec::new(),
            init: Vec::new(),
        };
        let single = single_stores(b, tree, &exposed);
        let init = initializers(b, tree, &single);
        walk.keys.fixed = fixed_locals(b, &init);
        for i in 0..n {
            charge(1);
            // Blocks are topological. Record the sole incoming value once
            // rather than chasing a scope chain again at every use.
            let [a, z] = b.data[i];
            if b.tags[i] == Tag::Scope && b.record(z).is_empty() {
                let tail = b.data[a as usize][1];
                let input = match (walk.breaks[a as usize], tail) {
                    ((0, _), w) | ((1, w), NONE) => w,
                    _ => NONE,
                };
                if let Some(&v) = walk.origin.get(input as usize) {
                    walk.origin[i] = v;
                }
            } else if b.same_value_coercion(i)
                && let Some(&v) = walk.origin.get(a as usize)
            {
                walk.origin[i] = v;
            }
            let source = if b.tags[i] == Tag::SwitchTag {
                Some(b.data[i][0])
            } else if b.tags[i] == Tag::Intrinsic
                && IntrinsicOp::from_u32(b.data[i][0]) == Some(IntrinsicOp::TagMap)
            {
                hd_tir::ir::TagMap::preview(b, b.data[i][1]).map(|(source, _)| source)
            } else {
                None
            };
            if let Some(v) = source
                && Ref(v).as_inst().is_some()
                && !walk.tested.contains_key(&v)
                && let Some(k) = walk.value_key(v, &exposed, &single)
            {
                walk.tested.insert(v, k);
                if let Some(l) = b.local_read(walk.origin[v as usize] as usize) {
                    walk.keys.root(true, l.raw(), &exposed);
                }
            }
        }
        if walk.access.is_some() {
            walk.census(&exposed, &single);
        }
        walk.single = single;
        walk.init = init;
        walk
    }

    /// What each instruction may change, and each subtree. Runs once every
    /// key exists ([`Self::seed`] adds the last).
    ///
    /// A call's write changes only a key in memory another name reaches
    /// (`Node::mem`). With no such key, every call is taken as writing,
    /// which no fact reads, and `writes` is never asked: the answer reads
    /// the callee, which would tie this body's cached result to the
    /// callee's body for nothing (rustc's queries record what they read).
    fn kills(&mut self, writes: &dyn Fn(&Callee) -> bool) {
        let (b, tree, n) = (self.b, self.tree, self.b.len());
        let asks = self.keys.nodes.iter().any(|k| k.mem);
        let every = |_: &Callee| true;
        let writes: &dyn Fn(&Callee) -> bool = if asks { writes } else { &every };
        for i in 0..n {
            charge(1);
            self.kill[i] = if self.init[i] {
                0
            } else {
                kill(b, i, &self.keys.watched, writes)
            };
        }
        // Children before parents: the kills of each subtree.
        for &x in tree.order.iter().rev() {
            let p = tree.parent[x as usize];
            if (p as usize) < n {
                self.inner_kill[p as usize] |= self.kill[x as usize] | self.inner_kill[x as usize];
            }
        }
    }

    /// The key of value `v`, which a test reads, and the read its fact
    /// rests on (the earliest in the forwarding chain). A whole read of a
    /// place, or a reference to one, stands for the place; a local set once
    /// where it is read stands for its value. `None` for a value in a
    /// global or behind a pointer.
    fn value_key(&mut self, v: u32, exposed: &[bool], single: &[(u32, u32)]) -> Option<(u32, u32)> {
        self.place_key(
            PlaceRoot::Value(Ref(v)),
            Vec::new(),
            v,
            exposed,
            single,
            true,
        )
    }

    /// The key of the place `root` then `pending` (the first step on
    /// top), which instruction `v` reads, as [`Self::value_key`] finds it.
    /// With `len`, the length of a collection (`ListLen`, a [`Check::Len`]
    /// call) is its place's [`Step::Len`]: one level, since a length is no
    /// collection.
    fn place_key(
        &mut self,
        root: PlaceRoot,
        pending: Vec<Proj>,
        v: u32,
        exposed: &[bool],
        single: &[(u32, u32)],
        len: bool,
    ) -> Option<(u32, u32)> {
        let b = self.b;
        let tree = self.tree;
        let mut since = v;
        let earlier = |a: u32, c: u32| {
            if tree.entry[c as usize] < tree.entry[a as usize] {
                c
            } else {
                a
            }
        };
        // The steps after the root, the first on top.
        let mut pending = pending;
        let mut root = root;
        // The instruction whose place the root is in.
        let mut reader = v;
        let base = loop {
            charge(1);
            match root {
                PlaceRoot::Value(r) => {
                    let i = r.as_inst().map(|i| i.0 as usize)?;
                    match b.tags[i] {
                        Tag::Read if let Some(w) = tree.fields.reaching(i) => {
                            since = earlier(since, u32_of(i));
                            root = PlaceRoot::Value(Ref(w));
                        }
                        Tag::Read if b.data[i][1] != ReadMode::Move as u32 => {
                            let p = b.decode_place(b.data[i][0])?;
                            since = earlier(since, u32_of(i));
                            pending.extend(p.proj.iter().rev());
                            root = p.root;
                            reader = u32_of(i);
                        }
                        Tag::Ref if pending.last() == Some(&Proj::Deref) => {
                            let p = b.decode_place(b.data[i][0])?;
                            pending.pop();
                            since = earlier(since, u32_of(i));
                            pending.extend(p.proj.iter().rev());
                            root = p.root;
                            reader = u32_of(i);
                        }
                        Tag::Coerce
                            if b.record(b.data[i][1]).first()
                                == Some(&(Coercion::Identity as u32)) =>
                        {
                            root = PlaceRoot::Value(Ref(b.data[i][0]));
                        }
                        Tag::Scope
                            if let Some(w) = b.wrapper_value(i)
                                && self.breaks[b.data[i][0] as usize].0 == 1 =>
                        {
                            root = PlaceRoot::Value(Ref(w));
                        }
                        // Field `k` of a struct literal is its operand `k`
                        // (store-to-load forwarding from an aggregate, as
                        // LLVM's `GVN` forwards a load from a whole store).
                        Tag::NewStruct
                            if let Some(&Proj::Field(k)) = pending.last()
                                && let Some(&w) = b.record(b.data[i][1]).get(k as usize) =>
                        {
                            pending.pop();
                            root = PlaceRoot::Value(Ref(w));
                        }
                        _ if len
                            && pending.is_empty()
                            && let Some(of) = self.length_of(i) =>
                        {
                            let (node, at) = self.place_key(
                                PlaceRoot::Value(Ref(of)),
                                Vec::new(),
                                v,
                                exposed,
                                single,
                                false,
                            )?;
                            let node = self.keys.child(node, Step::Len);
                            return Some((node, earlier(since, at)));
                        }
                        _ => {
                            let node = self.keys.root(false, r.0, exposed);
                            // A constructor's own value holds its variant
                            // wherever it is read: SCCP's constant.
                            if pending.is_empty() && b.tags[i] == Tag::NewVariant {
                                self.built.insert(node, b.data[i][0]);
                            }
                            break node;
                        }
                    }
                }
                PlaceRoot::Local(l) => {
                    let (store, w) = single.get(l.idx()).copied().unwrap_or((NONE, NONE));
                    // A local stored once, whole, and lent to nothing
                    // holds that value wherever the store dominates: a
                    // reference to a place, or a copy of one, which the
                    // rest of the chain reads as of `since`.
                    if store != NONE
                        && dominates(b, tree, store, reader)
                        && let Some(at) = Ref(w).as_inst()
                        && tree.entry[at.0 as usize] != NONE
                    {
                        since = earlier(since, at.0);
                        root = PlaceRoot::Value(Ref(w));
                    } else {
                        break self.keys.root(true, l.raw(), exposed);
                    }
                }
                PlaceRoot::Global(..) | PlaceRoot::Ptr(_) => return None,
            }
        };
        let mut node = base;
        while let Some(p) = pending.pop() {
            charge(1);
            let step = match p {
                Proj::Field(k) => Step::Field(k),
                Proj::Deref => Step::Deref,
                Proj::Variant(k) => Step::Variant(k),
            };
            node = self.keys.child(node, step);
        }
        (tree.entry[since as usize] != NONE).then_some((node, since))
    }

    fn fresh(&mut self) -> u32 {
        self.next += 1;
        self.next
    }

    /// Records each fact in `given` on its parameter's key, when the body
    /// never writes the parameter itself. One pass over the body.
    fn seed(&mut self, given: &[Given]) {
        if given.is_empty() {
            return;
        }
        let b = self.b;
        let params = hd_tir::own::params(b);
        let exposed = exposed(b);
        let mut written = vec![false; b.local_ty.len()];
        for i in 0..b.len() {
            charge(1);
            let write = match b.tags[i] {
                Tag::Store => true,
                Tag::Read => b.data[i][1] == ReadMode::Move as u32,
                _ => false,
            };
            if write
                && let Some(p) = b.decode_place(b.data[i][0])
                && let PlaceRoot::Local(l) = p.root
                && !p.proj.contains(&Proj::Deref)
                && let Some(w) = written.get_mut(l.idx())
            {
                *w = true;
            }
        }
        for g in given {
            let Some(&p) = params.get(g.param as usize) else {
                continue;
            };
            if written[p as usize] || exposed[p as usize] || g.variant >= 64 {
                continue;
            }
            let mut node = self.keys.root(true, p, &exposed);
            if g.deref {
                node = self.keys.child(node, Step::Deref);
            }
            self.built.insert(node, g.variant);
            self.given_nodes.insert(node);
        }
    }

    /// The generations after a statement that started at `before` and may
    /// kill `k` on its ways out.
    fn after(&mut self, before: Gen, k: u8) -> Gen {
        Gen {
            mem: if k & MEM != 0 {
                self.fresh()
            } else {
                before.mem
            },
            loc: if k & LOC != 0 {
                self.fresh()
            } else {
                before.loc
            },
        }
    }

    fn valid(&self, node: u32, at: Gen) -> bool {
        let n = &self.keys.nodes[node as usize];
        (!n.loc || at.loc == self.now.loc) && (!n.mem || at.mem == self.now.mem)
    }

    /// Whether the reads a fact on `node` rests on are still current.
    fn current(&self, node: u32, since: Since) -> bool {
        let n = &self.keys.nodes[node as usize];
        let stamp = |r: u32| self.stamps.get(r as usize).copied();
        (!n.loc || since.loc == NONE || stamp(since.loc).is_some_and(|g| g.loc == self.now.loc))
            && (!n.mem
                || since.mem == NONE
                || stamp(since.mem).is_some_and(|g| g.mem == self.now.mem))
    }

    /// The fact on `node` that holds at preorder number `p`.
    fn lookup(&mut self, node: u32, p: u32) -> Option<Set> {
        self.fact(node, p).map(|f| f.set)
    }

    fn fact(&mut self, node: u32, p: u32) -> Option<Fact> {
        let stack = self.facts.get_mut(&node)?;
        while stack.last().is_some_and(|f| f.hi < p) {
            charge(1);
            stack.pop();
        }
        let top = *stack.last()?;
        self.valid(node, top.at).then_some(top)
    }

    /// Records that `node` holds a variant of `set` through preorder
    /// number `hi`, as read at `since`, where the walk is at `p`.
    fn push(&mut self, (node, since): (u32, Since), set: Set, p: u32, hi: u32) {
        if hi < p || !self.current(node, since) {
            return;
        }
        self.put(node, set, p, hi, NONE);
    }

    /// Records that `node` holds a variant of `set` from here, preorder
    /// number `p`, through `hi`.
    fn put(&mut self, node: u32, set: Set, p: u32, hi: u32, constructor: u32) {
        if hi < p {
            return;
        }
        let set = match self.lookup(node, p) {
            Some(outer) => set.meet(outer),
            None => set,
        };
        let fact = Fact {
            set,
            constructor,
            hi,
            at: self.now,
        };
        self.facts.entry(node).or_default().push(fact);
        self.log.push((node, fact));
    }

    /// At `Break` `x`, preorder number `p`, the only way out of its
    /// `Scope`: the facts that hold here, the ones recorded since the
    /// `Scope` opened that are still in scope and current.
    fn exit_by(&mut self, x: usize, p: u32) {
        let Some(scope) = self.only_exit(x) else {
            return;
        };
        let Some(&from) = self.opened.get(&scope) else {
            return;
        };
        let mut facts = Vec::new();
        for k in from..self.log.len() {
            charge(1);
            let (node, f) = self.log[k];
            if f.hi >= p && self.valid(node, f.at) {
                facts.push((node, f));
            }
        }
        self.carried.insert(scope, (self.now, facts));
    }

    fn walk(&mut self) {
        let tree = self.tree;
        let b = self.b;
        for k in 0..tree.order.len() {
            let x = tree.order[k];
            let p = u32_of(k);
            while self.frames.last().is_some_and(|f| f.exit < p) {
                if let Some(f) = self.frames.pop() {
                    self.leave(&f, p);
                }
            }
            while self.deciders.last().is_some_and(|d| d.0 < p) {
                self.deciders.pop();
            }
            let i = x as usize;
            if b.tags[i] == Tag::Block {
                let owner = tree.parent[i];
                if owner == NONE {
                    // A sub-body starts fresh.
                    self.now = Gen {
                        mem: self.fresh(),
                        loc: self.fresh(),
                    };
                    if self.b.sub_root.first() == Some(&x) {
                        self.given_generation = Some(self.now);
                    }
                } else {
                    self.enter(x, owner, p);
                }
            }
            if b.tags[i] == Tag::Block {
                let owner = tree.parent[i];
                self.through[i] = if b.tags.get(owner as usize) == Some(&Tag::Scope)
                    && b.data[owner as usize][0] == x
                    && self.falls_out(owner)
                    && let Some(&end) = self.through.get(tree.parent[owner as usize] as usize)
                {
                    end
                } else {
                    tree.exit[i]
                };
            }
            self.stamps[i] = self.now;
            let tag = b.tags[i];
            if let Some(l) = b.local_read(i)
                && let Some(&node) = self.keys.roots.get(&(true, l.raw()))
                && let Some(fact) = self.fact(node, p)
            {
                self.snapshots.insert(x, fact);
            }
            if tag == Tag::SwitchTag {
                self.switch(x, p);
            } else if tag == Tag::Intrinsic
                && IntrinsicOp::from_u32(b.data[i][0]) == Some(IntrinsicOp::TagMap)
            {
                self.tag_map(x, p);
            } else if tag == Tag::Break {
                self.exit_by(i, p);
            } else if tag == Tag::Match {
                self.decision(x);
            }
            if self.access.is_some() {
                self.decide(x, p);
            }
            if self.kill[i] != 0 {
                let k = self.kill[i];
                self.now = self.after(self.now, k);
            }
            // Install after the write advances its generation, exactly
            // where the new value starts to dominate (LLVM EarlyCSE).
            if tag == Tag::Store
                && let Some((l, true)) = b.stored_local(i)
                && let Some(&node) = self.keys.roots.get(&(true, l.raw()))
                && let Some(&source) = self.origin.get(b.data[i][1] as usize)
                && b.tags[source as usize] == Tag::NewVariant
                && let variant @ 0..64 = b.data[source as usize][0]
                && let Some(&hi) = self.through.get(tree.parent[i] as usize)
            {
                self.put(node, Set::In(bit(variant)), p, hi, source);
            }
            if b.tags[i] != Tag::Block && tree.exit[i] > p {
                self.open(x);
            }
        }
    }

    /// Opens statement `x`, which runs blocks.
    fn open(&mut self, x: u32) {
        let b = self.b;
        let i = x as usize;
        let before = self.now;
        let mut start = before;
        let mut truths = [self.truths.len(); 3];
        let tag = b.tags[i];
        // A loop that may kill does on its back edge, before its body.
        if tag == Tag::Loop {
            start = self.after(before, self.inner_kill[i]);
            self.now = start;
        } else if tag == Tag::Match {
            if let Some(&d) = b.record(b.data[i][1]).first()
                && (d as usize) < b.len()
            {
                start = self.after(before, self.inner_kill[d as usize] | self.kill[d as usize]);
                self.deciders.push((self.tree.exit[d as usize], x));
            }
        } else if tag == Tag::Scope {
            self.opened.insert(x, self.log.len());
        } else if tag == Tag::If {
            let cond = b.data[i][0];
            self.truth(cond, true);
            truths[1] = self.truths.len();
            self.truth(cond, false);
            truths[2] = self.truths.len();
        } else if matches!(tag, Tag::And | Tag::Or) && self.access.is_some() {
            // The right-hand block runs where the left operand is `true`
            // for `and`, `false` for `or` ([`compare`]).
            self.short_circuit_truth(x);
            truths[1] = self.truths.len();
            truths[2] = truths[1];
        }
        self.frames.push(Frame {
            at: x,
            exit: self.tree.exit[i],
            start,
            before,
            truths,
            log: self.log.len(),
        });
    }

    /// Enters block `x`, which statement `owner` runs: an alternative
    /// starts from its test's generations, and the facts its test
    /// establishes hold in it.
    fn enter(&mut self, x: u32, owner: u32, p: u32) {
        let b = self.b;
        let o = owner as usize;
        let hi = self.tree.exit[x as usize];
        let Some(top) = self.frames.last() else {
            return;
        };
        if top.at != owner {
            return;
        }
        let (start, before, truths) = (top.start, top.before, top.truths);
        let tag = b.tags[o];
        if tag == Tag::SwitchTag {
            self.now = before;
            if let Some(&key) = self.tested.get(&b.data[o][0])
                && let Some(&Some(set)) = self.cases.get(&x)
            {
                self.push((key.0, Since::at(key.1)), set, p, hi);
            }
        } else if tag == Tag::SwitchInt {
            self.now = before;
        } else if matches!(tag, Tag::And | Tag::Or) {
            let hi = self.chain_end(owner);
            for k in truths[0]..truths[1] {
                let (node, since, set) = self.truths[k];
                self.push((node, since), set, p, hi);
            }
        } else if tag == Tag::If {
            self.now = before;
            let arms = b.record(b.data[o][1]);
            let range = if arms.first() == Some(&x) {
                truths[0]..truths[1]
            } else {
                truths[1]..truths[2]
            };
            for k in range {
                let (node, since, set) = self.truths[k];
                self.push((node, since), set, p, hi);
            }
        } else if tag == Tag::Match {
            if b.record(b.data[o][1]).first() == Some(&x) {
                return;
            }
            self.now = start;
            if let Some(&(m, k)) = self.arm_of.get(&x)
                && m == owner
                && let Some(info) = self.matches.get(&m).copied()
                && let Some(&Some(set)) = self.arm_sets.get(info.arms + k as usize)
            {
                self.push((info.key.0, Since::at(info.key.1)), set, p, hi);
            }
        }
    }

    /// Leaves statement frame `f`, at preorder number `p`: the generations
    /// after it, and the facts its ways that finish leave for the rest of
    /// its block.
    fn leave(&mut self, f: &Frame, p: u32) {
        let b = self.b;
        let i = f.at as usize;
        let finishes = |blk: u32| blk == NONE || b.ty.get(blk as usize) != Some(&Ty::NEVER);
        let sub = |blk: u32| -> u8 {
            if (blk as usize) < b.len() {
                self.kill[blk as usize] | self.inner_kill[blk as usize]
            } else {
                0
            }
        };
        let parent = self.tree.parent[i];
        let hi = if (parent as usize) < b.len() {
            self.through[parent as usize]
        } else {
            0
        };
        match b.tags[i] {
            Tag::If => {
                let arms = b.record(b.data[i][1]);
                let then = arms.first().copied().unwrap_or(NONE);
                let other = arms.get(1).copied().unwrap_or(NONE);
                let mut k = 0;
                for blk in [then, other] {
                    if finishes(blk) {
                        k |= sub(blk);
                    }
                }
                self.now = self.after(f.before, k);
                let range = match (finishes(then), finishes(other)) {
                    (true, false) => f.truths[0]..f.truths[1],
                    (false, true) => f.truths[1]..f.truths[2],
                    _ => 0..0,
                };
                for k in range {
                    let (node, since, set) = self.truths[k];
                    self.push((node, since), set, p, hi);
                }
            }
            // Only the end of its block reaches what follows: the
            // generations there hold after it.
            Tag::Scope if self.falls_out(f.at) => {}
            Tag::Scope if let Some((at, facts)) = self.carried.remove(&f.at) => {
                // Its one `Break` dominates what follows it: the facts
                // there hold after it, as of that `Break`.
                self.now = at;
                self.log.truncate(f.log);
                for (node, fact) in facts {
                    charge(1);
                    self.put(node, fact.set, p, hi, fact.constructor);
                }
            }
            Tag::Match => {
                let blocks = b.record(b.data[i][1]);
                let mut k = blocks.first().map_or(0, |&d| sub(d));
                for &arm in blocks.iter().skip(1) {
                    if finishes(arm) {
                        k |= sub(arm);
                    }
                }
                self.now = self.after(f.before, k);
                if let Some(info) = self.matches.get(&f.at).copied() {
                    let mut set: Option<Set> = None;
                    let mut all = true;
                    let mut known = true;
                    for (k, &arm) in blocks.iter().skip(1).enumerate() {
                        charge(1);
                        if !finishes(arm) {
                            all = false;
                            continue;
                        }
                        match self.arm_sets.get(info.arms + k).copied().flatten() {
                            Some(s) => set = Some(set.map_or(s, |t| t.join(s))),
                            None => known = false,
                        }
                    }
                    if !all
                        && known
                        && let Some(set) = set
                    {
                        self.push((info.key.0, Since::at(info.key.1)), set, p, hi);
                    }
                }
            }
            Tag::SwitchTag => {
                let rec = b.record(b.data[i][1]);
                let (&default, pairs) = rec.split_last().unwrap_or((&NONE, &[]));
                let mut k = 0;
                let mut set: Option<Set> = None;
                let mut all = true;
                let mut known = true;
                let mut cases = 0u64;
                for case in pairs.as_chunks::<2>().0 {
                    charge(1);
                    cases |= bit(case[0]);
                    if !finishes(case[1]) {
                        all = false;
                        continue;
                    }
                    k |= sub(case[1]);
                    if case[0] < 64 {
                        set = Some(
                            set.map_or(Set::In(bit(case[0])), |t| t.join(Set::In(bit(case[0])))),
                        );
                    } else {
                        known = false;
                    }
                }
                if default != NONE {
                    if finishes(default) {
                        k |= sub(default);
                        let s = Set::Out(cases);
                        set = Some(set.map_or(s, |t| t.join(s)));
                    } else {
                        all = false;
                    }
                }
                self.now = self.after(f.before, k);
                if !all
                    && known
                    && let Some(set) = set
                    && let Some(&key) = self.tested.get(&b.data[i][0])
                {
                    self.push((key.0, Since::at(key.1)), set, p, hi);
                }
            }
            _ => {
                let k = self.inner_kill[i];
                self.now = self.after(f.before, k);
            }
        }
        if matches!(b.tags[i], Tag::If | Tag::And | Tag::Or) {
            self.truths.truncate(f.truths[0]);
        }
    }

    /// Whether only the end of `Scope` `s`'s block leaves it: no `Break`
    /// does.
    fn falls_out(&self, s: u32) -> bool {
        let body = self.b.data[s as usize][0];
        self.breaks.get(body as usize).map(|e| e.0) == Some(0)
    }

    /// The `Scope` whose only way out `Break` `x` is: the `Scope`'s one
    /// `Break`, from a block that never falls through ([`diverges`]).
    fn only_exit(&self, x: usize) -> Option<u32> {
        let b = self.b;
        let &body = b.label_inst.get(b.data[x][0] as usize)?;
        let scope = *self.tree.parent.get(body as usize)?;
        (b.tags.get(scope as usize) == Some(&Tag::Scope)
            && b.data[scope as usize][0] == body
            && self.breaks.get(body as usize).map(|e| e.0) == Some(1)
            && diverges(b, body))
        .then_some(scope)
    }

    fn payload(&self, switch: u32, arm: u32) -> Option<u32> {
        let b = self.b;
        let tested = b.data[switch as usize][0];
        let fact = self.snapshots.get(self.origin.get(tested as usize)?)?;
        let constructor = fact.constructor as usize;
        let &[variant, fields] = b.data.get(constructor)?;
        let tail = Ref(b.data.get(arm as usize)?[1]).as_inst()?;
        let (root, hd_tir::ir::Step::Variant(tag, field)) = b.read_step(tail.0 as usize)? else {
            return None;
        };
        if root != tested || tag != variant {
            return None;
        }
        b.record(fields).get(field as usize).copied()
    }

    fn tag_map(&mut self, row: u32, preorder: u32) {
        let i = row as usize;
        let record = self.b.data[i][1];
        let Some((source, _)) = hd_tir::ir::TagMap::preview(self.b, record) else {
            return;
        };
        let Some(&(node, since)) = self.tested.get(&source) else {
            return;
        };
        if !self.valid(node, self.stamps[since as usize]) {
            return;
        }
        let built = (!self.given_nodes.contains(&node)
            || self.given_generation.is_some_and(|at| self.valid(node, at)))
        .then(|| self.built.get(&node).copied())
        .flatten();
        let variant = built.or_else(|| match self.lookup(node, preorder) {
            Some(Set::In(mask)) if mask.is_power_of_two() => Some(mask.trailing_zeros()),
            _ => None,
        });
        if let Some(variant) = variant
            && let Some(bits) = hd_tir::ir::TagMap::at_record(self.b, record, variant)
        {
            self.mapped.push((row, bits));
        }
    }

    /// At switch `s`: folds it where a fact decides it, and records the
    /// variants each of its blocks runs for.
    fn switch(&mut self, s: u32, p: u32) {
        let b = self.b;
        let i = s as usize;
        let rec = b.record(b.data[i][1]);
        // The switch tests the value it reads, which stands for its place
        // only while nothing changed the place since the read.
        let v = b.data[i][0];
        let known = self
            .origin
            .get(v as usize)
            .and_then(|r| self.snapshots.get(r))
            .map(|f| f.set);
        if let Some(set) = known.or_else(|| {
            let &(node, since) = self.tested.get(&v)?;
            if !self.valid(node, self.stamps[since as usize]) {
                return None;
            }
            match self.built.get(&node) {
                Some(&v) if v < 64 => Some(Set::In(bit(v))),
                _ => self.lookup(node, p),
            }
        }) && let Some(blk) = target(rec, set)
            && rec != [blk]
        {
            let m = self
                .deciders
                .last()
                .filter(|d| d.0 >= p)
                .map_or(NONE, |d| d.1);
            self.decided.push((s, blk, m));
        }
        let Some((&default, pairs)) = rec.split_last() else {
            return;
        };
        let mut cases = 0u64;
        for case in pairs.as_chunks::<2>().0 {
            charge(1);
            cases |= bit(case[0]);
            let one = (case[0] < 64).then(|| Set::In(bit(case[0])));
            let e = self.cases.entry(case[1]).or_insert(Some(Set::In(0)));
            *e = match (*e, one) {
                (Some(a), Some(c)) => Some(a.join(c)),
                _ => None,
            };
        }
        if default != NONE {
            let e = self.cases.entry(default).or_insert(Some(Set::In(0)));
            *e = e.map(|a| a.join(Set::Out(cases)));
        }
    }

    /// At `match` `m`: the variants of its tested place that reach each
    /// arm, from the first switch of its decision. Each target block is
    /// scanned once, past any `match` inside it.
    fn decision(&mut self, m: u32) {
        let b = self.b;
        let tree = self.tree;
        let blocks = b.record(b.data[m as usize][1]);
        let Some((&decision, arms)) = blocks.split_first() else {
            return;
        };
        for (k, &arm) in arms.iter().enumerate() {
            self.arm_of.insert(arm, (m, u32_of(k)));
        }
        if b.tags.get(decision as usize) != Some(&Tag::Block) {
            return;
        }
        let mut switch = None;
        for &x in b.record(b.data[decision as usize][0]) {
            charge(1);
            match b.tags[x as usize] {
                Tag::Block | Tag::Read | Tag::Coerce | Tag::Prim => {}
                Tag::SwitchTag => {
                    switch = Some(x);
                    break;
                }
                _ => break,
            }
        }
        let Some(s) = switch else {
            return;
        };
        let Some(&key) = self.tested.get(&b.data[s as usize][0]) else {
            return;
        };
        let rec = b.record(b.data[s as usize][1]);
        let Some((&default, pairs)) = rec.split_last() else {
            return;
        };
        let n = arms.len();
        let mut ins = vec![0u64; n];
        let mut big = vec![false; n];
        let mut by_default = vec![false; n];
        let mut reach: HashMap<u32, Vec<u32>> = HashMap::default();
        let mut reached = |blk: u32| -> Vec<u32> {
            if let Some(r) = reach.get(&blk) {
                return r.clone();
            }
            let mut out = Vec::new();
            if (blk as usize) < b.len() && tree.entry[blk as usize] != NONE {
                let (lo, hi) = (tree.entry[blk as usize], tree.exit[blk as usize]);
                let mut q = lo;
                while q <= hi {
                    charge(1);
                    let y = tree.order[q as usize] as usize;
                    let tag = b.tags[y];
                    if tag == Tag::ToArm {
                        out.push(b.data[y][0]);
                    } else if tag == Tag::Guard {
                        out.extend(b.record(b.data[y][1]).first().copied());
                    // Another match's arms are its own.
                    } else if tag == Tag::Match {
                        q = tree.exit[y] + 1;
                        continue;
                    }
                    q += 1;
                }
            }
            reach.insert(blk, out.clone());
            out
        };
        let mut cases = 0u64;
        for case in pairs.as_chunks::<2>().0 {
            cases |= bit(case[0]);
            for k in reached(case[1]) {
                let k = k as usize;
                if k < n {
                    if case[0] < 64 {
                        ins[k] |= bit(case[0]);
                    } else {
                        big[k] = true;
                    }
                }
            }
        }
        if default != NONE {
            for k in reached(default) {
                if let Some(d) = by_default.get_mut(k as usize) {
                    *d = true;
                }
            }
        }
        let start = self.arm_sets.len();
        for k in 0..n {
            self.arm_sets.push(if by_default[k] {
                Some(Set::Out(cases & !ins[k]))
            } else if big[k] {
                None
            } else {
                Some(Set::In(ins[k]))
            });
        }
        self.matches.insert(m, MatchInfo { key, arms: start });
    }

    /// The facts value `cond` gives where it is `t`: through `not`, `and`,
    /// `or`, an identity conversion and a block's or wrapper `Scope`'s one
    /// value, down to a `match` whose arms make constants. Each operator is
    /// followed once per polarity in the whole body.
    fn truth(&mut self, cond: u32, t: bool) {
        self.truth_in(cond, t, 0);
    }

    /// [`Self::truth`] for one kind of consumer: `mode` 0 for an `if`, 1
    /// for a short-circuit operator's right-hand block, each followed once
    /// per operator and polarity.
    fn truth_in(&mut self, cond: u32, t: bool, mode: u8) {
        let b = self.b;
        let mut work = vec![(cond, t)];
        while let Some((w, t)) = work.pop() {
            let Some(i) = Ref(w).as_inst().map(|i| i.0 as usize) else {
                continue;
            };
            if i >= b.len() {
                continue;
            }
            let mark = 1u8 << (u8::from(t) + 2 * mode);
            if self.seen[i] & mark != 0 {
                continue;
            }
            self.seen[i] |= mark;
            charge(1);
            let [a, c] = b.data[i];
            let tag = b.tags[i];
            if tag == Tag::Scope {
                if let Some(v) = b.wrapper_value(i)
                    && self.breaks[a as usize].0 == 1
                {
                    work.push((v, t));
                } else if b.record(c).is_empty() {
                    work.push((a, t));
                }
            } else if tag == Tag::Block {
                let (n, v) = self.breaks[i];
                if n == 0 && c != NONE {
                    work.push((c, t));
                } else if n == 1 && c == NONE && v != NONE {
                    work.push((v, t));
                }
            } else if tag == Tag::Coerce
                && b.record(c).first() == Some(&(Coercion::Identity as u32))
            {
                work.push((a, t));
            } else if tag == Tag::Prim
                && PrimOp::from_u32(a) == Some(PrimOp::Not)
                && b.ty[i] == Ty::BOOL
            {
                if let &[x] = b.record(c) {
                    work.push((x, !t));
                }
            } else if tag == Tag::And && t {
                work.extend([(a, true), (c, true)]);
            } else if tag == Tag::Or && !t {
                work.extend([(a, false), (c, false)]);
            } else if tag == Tag::Match && b.ty[i] == Ty::BOOL {
                self.match_truth(i, t);
            } else if tag == Tag::Prim {
                self.compare_truth(i, t);
            }
        }
    }

    /// The fact `match` `m`, whose arms make `bool`s, gives where its value
    /// is `t`: its tested place holds a variant that reaches an arm that
    /// finishes and may make `t`.
    fn match_truth(&mut self, m: usize, t: bool) {
        let b = self.b;
        let Some(info) = self.matches.get(&u32_of(m)).copied() else {
            return;
        };
        let mut set: Option<Set> = None;
        for (k, &arm) in b.record(b.data[m][1]).iter().skip(1).enumerate() {
            charge(1);
            if b.ty.get(arm as usize) == Some(&Ty::NEVER) {
                continue;
            }
            if constant_bool(b, arm) == Some(!t) {
                continue;
            }
            let Some(s) = self.arm_sets.get(info.arms + k).copied().flatten() else {
                return;
            };
            set = Some(set.map_or(s, |u| u.join(s)));
        }
        if let Some(set) = set {
            self.truths.push((info.key.0, Since::at(info.key.1), set));
        }
    }
}

/// The constant an arm block of no statements makes, if it makes a `bool`
/// constant.
fn constant_bool(b: &Body, arm: u32) -> Option<bool> {
    let i = arm as usize;
    if b.tags.get(i) != Some(&Tag::Block) {
        return None;
    }
    let [list, tail] = b.data[i];
    if b.record(list)
        .iter()
        .any(|&m| b.tags[m as usize] != Tag::Block)
    {
        return None;
    }
    let row = Ref(tail)
        .as_inst()
        .is_none()
        .then_some(tail & !Ref::CONST_BIT)?;
    let &(ty, bits) = b.consts.get(row as usize)?;
    (ty == Ty::BOOL).then_some(bits != 0)
}

/// Whether block `blk` never falls through: it is `never`, or one of its
/// statements is (its member blocks are other statements' arms).
fn diverges(b: &Body, blk: u32) -> bool {
    let i = blk as usize;
    b.ty.get(i) == Some(&Ty::NEVER)
        || b.record(b.data[i][0]).iter().any(|&m| {
            charge(1);
            b.tags[m as usize] != Tag::Block && b.ty[m as usize] == Ty::NEVER
        })
}

/// Each local's one whole store and its value, where it is the local's
/// only write and nothing else can change the local, `(NONE, NONE)` for
/// any other local. A read the store dominates sees that value.
///
/// Before ownership a list's elements are its local's value
/// (`types.coll.element-place`), so a store to `[$l [i]]` writes `$l` as a store
/// to `[$l .f]` does, and so does a move out of any part of it. A store
/// through a dereference writes the referent, not `$l`.
fn single_stores(b: &Body, tree: &Tree, exposed: &[bool]) -> Vec<(u32, u32)> {
    // Per local: its whole store and value, `NONE` before the first,
    // `MANY` after a second write of any kind.
    const MANY: u32 = NONE - 1;
    let mut out = vec![(NONE, NONE); b.local_ty.len()];
    for i in 0..b.len() {
        charge(1);
        let write = match b.tags[i] {
            Tag::Store => true,
            Tag::Read if b.data[i][1] == ReadMode::Move as u32 => false,
            _ => continue,
        };
        let Some(p) = b.decode_place(b.data[i][0]) else {
            continue;
        };
        let PlaceRoot::Local(l) = p.root else {
            continue;
        };
        if p.proj.contains(&Proj::Deref) {
            continue;
        }
        let Some(o) = out.get_mut(l.idx()) else {
            continue;
        };
        *o = if write && p.proj.is_empty() && o.0 == NONE {
            (u32_of(i), b.data[i][1])
        } else {
            (MANY, NONE)
        };
    }
    for (l, o) in out.iter_mut().enumerate() {
        if o.0 == MANY
            || o.1 == NONE
            || exposed[l]
            || b.local_flags[l] & local_flags::PARAM != 0
            || tree.entry.get(o.0 as usize).is_none_or(|&e| e == NONE)
        {
            *o = (NONE, NONE);
        }
    }
    out
}

/// The stores that initialize their local: its one whole store, which
/// dominates every other access to it. No key reads the local before
/// that store, so it changes no fact (an SSA definition, which LLVM's
/// `ConstraintElimination` never treats as a clobber).
fn initializers(b: &Body, tree: &Tree, single: &[(u32, u32)]) -> Vec<bool> {
    let mut ok: Vec<bool> = single.iter().map(|s| s.0 != NONE).collect();
    for i in 0..b.len() {
        charge(1);
        if b.tags[i].operands().0 != Op::Place {
            continue;
        }
        if let Some(p) = b.decode_place(b.data[i][0])
            && let PlaceRoot::Local(l) = p.root
            && let Some(o) = ok.get_mut(l.idx())
            && *o
        {
            let store = single[l.idx()].0;
            *o = store == u32_of(i) || dominates(b, tree, store, u32_of(i));
        }
    }
    let mut out = vec![false; b.len()];
    for (l, &(store, _)) in single.iter().enumerate() {
        if ok[l] {
            out[store as usize] = true;
        }
    }
    out
}

/// The locals no store or move but their initializer writes, by the
/// rule [`kill`] gives [`LOC`] by: a parameter never stored, a binding set
/// once. Such a local is an SSA value, so a key reading it needs no local
/// generation, and a store to another local leaves its facts. Memory is
/// not the local: a key that reaches memory through it keeps `mem`.
fn fixed_locals(b: &Body, init: &[bool]) -> Vec<bool> {
    let mut fixed = vec![true; b.local_ty.len()];
    for i in 0..b.len() {
        charge(1);
        let writes = b.tags[i] == Tag::Store
            || (b.tags[i] == Tag::Read && b.data[i][1] == ReadMode::Move as u32);
        if !writes || init[i] {
            continue;
        }
        let Some(p) = b.decode_place(b.data[i][0]) else {
            // Any local.
            return vec![false; fixed.len()];
        };
        if let PlaceRoot::Local(l) = p.root
            && !p.proj.contains(&Proj::Deref)
            && let Some(f) = fixed.get_mut(l.idx())
        {
            *f = false;
        }
    }
    fixed
}

/// What instruction `i` may change: memory another name reaches ([`MEM`]),
/// or a local a key reads ([`LOC`]).
fn kill(b: &Body, i: usize, watched: &[bool], writes: &dyn Fn(&Callee) -> bool) -> u8 {
    let [a, w] = b.data[i];
    let local_write = |word: u32| -> u8 {
        match b.decode_place(word) {
            Some(p) => match p.root {
                PlaceRoot::Local(l) if !p.proj.contains(&Proj::Deref) => {
                    if watched.get(l.idx()).copied().unwrap_or(true) {
                        LOC
                    } else {
                        0
                    }
                }
                _ => MEM,
            },
            None => MEM | LOC,
        }
    };
    match b.tags[i] {
        Tag::Store => local_write(a),
        // A move out of memory or of a value writes no byte: only a
        // local it empties changes, as one a key reads.
        Tag::Read if w == ReadMode::Move as u32 => match b.decode_place(a) {
            Some(p) if !matches!(p.root, PlaceRoot::Local(_)) || p.proj.contains(&Proj::Deref) => 0,
            _ => local_write(a),
        },
        Tag::Read
        | Tag::Ref
        | Tag::Prim
        | Tag::And
        | Tag::Or
        | Tag::Is
        | Tag::Coerce
        | Tag::NewStruct
        | Tag::CopyStruct
        | Tag::NewVariant
        | Tag::NewTuple
        | Tag::Closure
        | Tag::ItemRef
        | Tag::ProviderGet
        | Tag::ContextNew
        | Tag::With
        | Tag::Hole
        | Tag::Poison
        | Tag::RefIdentity
        | Tag::RefDyn
        | Tag::Block
        | Tag::Scope
        | Tag::Defer
        | Tag::If
        | Tag::Loop
        | Tag::Break
        | Tag::Continue
        | Tag::Return
        | Tag::Unreachable
        | Tag::Match
        | Tag::SwitchTag
        | Tag::SwitchInt
        | Tag::Guard
        | Tag::ToArm
        | Tag::LoanBegin
        | Tag::LoanEnd
        | Tag::LoanClose
        | Tag::OwnLoans => 0,
        Tag::Call => match b.callee(i) {
            Some(c) if !writes(&c) => 0,
            _ => MEM,
        },
        Tag::Intrinsic => match IntrinsicOp::from_u32(a) {
            Some(
                IntrinsicOp::StrIndex
                | IntrinsicOp::StrConcat
                | IntrinsicOp::StrEq
                | IntrinsicOp::ParamOwned
                | IntrinsicOp::CellFlag
                | IntrinsicOp::TagMap,
            ) => 0,
            _ => MEM,
        },
        Tag::Vector if VecOp::from_u32(a) != Some(VecOp::Store) => 0,
        // A call of a value, a suspension, a default's call, and the
        // ownership passes' statements, which this pass never sees.
        _ => MEM,
    }
}

/// The variants a caller's call sites give their callees' parameters
/// ([`Given`]): an argument that is a constructor's value (`NewVariant`)
/// or a shared reference to a place holding one, followed through locals
/// stored once and never exposed ([`single_stores`]), struct literals'
/// fields and same-value coercions, as [`Walk::value_key`] follows a
/// test's operand. A place such a reference names is a local nothing but
/// its one store writes, so no write reaches it during the call either.
/// A local whose `&` escapes counts only for the one call that receives
/// every escape: nothing before that call can write it, and in the
/// callee's copy a write through the reference kills the fact as any
/// write through a parameter does ([`exposure`]).
///
/// Each value is resolved once, in evaluation order, and memoized: a
/// value's source ([`Self::source`]) is the row it copies, and a
/// reference's referent ([`Self::referent`]) the source of the place it
/// names. A read of a once-stored local, a struct field or a referent
/// then takes one memoized step, so a chain of any length costs O(1)
/// per link, as value numbering resolves a copy chain in one pass over
/// the dominator tree.
///
/// Cost: one topology, block tree and store pass over the caller, then
/// one pass over the rows and their places' steps, built once per
/// inlining round; each argument then costs O(1).
pub struct Arguments {
    /// Per row: the row whose value it copies (itself when none), or
    /// `NONE` outside the tree.
    source: Vec<u32>,
    /// Per `Ref` row: the source of the place it names, or `NONE`.
    referent: Vec<u32>,
    /// Per row: the one call its source holds for ([`Exposure::escape`]),
    /// `NONE` for every call; the same for its referent.
    needs: Vec<(u32, u32)>,
    tree: Tree,
}

impl Arguments {
    #[must_use]
    pub fn new(b: &Body) -> Self {
        let topo = Topology::new(b);
        let tree = Tree::new(b, &topo);
        let exposure = exposure(b);
        let single = single_stores(b, &tree, &exposure.written);
        let n = b.len();
        let mut out = Self {
            source: vec![NONE; n],
            referent: vec![NONE; n],
            needs: vec![(NONE, NONE); n],
            tree,
        };
        // Evaluation order: a value comes before its users, and a store
        // that dominates a read before the read, so what a row resolves
        // through is resolved first; anything else stays unknown.
        for k in 0..out.tree.order.len() {
            charge(1);
            let i = out.tree.order[k] as usize;
            let at = u32_of(i);
            let (x, need) = match b.tags[i] {
                Tag::Coerce if b.same_value_coercion(i) => {
                    Ref(b.data[i][0]).as_inst().and_then(|v| out.known(v.0))
                }
                Tag::Read if let Some(w) = out.tree.fields.reaching(i) => {
                    Ref(w).as_inst().and_then(|v| out.known(v.0))
                }
                Tag::Read if b.data[i][1] != ReadMode::Move as u32 => b
                    .decode_place(b.data[i][0])
                    .and_then(|p| out.place(b, &single, &exposure.escape, &p, at)),
                _ => None,
            }
            .unwrap_or((at, NONE));
            out.source[i] = x;
            out.needs[i].0 = need;
            if b.tags[i] == Tag::Ref
                && let Some(p) = b.decode_place(b.data[i][0])
                && let Some((x, need)) = out.place(b, &single, &exposure.escape, &p, at)
            {
                out.referent[i] = x;
                out.needs[i].1 = need;
            }
        }
        out
    }

    /// The resolved source of row `v` and the call it holds for, when
    /// it is.
    fn known(&self, v: u32) -> Option<(u32, u32)> {
        let x = *self.source.get(v as usize)?;
        (x != NONE).then(|| (x, self.needs[v as usize].0))
    }

    /// The source of the value place `p` holds where row `reader` reads
    /// it, and the call that holds for: its root's, then one memoized
    /// step per projection.
    fn place(
        &self,
        b: &Body,
        single: &[(u32, u32)],
        escape: &[u32],
        p: &Place,
        reader: u32,
    ) -> Option<(u32, u32)> {
        let (mut x, mut need) = match p.root {
            PlaceRoot::Value(v) => self.known(v.as_inst()?.0)?,
            PlaceRoot::Local(l) => {
                let (store, w) = single.get(l.idx()).copied()?;
                if store == NONE || !dominates(b, &self.tree, store, reader) {
                    return None;
                }
                let (x, need) = self.known(Ref(w).as_inst()?.0)?;
                (x, merge_escape(need, escape.get(l.idx()).copied()?))
            }
            PlaceRoot::Global(..) | PlaceRoot::Ptr(_) => return None,
        };
        for step in &p.proj {
            charge(1);
            let i = x as usize;
            let (y, more) = match (*step, b.tags[i]) {
                (Proj::Field(k), Tag::NewStruct) => {
                    let w = *b.record(b.data[i][1]).get(k as usize)?;
                    self.known(Ref(w).as_inst()?.0)?
                }
                (Proj::Deref, Tag::Ref) if self.referent[i] != NONE => {
                    (self.referent[i], self.needs[i].1)
                }
                _ => return None,
            };
            (x, need) = (y, merge_escape(need, more));
        }
        (need != MANY).then_some((x, need))
    }

    /// What call `call`'s arguments give its callee's parameters, by
    /// position.
    #[must_use]
    pub fn given(&self, b: &Body, call: usize) -> Vec<Given> {
        let mut out = Vec::new();
        if self.tree.entry.get(call).is_none_or(|&e| e == NONE) {
            return out;
        }
        for (k, &arg) in b.call_args(call).iter().enumerate() {
            charge(1);
            let Some((x, need)) = Ref(arg).as_inst().and_then(|v| self.known(v.0)) else {
                continue;
            };
            let x = x as usize;
            let here = |need: u32| need == NONE || need == u32_of(call);
            // The argument a constructor made, or the place a reference
            // to one names.
            let found = if !here(need) {
                None
            } else if b.tags[x] == Tag::NewVariant {
                Some((false, x))
            } else if b.tags[x] == Tag::Ref && self.referent[x] != NONE && here(self.needs[x].1) {
                let r = self.referent[x] as usize;
                (b.tags[r] == Tag::NewVariant).then_some((true, r))
            } else {
                None
            };
            if let Some((deref, r)) = found {
                out.push(Given {
                    param: u32_of(k),
                    deref,
                    variant: b.data[r][0],
                });
            }
        }
        out
    }
}
