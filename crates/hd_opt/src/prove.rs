//! Bounds-check elimination over owned TIR (step 6 of
//! the backend-neutral TIR record (git history at 1586da9d4), #2175). Each element step of
//! a place is checked until a proof here clears its check
//! ([`hd_tir::ir::place::ELEM_UNCHECKED`]); the backend writes the check
//! only where the bit is clear. Go's `prove.go` folds its explicit
//! `IsInBounds` values the same way, from induction variables it finds
//! per loop (`findIndVar`), as the rising proof here does.
//!
//! It runs after the ownership passes, whose hoisted `IsUnique` may
//! replace a buffer, so a proof sees the final reads and writes.
//!
//! The proofs:
//! - an element of a private local list that a call already received in
//!   the same straight-line run, at the same index
//!   ([`ElementChecks::repeats_bounds`]);
//! - per loop, each element or `std.simd` access whose index the loop's
//!   table of interval facts bounds ([`table`], #2730): a tested index
//!   below an unchanged list's length, a falling index below an index an
//!   earlier access checked, an offset load within a string, and, in
//!   release, a masked index `y & (xs.len() - 1)` behind a test that the
//!   length is above zero, and an index below a count the list was built
//!   with ([`lengths`]).
//!
//! In release, an access whose list and index an identical dominating
//! check covers, nothing on the way changing either ([`dominated`],
//! #2882).
//!
//! In release, each signed `/` and `%` whose operands an integer range
//! proof shows nonnegative divides unsigned ([`signs`], #2922).
//!
//! In release, a loop that writes no memory then reads each load through
//! a reference, and each element prefix whose list and index it never
//! changes (#2935), once before it, and loses each `if i >= n: panic`
//! guard its test decides ([`loop_loads`], #2368).
//!
//! A list keeps its length where the hoisting pass's region row says so
//! (`Body::stable_lists`). Cost: one pass over the body for its stores,
//! the dominance and loop forest once per body with a loop
//! ([`Nest`]), and per loop the cheap tests, then one walk of its body
//! only once they pass.

use hd_base::LocalId;
use hd_base::SliceSort as _;
use hd_tir::ir::{
    Body, Callee, Coercion, IntrinsicOp, LocalStores, NONE, Nest, Place, PlaceRoot, PrimOp, Proj,
    ReadMode, Ref, Step, Tag, Topology, loan_word, local_flags,
};
use hd_tir::own::ElementChecks;
use hd_types::{Prim, Ty};

mod clamp;
mod dominated;
mod lengths;
mod load_reuse;
mod loop_loads;
mod places;
mod room;
mod signs;
mod table;
mod vectors;

/// The type and call facts the proofs read, which the backend's layout
/// decides: the driver answers them from `hd_layout` and the call record.
pub trait Cx {
    /// Whether `t` is a `List`.
    fn list(&self, t: Ty) -> bool;
    /// Whether the ownership passes track a value of `t`.
    fn tracked(&self, t: Ty) -> bool;
    /// Whether the elements of list type `t` are tracked.
    fn elems_tracked(&self, t: Ty) -> bool;
    /// The element type of list type `t`; `None` proves nothing behind
    /// an element.
    fn elem(&self, _t: Ty) -> Option<Ty> {
        None
    }
    /// The name of a hidden local holding a list's length.
    fn length_name(&self) -> hd_base::Symbol;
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
    /// Whether a call of `callee` keeps the length of the list its
    /// argument `k` lends: a std method that changes elements only
    /// (`hd_resolve::KnownItems::list_keeps_length`). `false` proves
    /// nothing.
    fn keeps_length(&self, _callee: &Callee, _k: usize) -> bool {
        false
    }
    /// The lane count of `std.simd` vector or mask type `t`; `None`
    /// proves nothing of its accesses.
    fn vector_lanes(&self, _t: Ty) -> Option<u32> {
        None
    }
}

/// Clears the bounds check of each element access `b` proves in range.
/// `release` enables the masked index ([`table`]). A sub-body with an await point is
/// left alone: a resume enters its blocks in the middle, where the
/// dominance the proofs read does not hold. One with none runs straight
/// through, even as a suspending function's (an entry `main!` that never
/// awaits runs as a plain function).
///
/// # Errors
/// The splice of the header statements failing, a malformed body.
pub fn run(b: &mut Body, cx: &dyn Cx, release: bool) -> Result<(), String> {
    let checks = ElementChecks::new(b);
    for i in 0..b.len() {
        if checks.repeats_bounds(i) {
            b.uncheck_elem(i, 0);
        }
    }
    let mut proven = Vec::new();
    let mut room = Vec::new();
    let mut headers = Vec::new();
    let dominated = release && dominated::candidates(b);
    let divides = release && signs::divides(b);
    let facts = (dominated || divides || b.tags.contains(&Tag::Loop)).then(|| BodyFacts::new(b));
    if let Some(f) = &facts {
        if divides {
            signs::run(b, f);
        }
        if dominated {
            proven.extend(dominated::proofs(b, &f.topo, &f.nest, &f.awaits, &|i| {
                call_writes(b, cx, i)
            }));
        }
        for l in (0..b.len()).filter(|&l| b.tags[l] == Tag::Loop) {
            let sub = f.topo.sub[l];
            if f.awaits[sub as usize] {
                continue;
            }
            let cell = |local| stored(b, sub, local);
            let lists = f.lists(b, cx, &cell);
            proven.extend(lists.proofs(hd_tir::ir::u32_of(l), release));
            if release {
                room.extend(lists.room(hd_tir::ir::u32_of(l)));
            }
            headers.extend(lists.kept(hd_tir::ir::u32_of(l)));
        }
        headers = outermost(headers, &f.topo, &f.nest);
        uses(b, cx, &f.topo, &mut headers);
    }
    for p in room {
        b.data[p][0] |= IntrinsicOp::ROOM;
    }
    // Two proofs may clear one access; each record is copied once.
    proven.sort_stable();
    proven.dedup();
    for i in proven {
        // A vector access's check is its operation's (`vectors`).
        if b.tags[i] == Tag::Vector {
            b.data[i][0] |= hd_tir::ir::VecOp::UNCHECKED;
            continue;
        }
        uncheck_first(b, i);
    }
    if let Some(f) = &facts
        && !headers.is_empty()
    {
        root_at_headers(b, cx, &f.topo, &headers)?;
        // The kept lists' accesses now root at their headers, values
        // nothing stores, so a dominating access of the same header and
        // index covers one whose list was a frame or captured local.
        if release && dominated::candidates(b) {
            let f = BodyFacts::new(b);
            let found =
                dominated::proofs(b, &f.topo, &f.nest, &f.awaits, &|i| call_writes(b, cx, i));
            for i in found {
                uncheck_first(b, i);
            }
        }
    }
    if release {
        loop_loads::run(b, cx)?;
        load_reuse::run(b, cx)?;
    }
    Ok(())
}

/// Clears the check of access `i`'s first element step: `[x [%i] ..]`,
/// `[$l * .xs [%i] ..]`.
fn uncheck_first(b: &mut Body, i: usize) {
    if let Some(k) = b
        .decode_place(b.data[i][0])
        .and_then(|p| p.proj.iter().position(|s| matches!(s, Proj::Elem(_))))
    {
        b.uncheck_elem(i, k);
    }
}

/// Whether call `i` may write memory its caller reaches: what its write
/// summary says, and nothing when it panics or is a pure intrinsic (as
/// [`loop_loads`] reads it).
fn call_writes(b: &Body, cx: &dyn Cx, i: usize) -> bool {
    let callee = b.callee(i);
    let name = callee.as_ref().and_then(|c| cx.intrinsic(c));
    !name.is_some_and(|n| n == "panic" || loop_loads::PURE.contains(&&*n))
        && callee.is_none_or(|c| cx.call_writes(&c))
}

/// A list loop `l` keeps whole (a `Body::stable_lists` row with its
/// buffer bit): its header becomes value `%h`, which the loop's element
/// accesses root at, and its length a local written before the loop,
/// which they are checked against and its `ListLen`s read (#2175).
struct Header {
    l: u32,
    root: ListRoot,
    /// The row's place word and the list's type.
    word: u32,
    ty: Ty,
    /// The hoisted `IsUnique` whose value is the header after its check;
    /// with none, a new `Read borrow` of the place before the loop.
    unique: Option<u32>,
    /// Where the length is written: before the loop's hoisted checks,
    /// which a copy keeps the length across, so they stay guarded.
    at: (u32, u32),
    /// The loop's element accesses and `ListLen`s of the list.
    uses: Vec<u32>,
}

/// The headers whose list no enclosing loop already keeps: loops in
/// preorder (an outer loop starts no later and ends later), with per list
/// the stack of loops keeping it that may still enclose the next.
/// O(headers log headers).
fn outermost(mut headers: Vec<Header>, topo: &Topology, nest: &Nest) -> Vec<Header> {
    headers.sort_stable_by_key(|h| (topo.first[h.l as usize], std::cmp::Reverse(h.l)));
    let mut open: hd_base::HashMap<ListRoot, Vec<u32>> = hd_base::HashMap::default();
    headers.retain(|h| {
        let stack = open.entry(h.root.clone()).or_default();
        while stack.last().is_some_and(|&o| !nest.in_loop(h.l, o)) {
            stack.pop();
        }
        let kept = stack.is_empty();
        stack.push(h.l);
        kept
    });
    headers
}

/// Each header's element accesses and `ListLen`s of its list in its loop:
/// one pass over the body, each access's list looked up by its root, then
/// the loop holding it among that list's loops, which [`outermost`] left
/// disjoint, by binary search over their spans (`first..loop`).
/// O(instructions × log headers).
fn uses(b: &Body, cx: &dyn Cx, topo: &Topology, headers: &mut [Header]) {
    let mut spans: hd_base::HashMap<ListRoot, Vec<(u32, u32, usize)>> = hd_base::HashMap::default();
    for (k, h) in headers.iter().enumerate() {
        let span = (topo.first[h.l as usize], h.l, k);
        spans.entry(h.root.clone()).or_default().push(span);
    }
    for row in spans.values_mut() {
        row.sort_stable();
    }
    scans(b.len());
    for i in 0..b.len() {
        let root = match b.tags[i] {
            Tag::Intrinsic if IntrinsicOp::from_u32(b.data[i][0]) == Some(IntrinsicOp::ListLen) => {
                b.record(b.data[i][1])
                    .first()
                    .and_then(|&r| list_root(b, cx, r))
            }
            // `[%xs [%i] ..]`, or a place rooted at a local.
            Tag::Read | Tag::Store => match b.decode_place(b.data[i][0]) {
                Some(Place {
                    root: PlaceRoot::Value(v),
                    proj,
                }) if matches!(proj.first(), Some(Proj::Elem(_))) => list_root(b, cx, v.0),
                _ => rooted_elem(b, i).map(|(root, _)| root),
            },
            _ => None,
        };
        let x = hd_tir::ir::u32_of(i);
        if let Some(row) = root.and_then(|r| spans.get(&r))
            && let Some(&(_, l, k)) = row[..row.partition_point(|s| s.0 <= x)].last()
            && x < l
        {
            headers[k].uses.push(x);
        }
    }
}

/// Writes each header's length local and statements before its loop, in
/// one splice, and roots its loop's accesses at `%h`: an element access
/// becomes `[%h [%i] ..]`, checked against the length local unless a
/// proof cleared it, and a `ListLen` a read of the local. O(instructions
/// plus the headers' uses).
fn root_at_headers(
    b: &mut Body,
    cx: &dyn Cx,
    topo: &Topology,
    headers: &[Header],
) -> Result<(), String> {
    use hd_tir::ir::place;
    let n = b.len();
    let mut inserts = Vec::new();
    for h in headers {
        let len = new_local(
            b,
            usize_ty(),
            cx.length_name(),
            b.local_syn[h.root.local as usize],
        );
        // Insertion `k` is value `n + k` (`insert_batch`).
        let read = hd_tir::ir::u32_of(n + inserts.len());
        let rec = b.push_record(&[read]);
        let syn = b.syn[h.l as usize];
        for (tag, data, ty) in [
            (Tag::Read, [h.word, ReadMode::Borrow as u32], h.ty),
            (
                Tag::Intrinsic,
                [IntrinsicOp::ListLen as u32, rec],
                usize_ty(),
            ),
            (Tag::Store, [len | place::BARE_LOCAL, read + 1], Ty::VOID),
        ] {
            let (block, pos) = h.at;
            inserts.push(hd_tir::own::BatchInsert {
                block,
                pos,
                tag,
                data,
                ty,
                syn,
            });
        }
        let header = match h.unique {
            Some(u) => {
                b.ty[u as usize] = h.ty;
                u
            }
            None => read,
        };
        for &x in &h.uses {
            let x = x as usize;
            if b.tags[x] == Tag::Intrinsic {
                b.tags[x] = Tag::Read;
                b.data[x] = [len | place::BARE_LOCAL, ReadMode::Copy as u32];
            } else {
                b.reroot_elem(x, Ref(header), LocalId::from_raw(len));
            }
        }
    }
    hd_tir::own::insert_batch(b, topo, &inserts).map(|_| ())
}

/// A list place as a `Body::stable_lists` row names it: a local and a
/// path of fields and dereferences from it (`[$l]`, `[*$l]`,
/// `[*$l .xs]`, #2187).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ListRoot {
    local: u32,
    path: Vec<Proj>,
}

impl ListRoot {
    /// The list at `path` from `local`, which holds fields and
    /// dereferences only.
    fn at(local: u32, path: Vec<Proj>) -> Option<Self> {
        path.iter()
            .all(|s| matches!(s, Proj::Field(_) | Proj::Deref))
            .then_some(ListRoot { local, path })
    }

    /// Whether the list is behind the reference the local holds, for
    /// a local's own list and its reference's referent only.
    fn indirect(&self) -> Option<bool> {
        match self.path.as_slice() {
            [] => Some(false),
            [Proj::Deref] => Some(true),
            _ => None,
        }
    }
}

/// Each local's stores and empties, the locals a `Ref` names, and the
/// element accesses by the local their index reads (built on first use).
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
    index_reads: std::sync::OnceLock<(Vec<u32>, Vec<u32>)>,
    /// The element and vector accesses, each with its preorder number,
    /// sorted by it: a loop's are a slice per block it runs.
    accesses: std::sync::OnceLock<Vec<(u32, u32)>>,
    /// The pushes and list lengths [`lengths`] reads.
    lengths: lengths::Lengths,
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
            index_reads: std::sync::OnceLock::new(),
            accesses: std::sync::OnceLock::new(),
            lengths: lengths::Lengths::default(),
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

/// An exact `usize` induction variable from 0 by 1 below a bound
/// ([`Lists::induction`]).
struct Induction {
    /// The variable, a local.
    current: usize,
    /// The loop test's condition.
    cond: u32,
    /// The store of `i + 1`.
    step: u32,
    /// The bound's source.
    len: u32,
}

/// One body's shapes for the list proofs: its blocks, dominance and loop
/// forest, stores, which locals live in storage, and the type facts.
struct Lists<'a> {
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

/// Whether local `local` of sub-body `sub` lives in a cell or static data,
/// which a closure shares, rather than in a frame slot or Wasm locals. A
/// frame slot's local is as private as a Wasm local in a loop its row
/// keeps: the row's proof (`hoist::hoist_loop`) found no reference to it
/// live in the loop and no closure capturing it (#1353), so the loop may
/// hold its header and length in locals as it does a Wasm local's (#2863).
fn shared_storage(b: &Body, sub: u32, local: usize) -> bool {
    b.storage
        .binary_search_by(|&(s, x, _)| (s.idx(), x.idx()).cmp(&(sub as usize, local)))
        .is_ok_and(|k| b.storage[k].2 != hd_tir::ir::Storage::Slot)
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

/// The list and index of `Read` or `Store` `i` whose place's first
/// element step indexes a list a local roots through fields and
/// dereferences (`[$l [%i] ..]`, `[$l * [%i] ..]`, `[$l * .xs [%i] ..]`).
fn rooted_elem(b: &Body, i: usize) -> Option<(ListRoot, u32)> {
    if !matches!(b.tags[i], Tag::Read | Tag::Store) {
        return None;
    }
    let mut p = b.decode_place(b.data[i][0])?;
    let PlaceRoot::Local(l) = p.root else {
        return None;
    };
    let (k, ix) = p.proj.iter().enumerate().find_map(|(k, s)| match *s {
        Proj::Elem(ix) => Some((k, ix)),
        _ => None,
    })?;
    p.proj.truncate(k);
    Some((ListRoot::at(l.raw(), p.proj)?, ix.0))
}

/// The list root value `r` reads: a local's list, or the list a
/// reference it holds or reads refers to.
fn list_root(b: &Body, cx: &dyn Cx, r: u32) -> Option<ListRoot> {
    let i = Ref(r).as_inst()?.0 as usize;
    if !cx.list(b.ty[i]) {
        return None;
    }
    match b.tags[i] {
        Tag::Read if let Some(l) = b.local_read(i) => Some(ListRoot {
            local: l.raw(),
            path: Vec::new(),
        }),
        // A field, element or payload of a value, not a read through a
        // reference.
        Tag::Read
            if b.read_step(i)
                .is_some_and(|(_, s)| !matches!(s, Step::DerefField(_))) =>
        {
            None
        }
        // A list a local roots through fields and dereferences
        // (`[*$l]`, `[$s .xs]`, `[*$l .xs]`), or one a reference value
        // read from a local refers to (`[*%r .xs]`).
        Tag::Read => {
            let p = b.decode_place(b.data[i][0])?;
            let local = match p.root {
                PlaceRoot::Local(l) => l.raw(),
                PlaceRoot::Value(v) if p.proj.first() == Some(&Proj::Deref) => {
                    hd_tir::ir::u32_of(read_local(b, v.0)?)
                }
                _ => return None,
            };
            ListRoot::at(local, p.proj)
        }
        Tag::Coerce => list_root(b, cx, b.data[i][0]),
        _ => None,
    }
}

/// The list value whose element `Store` `i` writes (`[%xs [%i] ..]`).
fn elem_store_list(b: &Body, i: usize) -> Option<(u32, u32)> {
    if b.tags[i] != Tag::Store {
        return None;
    }
    let p = b.decode_place(b.data[i][0])?;
    match (p.root, p.proj.first()) {
        (PlaceRoot::Value(r), Some(Proj::Elem(index))) => Some((r.0, index.0)),
        _ => None,
    }
}

/// The index of element access `x` in any form [`Lists::elem_access`]
/// reads, from the body alone.
fn access_index(b: &Body, x: usize) -> Option<u32> {
    if let Some((_, index)) = b.element_read(x) {
        return Some(index);
    }
    if let Some((_, index)) = elem_store_list(b, x) {
        return Some(index);
    }
    rooted_elem(b, x).map(|(_, index)| index)
}

impl Lists<'_> {
    /// The lists loop `l` keeps whole (`Body::stable_lists` rows with the
    /// buffer bit) that the backend holds whole: a local's own list or
    /// its thin reference's referent, in no cell (a frame slot is no cell
    /// here: [`shared_storage`]), whose elements hold no
    /// counts. Each with its hoisted `IsUnique`. O(the loop's rows and
    /// hoisted checks).
    fn kept(&self, l: u32) -> Vec<Header> {
        use hd_tir::ir::unique_word::HOISTED;
        let b = self.b;
        let mut out: Vec<Header> = Vec::new();
        let (at, mine) = self.waiting(l);
        for (root, [_, word, _, _, buffer]) in stable_rows(b, l) {
            let Some(indirect) = root.indirect().filter(|_| buffer == 1) else {
                continue;
            };
            let local = root.local as usize;
            let mut ty = b.local_ty[local];
            if indirect {
                ty = self.cx.ref_target(ty).map_or(ty, |(target, _)| target);
            }
            if shared_storage(b, self.topo.sub[l as usize], local)
                || !self.cx.list(ty)
                || self.cx.elems_tracked(ty)
            {
                continue;
            }
            // A row keeps its buffer only under an eager hoisted check,
            // or with no live check in the loop (`hoist::hoist_loop`).
            let unique = mine.iter().copied().find(|&u| {
                b.data[u as usize][1] == HOISTED
                    && b.decode_place(b.data[u as usize][0]).is_some_and(|q| {
                        q.root == PlaceRoot::Local(LocalId::from_raw(root.local))
                            && q.proj == root.path
                    })
            });
            out.push(Header {
                l,
                root,
                word,
                ty,
                unique,
                at,
                uses: Vec::new(),
            });
        }
        out
    }

    /// The hoisted checks waiting for loop `l`, which the backend runs
    /// before it: they stand right before it in its block (`verify_owned`'s
    /// invariant 23), so whatever runs once before the loop goes before
    /// them. Where they start in the loop's block, and the checks.
    /// O(the checks).
    fn waiting(&self, l: u32) -> ((u32, u32), Vec<u32>) {
        use hd_tir::ir::unique_word::{DEFERRED_CACHE, DEFERRED_INIT, HOISTED};
        let b = self.b;
        let (blk, pos) = (self.topo.blk[l as usize], self.topo.pos[l as usize]);
        let before = &b.record(b.data[blk as usize][0])[..pos as usize];
        let waits = |u: u32| {
            b.tags[u as usize] == Tag::IsUnique
                && matches!(
                    b.data[u as usize][1],
                    HOISTED | DEFERRED_INIT | DEFERRED_CACHE
                )
        };
        let first = before.iter().rposition(|&u| !waits(u)).map_or(0, |k| k + 1);
        ((blk, hd_tir::ir::u32_of(first)), before[first..].to_vec())
    }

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

    /// Loop `l`'s element and vector accesses, in index order: the
    /// body's are listed once in preorder, and a loop's are a slice of
    /// them, so a nest asks each loop only for its accesses, not every
    /// instruction below it.
    fn loop_accesses(&self, l: u32) -> Vec<u32> {
        let (b, nest) = (self.b, self.nest);
        let marked = self.sets.accesses.get_or_init(|| {
            let mut marked: Vec<(u32, u32)> = (0..b.len())
                .filter(|&x| b.tags[x] == Tag::Vector || access_index(b, x).is_some())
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

    fn is_op(&self, r: u32, tag: Tag, op: u32) -> bool {
        Ref(r).as_inst().is_some()
            && self.b.tags[r as usize] == tag
            && self.b.data[r as usize][0] == op
    }

    fn list_root(&self, r: u32) -> Option<ListRoot> {
        list_root(self.b, self.cx, r)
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
            // The list a test measures (`while i < xs.len()`, #2186).
            return b.tags[i as usize] == Tag::Read && self.list_root(i).is_some();
        }
        match b.tags[i as usize] {
            Tag::Read if let Some(l) = b.local_read(i as usize) => !(self.cell)(l.idx()),
            Tag::Read => self.field_read(i as usize),
            Tag::Prim | Tag::Coerce => true,
            Tag::Intrinsic => IntrinsicOp::from_u32(a) == Some(IntrinsicOp::ListLen),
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

    /// The list and `usize` index of element access `x`: an element read
    /// or store of a list value (`[%xs [%i]]`), or of a local's list or
    /// the list its reference refers to ([`rooted_elem`]).
    fn elem_access(&self, x: usize) -> Option<(ListRoot, u32)> {
        let b = self.b;
        let (root, index) = if let Some((list, index)) = b.element_read(x) {
            (self.list_root(list)?, index)
        } else if let Some((list, index)) = elem_store_list(b, x) {
            (self.list_root(list)?, index)
        } else {
            let (root, index) = rooted_elem(b, x)?;
            // A map's entry is an element step too.
            let mut ty = b.local_ty[root.local as usize];
            for step in &root.path {
                ty = match *step {
                    Proj::Field(k) => self.cx.field(ty, k)?,
                    _ => self.cx.ref_target(ty)?.0,
                };
            }
            if !self.cx.list(ty) {
                return None;
            }
            (root, index)
        };
        (self.ty_of(index) == usize_ty()).then_some((root, index))
    }

    /// The exact `usize` induction of loop `l` whose `test` goes on while
    /// `i < n`: `i` set to 0 before the loop and to `i + 1` in it, and the
    /// bound `n`'s source, set before the loop or read before the test on
    /// each iteration.
    fn induction(&self, l: u32, test: u32) -> Option<Induction> {
        self.induction_of(l, test, false)
    }

    /// [`Lists::induction`], and with `params` a bound that is a local
    /// nothing stores, every read of which is one value: `len` is then
    /// the test's read of it.
    fn induction_of(&self, l: u32, test: u32, params: bool) -> Option<Induction> {
        let b = self.b;
        let cond = b.data[test as usize][0];
        // Where an `&&` test holds, so does its first operand.
        let mut lt = cond;
        while Ref(lt).as_inst().is_some() && b.tags[lt as usize] == Tag::And {
            lt = b.data[lt as usize][0];
        }
        if !self.is_op(lt, Tag::Prim, PrimOp::Lt as u32) {
            return None;
        }
        let [cur, end] = *b.record(b.data[lt as usize][1]) else {
            return None;
        };
        let current = read_local(b, cur)?;
        let bound = read_local(b, end);
        if self.ty_of(cur) != usize_ty()
            || self.ty_of(end) != usize_ty()
            || [Some(current), bound]
                .into_iter()
                .flatten()
                .any(|x| (self.cell)(x) || b.local_flags[x] & local_flags::CAPTURED_ASSIGNED != 0)
        {
            return None;
        }
        let [init, step] = init_and_step(&self.sets.stores[current], |x| self.in_loop(x, l))?;
        if self.in_loop(init.0, l)
            || !self.in_loop(step.0, l)
            || !self.dominates(init.0, l)
            || self.const_usize(self.source(init.1)) != Some(0)
            || !self.is_op(step.1, Tag::Prim, PrimOp::Add as u32)
        {
            return None;
        }
        let [before, one] = *b.record(b.data[step.1 as usize][1]) else {
            return None;
        };
        if read_local(b, before) != Some(current) || self.const_usize(one) != Some(1) {
            return None;
        }
        // The bound: a local set once before the loop (`for i in 0..n`),
        // or a value the test reads on each iteration (`while i <
        // xs.len()`, #2186).
        let len = match bound {
            Some(bound) if params && self.sets.stores[bound].is_empty() => {
                return self.plain_index_local(bound).then_some(Induction {
                    current,
                    cond,
                    step: step.0,
                    len: end,
                });
            }
            Some(bound) => {
                let [(bound_set, value)] = &self.sets.stores[bound] else {
                    return None;
                };
                if !self.dominates(*bound_set, l) {
                    return None;
                }
                self.source(*value)
            }
            None => self.source(end),
        };
        // A constant bound holds everywhere.
        let held = Ref(len).as_inst().is_none()
            || self.computed_before(len, l)
            || bound.is_none() && self.computed_before(len, lt);
        held.then_some(Induction {
            current,
            cond,
            step: step.0,
            len,
        })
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

    /// Whether `index` is induction `ind`'s value where `x` reads it:
    /// read after the test and before the step, and before `x`.
    fn induction_index(&self, ind: &Induction, index: u32, x: u32) -> bool {
        let index = self.source(index);
        read_local(self.b, index) == Some(ind.current)
            && self.dominates(ind.cond, index)
            && self.dominates(index, ind.step)
            && self.dominates(index, x)
    }

    /// Whether `usize` local `l` changes only by its own stores.
    fn plain_index_local(&self, l: usize) -> bool {
        !(self.cell)(l)
            && self.b.local_flags[l] & (local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED) == 0
            && !self.sets.referenced[l]
    }

    /// Whether instruction `x` runs only once loop test `test`, an `If`
    /// whose second arm leaves the loop, went on: in its first arm or
    /// after it.
    fn after_test(&self, test: u32, x: u32) -> bool {
        let go_on = self
            .b
            .record(self.b.data[test as usize][1])
            .first()
            .copied();
        self.dominates(test, x) || go_on.is_some_and(|arm| self.nest.child_above(arm, x).is_some())
    }

    /// The `xs.len()` read of list `root` that value `r` stands for.
    fn len_of(&self, root: &ListRoot, r: u32) -> Option<u32> {
        let n = self.source(r);
        (self.is_op(n, Tag::Intrinsic, IntrinsicOp::ListLen as u32)
            && self
                .b
                .record(self.b.data[n as usize][1])
                .first()
                .is_some_and(|&list| self.list_root(list).as_ref() == Some(root)))
        .then_some(n)
    }

    /// The length read `n` and the `&` of index `index` when it is
    /// `y & (n - 1)` in either order, `n` a length of list `root`.
    fn masked_len(&self, root: &ListRoot, index: u32) -> Option<(u32, u32)> {
        let and = self.source(index);
        if !self.is_op(and, Tag::Prim, PrimOp::BitAnd as u32) {
            return None;
        }
        let mask = |m: u32| self.len_of(root, self.minus_one_of(self.source(m))?);
        let [y, z] = *self.b.record(self.b.data[and as usize][1]) else {
            return None;
        };
        Some((mask(y).or_else(|| mask(z))?, and))
    }

    /// A length read of list `root` that a test showed above zero before
    /// `at` runs: a test whose arm holds `at`, or an earlier statement of
    /// a block around `at` whose other arm never falls through.
    fn positive_len(&self, root: &ListRoot, at: u32) -> Option<u32> {
        let b = self.b;
        let shown = |test: u32, outcome: bool| {
            let c = self.source(b.data[test as usize][0]);
            self.positive_operand(c, outcome)
                .and_then(|n| self.len_of(root, n))
        };
        for (blk, pos) in Nest::block_path(self.topo, b, at)? {
            let owner = self.topo.owner[blk as usize];
            if owner != NONE && b.tags[owner as usize] == Tag::If {
                let arms = b.record(b.data[owner as usize][1]);
                if let Some(n) = shown(owner, arms.first() == Some(&blk)) {
                    return Some(n);
                }
            }
            for &s in &b.record(b.data[blk as usize][0])[..pos] {
                if b.tags[s as usize] != Tag::If {
                    continue;
                }
                let arms = b.record(b.data[s as usize][1]);
                for (k, outcome) in [(1, true), (0, false)] {
                    if let Some(&other) = arms.get(k)
                        && other != NONE
                        && self.arm_exit(other, s).is_some()
                        && let Some(n) = shown(s, outcome)
                    {
                        return Some(n);
                    }
                }
            }
        }
        None
    }

    /// Whether list `root` keeps its length from `from`, which dominates
    /// loop `l` or runs in it, through the loop: the hoisting pass's row
    /// for the list at the loop (`Body::stable_lists`), whose region, when
    /// `from` runs before the loop, starts before `from` and ends after
    /// the statement of `from`'s block that holds the loop. A frame cell's
    /// list has no row. O(log rows + the loop's rows + the block depth).
    fn keeps_length(&self, root: &ListRoot, l: u32, from: u32) -> bool {
        let Some([_, _, first, after, _]) =
            stable_rows(self.b, l).find_map(|(r, w)| (r == *root).then_some(w))
        else {
            return false;
        };
        if self.in_loop(from, l) {
            return true;
        }
        self.nest
            .child_above(self.topo.blk[from as usize], l)
            .is_some_and(|holder| (first == NONE || first < from) && holder < after)
    }

    /// The operand that `Prim` condition `c` shows above zero when it
    /// comes out `outcome`, on `usize`: `a < n` puts `n` above `a`, so
    /// above zero, and `n != 0` and `n >= 1` do directly; a failed
    /// comparison is its negation, as is `!c`.
    fn positive_operand(&self, c: u32, outcome: bool) -> Option<u32> {
        let b = self.b;
        if Ref(c).as_inst().is_none() || b.tags[c as usize] != Tag::Prim {
            return None;
        }
        let op = PrimOp::from_u32(b.data[c as usize][0])?;
        let [x, y] = *b.record(b.data[c as usize][1]) else {
            // `!c` comes out the other way: of the one-operand operations
            // only `!` gives a `bool`.
            let &[inner] = b.record(b.data[c as usize][1]).first_chunk::<1>()?;
            return (op == PrimOp::Not).then(|| self.positive_operand(inner, !outcome))?;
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

    /// How arm `arm` of `If` `x` ends when it never ends normally: its
    /// last statement returns, panics, traps, or breaks or continues to a
    /// label past `x`, and no break inside it ends at the arm or at `x`.
    /// `Some(true)` when nothing in it leaves for a label outside it, so
    /// the run ends there; `Some(false)` when it may go on past the block
    /// that holds `x`. `None` when it may fall through.
    fn arm_exit(&self, arm: u32, x: u32) -> Option<bool> {
        let b = self.b;
        let last = *(b.tags[arm as usize] == Tag::Block)
            .then(|| b.record(b.data[arm as usize][0]))?
            .iter()
            .rev()
            .find(|&&s| b.tags[s as usize] != Tag::Block)?;
        let first = self.topo.first[arm as usize];
        let target = |i: u32| b.label_inst[b.data[i as usize][0] as usize];
        let ends = match b.tags[last as usize] {
            Tag::Return | Tag::Unreachable => true,
            Tag::Break | Tag::Continue if target(last) != arm && target(last) != x => false,
            Tag::Call if self.calls_panic(last) => true,
            _ => return None,
        };
        let (mut inside, mut past) = (true, true);
        for i in first..arm {
            if matches!(b.tags[i as usize], Tag::Break | Tag::Continue) {
                let t = target(i);
                past &= t != arm && t != x;
                inside &= (first..arm).contains(&t);
            }
        }
        past.then_some(ends && inside)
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
            Tag::Prim if b.data[i][0] == PrimOp::Sub as u32 => {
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

/// The stable list places the hoisting pass lists for loop `l`
/// (`Body::stable_lists`, sorted by loop), each with its row: the place
/// word, the region's bounds and whether the loop keeps its buffer too
/// (else only its length). O(log rows + its rows).
fn stable_rows(b: &Body, l: u32) -> impl Iterator<Item = (ListRoot, [u32; 5])> + '_ {
    let rows = &b.stable_lists;
    let from = rows.partition_point(|r| r[0] < l);
    rows[from..]
        .iter()
        .take_while(move |r| r[0] == l)
        .filter_map(|&row| {
            let p = b.decode_place(row[1])?;
            let PlaceRoot::Local(local) = p.root else {
                return None;
            };
            Some((ListRoot::at(local.raw(), p.proj)?, row))
        })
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
    use hd_tir::ir::{BodyKind, Providers, ReadMode, TirBuilder, VecOp, place};

    const LIST: Ty = Ty(9000);
    const REF_LIST: Ty = Ty(9001);
    const RECORD: Ty = Ty(9002);
    const MAP: Ty = Ty(9003);
    /// A `Simd` of 8 lanes ([`Facts::vector_lanes`]).
    const VECTOR: Ty = Ty(9004);
    /// A list of `LIST`s, and a reference to one.
    const ROWS: Ty = Ty(9005);
    const REF_ROWS: Ty = Ty(9006);
    const AT: NodeIdx = NodeIdx::NONE;
    struct Facts;
    impl Cx for Facts {
        fn list(&self, ty: Ty) -> bool {
            ty == LIST
        }
        fn tracked(&self, ty: Ty) -> bool {
            ty == LIST || ty == REF_LIST
        }
        fn elems_tracked(&self, _: Ty) -> bool {
            false
        }
        fn length_name(&self) -> Symbol {
            Symbol::NONE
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
                REF_ROWS => Some((ROWS, false)),
                _ => None,
            }
        }
        fn elem(&self, ty: Ty) -> Option<Ty> {
            match ty {
                ROWS => Some(LIST),
                LIST => Some(usize_ty()),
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
    fn element(b: &mut TirBuilder, list: Ref, index: Ref) -> Ref {
        read(b, PlaceRoot::Value(list), vec![Proj::Elem(index)], Ty::I32)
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
    fn element_places_and_unknown_field_types_do_not_share_index_facts() {
        let mut b = build();
        let root = b.open_block();
        let xs = local(&mut b, LIST);
        let record = local(&mut b, RECORD);
        let index = b.const_value(usize_ty(), 2);
        let header = b.get(xs, LIST, AT);
        let copied = b.coerce(Coercion::Identity, NONE, header, LIST, AT);
        let loaded = element(&mut b, copied, index);
        let word = b.place(&Place {
            root: PlaceRoot::Value(header),
            proj: vec![Proj::Elem(index)],
        });
        let value = b.const_value(Ty::I32, 7);
        let stored = b.emit(Tag::Store, word, value.0, Ty::VOID, AT);
        let unknown = read(
            &mut b,
            PlaceRoot::Local(record),
            vec![Proj::Field(0), Proj::Elem(index)],
            Ty::I32,
        );
        let root = b.close_block(root, None, Ty::VOID, AT);
        let body = finish(b, root);
        assert_eq!(
            list_root(&body, &Facts, copied.0),
            list_root(&body, &Facts, header.0)
        );
        assert_eq!(access_index(&body, loaded.0 as usize), Some(index.0));
        assert_eq!(access_index(&body, stored.0 as usize), Some(index.0));
        assert_eq!(
            elem_store_list(&body, stored.0 as usize),
            Some((header.0, index.0))
        );
        inspect(&body, &|_| false, |facts| {
            assert_eq!(
                facts.elem_access(stored.0 as usize).map(|(_, index)| index),
                Some(index.0)
            );
            assert!(
                facts.elem_access(unknown.0 as usize).is_none(),
                "no field type means no list proof"
            );
            assert_eq!(facts.ty_of(NONE), Ty::VOID);
            assert!(
                !facts.scalar_loop_test(loaded.0, &mut 0),
                "exhausted traversal supplies no fact"
            );
        });
    }

    #[test]
    fn emptied_places_overlap_by_prefix_and_only_distinct_fields_are_apart() {
        for moving in [false, true] {
            let mut b = build();
            let root = b.open_block();
            let first_index = b.const_value(usize_ty(), 0);
            let second_index = b.const_value(usize_ty(), 1);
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
                (
                    vec![Proj::Elem(first_index)],
                    vec![Proj::Elem(second_index)],
                    true,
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

    /// Two fields of one local's referent are apart; places through two
    /// locals never are, since both may reach one referent (#2374).
    #[test]
    fn places_through_two_locals_are_never_apart() {
        let mut b = build();
        let root = b.open_block();
        let x = local(&mut b, REF_LIST);
        let y = local(&mut b, REF_LIST);
        let root = b.close_block(root, None, Ty::VOID, AT);
        let body = finish(b, root);
        let topo = Topology::new(&body);
        let nest = Nest::new(&body, &topo);
        let sets = Sets::new(&body);
        let stored = |_: u32, _: usize| false;
        let defs = places::Defs::new(&body, &topo, &nest, &sets, &stored, None);
        let key = |l, f| {
            let proj = vec![Proj::Deref, Proj::Field(f)];
            let p = Place {
                root: PlaceRoot::Local(l),
                proj,
            };
            defs.place(&p, 0).expect("a key through a parameter").key
        };
        assert!(defs.apart(key(x, 0), key(x, 1)));
        assert!(!defs.apart(key(x, 0), key(x, 0)));
        assert!(!defs.apart(key(x, 0), key(y, 1)));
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
        let x = b.get(number, usize_ty(), AT);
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

    #[test]
    fn wrapping_subtraction_and_conditional_exit_forms_keep_their_meaning() {
        let mut b = build();
        let root = b.open_block();
        let number = local(&mut b, usize_ty());
        let x = b.get(number, usize_ty(), AT);
        let one = b.const_value(usize_ty(), 1);
        let wrapped = call(&mut b, 3, &[x, one], usize_ty());
        let condition = b.const_value(Ty::BOOL, 1);
        let panic_arm = b.open_block();
        call(&mut b, 2, &[], Ty::NEVER);
        let panic_arm = b.close_block(panic_arm, None, Ty::NEVER, AT);
        let arms = b.refs_record(&[panic_arm]);
        let test = b.emit(Tag::If, condition.0, arms, Ty::VOID, AT);
        let ordinary_arm = b.open_block();
        call(&mut b, 4, &[], Ty::VOID);
        let ordinary_arm = b.close_block(ordinary_arm, None, Ty::VOID, AT);
        let ordinary_arms = b.refs_record(&[ordinary_arm]);
        let ordinary = b.emit(Tag::If, condition.0, ordinary_arms, Ty::VOID, AT);
        let root = b.close_block(root, None, Ty::VOID, AT);
        let body = finish(b, root);
        inspect(&body, &|_| false, |facts| {
            assert_eq!(facts.minus_one_of(wrapped.0), Some(x.0));
            assert_eq!(facts.arm_exit(panic_arm.0, test.0), Some(true));
            assert_eq!(facts.arm_exit(ordinary_arm.0, ordinary.0), None);
        });
    }

    struct LoopCase {
        body: Body,
        loop_id: u32,
        test: u32,
        condition: u32,
        step: u32,
        access: u32,
        current: u32,
        before: u32,
        incoming: hd_base::LocalId,
    }
    pub(super) fn test_branch(b: &mut TirBuilder, label: u32, condition: Ref) -> Ref {
        let yes = b.open_block();
        let yes = b.close_block(yes, None, Ty::VOID, AT);
        let no = b.open_block();
        b.emit(Tag::Break, label, NONE, Ty::NEVER, AT);
        let no = b.close_block(no, None, Ty::NEVER, AT);
        let arms = b.refs_record(&[yes, no]);
        b.emit(Tag::If, condition.0, arms, Ty::VOID, AT)
    }
    fn rising_loop(conditional_bound: bool) -> LoopCase {
        let mut b = build();
        let root = b.open_block();
        let xs = local(&mut b, LIST);
        let index = local(&mut b, usize_ty());
        let bound = local(&mut b, usize_ty());
        let zero = b.const_value(usize_ty(), 0);
        let one = b.const_value(usize_ty(), 1);
        b.set(index, zero, AT);
        let header = b.get(xs, LIST, AT);
        let args = b.refs_record(&[header]);
        let length = b.emit(
            Tag::Intrinsic,
            IntrinsicOp::ListLen as u32,
            args,
            usize_ty(),
            AT,
        );
        if conditional_bound {
            let flag = local(&mut b, Ty::BOOL);
            let flag = b.get(flag, Ty::BOOL, AT);
            let arm = b.open_block();
            b.set(bound, length, AT);
            let arm = b.close_block(arm, None, Ty::VOID, AT);
            let arms = b.refs_record(&[arm]);
            b.emit(Tag::If, flag.0, arms, Ty::VOID, AT);
        } else {
            b.set(bound, length, AT);
        }
        b.emit(
            Tag::IsUnique,
            xs.raw() | place::BARE_LOCAL,
            hd_tir::ir::unique_word::FRESH,
            Ty::VOID,
            AT,
        );
        b.emit(
            Tag::IsUnique,
            xs.raw() | place::BARE_LOCAL,
            hd_tir::ir::unique_word::HOISTED,
            Ty::VOID,
            AT,
        );
        let lp = b.open_loop();
        let block = b.open_block();
        let current = b.get(index, usize_ty(), AT);
        let end = b.get(bound, usize_ty(), AT);
        let condition = b.prim(PrimOp::Lt as u32, &[current, end], Ty::BOOL, AT);
        let test = test_branch(&mut b, lp.0.raw(), condition);
        let at = b.get(index, usize_ty(), AT);
        let header = b.get(xs, LIST, AT);
        let access = element(&mut b, header, at);
        let before = b.get(index, usize_ty(), AT);
        let step = b.prim(PrimOp::Add as u32, &[before, one], usize_ty(), AT);
        b.set(index, step, AT);
        let block = b.close_block(block, None, Ty::VOID, AT);
        let loop_id = b.close_loop(lp, block, Ty::VOID, AT);
        let root = b.close_block(root, None, Ty::VOID, AT);
        let mut body = finish(b, root);
        // Ownership splicing puts hoisted checks after the listed child block,
        // immediately before the Loop. Match that producer's member order.
        let mut members = body.record(body.data[root.0 as usize][0]).to_vec();
        let checks: Vec<_> = members
            .iter()
            .copied()
            .filter(|&i| body.tags[i as usize] == Tag::IsUnique)
            .collect();
        members.retain(|&i| body.tags[i as usize] != Tag::IsUnique);
        let position = members
            .iter()
            .position(|&i| i == loop_id.0)
            .expect("loop member");
        members.splice(position..position, checks);
        body.data[root.0 as usize][0] = body.push_record(&members);
        body.stable_lists
            .push([loop_id.0, xs.raw() | place::BARE_LOCAL, NONE, NONE, 1]);
        LoopCase {
            body,
            loop_id: loop_id.0,
            test: test.0,
            condition: condition.0,
            step: step.0,
            access: access.0,
            current: current.0,
            before: before.0,
            incoming: index,
        }
    }

    /// `i < n` gives `i` a row `i + 1 <= xs.len()` that holds after the
    /// test, before any change of `i` in the loop, whatever that change
    /// is, and `n` one that it is above zero; a test that is not a
    /// comparison, or a bound set on one path only, gives no bound.
    #[test]
    fn a_tested_index_is_below_the_bound_until_it_changes() {
        let good = rising_loop(false);
        inspect(&good.body, &|_| false, |facts| {
            assert_eq!(facts.loop_guard(good.loop_id), Some((good.test, false)));
            let table = facts.table(good.loop_id, good.test, false);
            let index = facts
                .b
                .local_read(good.current as usize)
                .expect("index")
                .idx();
            let (list, _) = facts.elem_access(good.access as usize).expect("access");
            assert!(table.facts.contains(&table::Fact {
                local: index,
                upper: Some((table::Upper::List(list), 1)),
                low: 0,
                valid: table::Valid::Test,
            }));
            assert_eq!(facts.proofs(good.loop_id, false), [good.access as usize]);
            assert!(facts.kept(good.loop_id)[0].unique.is_some());
        });
        // A unary step still changes `i` after the access.
        for (instruction, proven) in [(good.condition, false), (good.step, true)] {
            let mut body = good.body.clone();
            body.data[instruction as usize][1] = body.push_record(&[good.before]);
            inspect(&body, &|_| false, |facts| {
                assert_eq!(!facts.proofs(good.loop_id, false).is_empty(), proven);
            });
        }
        let conditional = rising_loop(true);
        inspect(&conditional.body, &|_| false, |facts| {
            assert!(facts.proofs(conditional.loop_id, false).is_empty());
        });
        let mut extra = good.body.clone();
        let topology = Topology::new(&extra);
        let block = extra.data[good.loop_id as usize][0];
        let position = hd_tir::ir::u32_of(extra.record(extra.data[block as usize][0]).len());
        let mapping = hd_tir::own::insert_batch(
            &mut extra,
            &topology,
            &[hd_tir::own::BatchInsert {
                block,
                pos: position,
                tag: Tag::Store,
                data: [good.incoming.raw() | place::BARE_LOCAL, Ref::konst(0).0],
                ty: Ty::VOID,
                syn: AT,
            }],
        )
        .expect("third induction store");
        // A third store, after the access, leaves the row in force.
        inspect(&extra, &|_| false, |facts| {
            assert_eq!(
                facts.proofs(mapping[good.loop_id as usize], false),
                [mapping[good.access as usize] as usize]
            );
        });
        let mut body = good.body;
        let (((), inner), outer) =
            count_scans(|| count_scans(|| run(&mut body, &Facts, false).expect("header splice")));
        assert!(inner > 0);
        assert_eq!(outer, inner, "nested measurements retain actual proof work");
        assert!(
            body.tags
                .iter()
                .enumerate()
                .any(|(i, tag)| *tag == Tag::Read && body.elem_unchecked(i, 0))
        );
    }

    fn falling_loop(change_incoming: bool, detached_index: bool) -> LoopCase {
        let mut b = build();
        let root = b.open_block();
        let xs = local(&mut b, LIST);
        let ys = local(&mut b, LIST);
        let map = local(&mut b, MAP);
        let incoming = local(&mut b, usize_ty());
        let index = local(&mut b, usize_ty());
        let zero = b.const_value(usize_ty(), 0);
        let one = b.const_value(usize_ty(), 1);
        let first = if detached_index {
            let scope = b.open_scope();
            let child = b.open_block();
            let first = b.get(incoming, usize_ty(), AT);
            let child = b.close_block(child, Some(first), usize_ty(), AT);
            b.close_scope(scope, child, usize_ty(), AT);
            first
        } else {
            b.get(incoming, usize_ty(), AT)
        };
        read(
            &mut b,
            PlaceRoot::Local(map),
            vec![Proj::Elem(first)],
            Ty::I32,
        );
        let header = b.get(xs, LIST, AT);
        element(&mut b, header, first);
        element(&mut b, header, first);
        if change_incoming {
            b.set(incoming, zero, AT);
        }
        let start = b.get(incoming, usize_ty(), AT);
        b.set(index, start, AT);
        let lp = b.open_loop();
        let block = b.open_block();
        let current = b.get(index, usize_ty(), AT);
        let condition = b.prim(PrimOp::Gt as u32, &[current, zero], Ty::BOOL, AT);
        let test = test_branch(&mut b, lp.0.raw(), condition);
        let at = b.get(index, usize_ty(), AT);
        let header = b.get(xs, LIST, AT);
        let access = element(&mut b, header, at);
        let other = b.get(ys, LIST, AT);
        element(&mut b, other, at);
        let greater = b.prim(PrimOp::Add as u32, &[at, one], usize_ty(), AT);
        element(&mut b, header, greater);
        let incomplete = b.prim(PrimOp::Sub as u32, &[at], usize_ty(), AT);
        element(&mut b, header, incomplete);
        let before = b.get(index, usize_ty(), AT);
        let step = b.prim(PrimOp::Sub as u32, &[before, one], usize_ty(), AT);
        let previous = element(&mut b, header, step);
        b.set(index, step, AT);
        let block = b.close_block(block, None, Ty::VOID, AT);
        let loop_id = b.close_loop(lp, block, Ty::VOID, AT);
        let root = b.close_block(root, None, Ty::VOID, AT);
        let mut body = finish(b, root);
        body.stable_lists
            .push([loop_id.0, xs.raw() | place::BARE_LOCAL, NONE, NONE, 0]);
        let shape = LoopCase {
            body,
            loop_id: loop_id.0,
            test: test.0,
            condition: condition.0,
            step: step.0,
            access: access.0,
            current: current.0,
            before: before.0,
            incoming,
        };
        inspect(&shape.body, &|_| false, |facts| {
            if !change_incoming && !detached_index {
                assert_eq!(
                    facts.proofs(shape.loop_id, false),
                    [shape.access as usize, previous.0 as usize]
                );
            }
        });
        shape
    }

    #[test]
    fn falling_proofs_refuse_changed_or_unavailable_predecessor_facts() {
        let good = falling_loop(false, false);
        for instruction in [good.condition, good.step] {
            let mut body = good.body.clone();
            body.data[instruction as usize][1] = body.push_record(&[good.current]);
            inspect(&body, &|_| false, |facts| {
                assert!(facts.proofs(good.loop_id, false).is_empty());
            });
        }
        let mut body = good.body.clone();
        body.data[good.before as usize][0] = good.incoming.raw() | place::BARE_LOCAL;
        inspect(&body, &|_| false, |facts| {
            assert!(facts.proofs(good.loop_id, false).is_empty());
        });
        let mut body = good.body;
        body.local_flags[good.incoming.idx()] |= local_flags::CAPTURED;
        inspect(&body, &|_| false, |facts| {
            assert!(facts.proofs(good.loop_id, false).is_empty());
        });
        for bad in [falling_loop(true, false), falling_loop(false, true)] {
            inspect(&bad.body, &|_| false, |facts| {
                assert!(facts.proofs(bad.loop_id, false).is_empty());
            });
        }
    }

    #[test]
    fn masked_proofs_use_nonfallthrough_positive_guards_and_require_a_binary_mask() {
        for leaves_loop in [false, true] {
            let mut b = build();
            let root = b.open_block();
            let xs = local(&mut b, LIST);
            let y = local(&mut b, usize_ty());
            let header = b.get(xs, LIST, AT);
            let args = b.refs_record(&[header]);
            let length = b.emit(
                Tag::Intrinsic,
                IntrinsicOp::ListLen as u32,
                args,
                usize_ty(),
                AT,
            );
            let zero = b.const_value(usize_ty(), 0);
            let one = b.const_value(usize_ty(), 1);
            let lp = b.open_loop();
            let block = b.open_block();
            let empty = b.prim(PrimOp::Le as u32, &[length, zero], Ty::BOOL, AT);
            let exit = b.open_block();
            if leaves_loop {
                b.emit(Tag::Break, lp.0.raw(), NONE, Ty::NEVER, AT);
            } else {
                call(&mut b, 2, &[], Ty::NEVER);
            }
            let exit = b.close_block(exit, None, Ty::NEVER, AT);
            let arms = b.refs_record(&[exit]);
            b.emit(Tag::If, empty.0, arms, Ty::VOID, AT);
            let y = b.get(y, usize_ty(), AT);
            let mask = b.prim(PrimOp::Sub as u32, &[length, one], usize_ty(), AT);
            let index = b.prim(PrimOp::BitAnd as u32, &[y, mask], usize_ty(), AT);
            let bad = b.prim(PrimOp::BitAnd as u32, &[mask], usize_ty(), AT);
            let access = element(&mut b, header, index);
            let block = b.close_block(block, None, Ty::VOID, AT);
            let lp = b.close_loop(lp, block, Ty::VOID, AT);
            let root = b.close_block(root, None, Ty::VOID, AT);
            let mut body = finish(b, root);
            body.stable_lists
                .push([lp.0, xs.raw() | place::BARE_LOCAL, NONE, NONE, 0]);
            let list = ListRoot {
                local: xs.raw(),
                path: Vec::new(),
            };
            inspect(&body, &|_| false, |facts| {
                assert_eq!(facts.masked_len(&list, index.0), Some((length.0, index.0)));
                assert_eq!(facts.masked_len(&list, bad.0), None);
                assert_eq!(facts.positive_len(&list, index.0), Some(length.0));
                assert_eq!(facts.proofs(lp.0, true), [access.0 as usize]);
                assert!(facts.proofs(lp.0, false).is_empty());
            });
        }
    }

    #[test]
    fn an_arm_that_can_jump_back_to_its_if_or_own_end_is_not_a_terminating_guard() {
        for target in 0..3 {
            for continues in [false, true] {
                let mut b = build();
                let root = b.open_block();
                let flag = local(&mut b, Ty::BOOL);
                let flag = b.get(flag, Ty::BOOL, AT);
                let lp = b.open_loop();
                let block = b.open_block();
                let arm_label = hd_tir::ir::u32_of(b.body().label_inst.len());
                b.body_mut().label_inst.extend([NONE, NONE]);
                let if_label = arm_label + 1;
                let outer = b.open_block();
                let jump = b.open_block();
                let label = match target {
                    0 => arm_label,
                    1 => if_label,
                    _ => lp.0.raw(),
                };
                b.emit(Tag::Break, label, NONE, Ty::NEVER, AT);
                let jump = b.close_block(jump, None, Ty::NEVER, AT);
                let arms = b.refs_record(&[jump]);
                b.emit(Tag::If, flag.0, arms, Ty::VOID, AT);
                if continues {
                    b.emit(Tag::Continue, lp.0.raw(), NONE, Ty::NEVER, AT);
                } else {
                    b.emit(Tag::Return, NONE, NONE, Ty::NEVER, AT);
                }
                let outer = b.close_block(outer, None, Ty::NEVER, AT);
                let arms = b.refs_record(&[outer]);
                let test = b.emit(Tag::If, flag.0, arms, Ty::VOID, AT);
                b.body_mut().label_inst[arm_label as usize] = outer.0;
                b.body_mut().label_inst[if_label as usize] = test.0;
                let block = b.close_block(block, None, Ty::VOID, AT);
                b.close_loop(lp, block, Ty::VOID, AT);
                let root = b.close_block(root, None, Ty::VOID, AT);
                let body = finish(b, root);
                inspect(&body, &|_| false, |facts| {
                    assert_eq!(
                        facts.arm_exit(outer.0, test.0),
                        (target == 2).then_some(false)
                    );
                });
            }
        }
    }

    /// `k` loops after one another over a reference `xs`, each `for i in
    /// 0..n` with `n` loaded from `*xs .0` before it, whose body loads
    /// `*xs .0` and `*xs .1` and guards `i >= *xs .0` with a panic.
    fn read_only_loops(k: usize) -> Body {
        read_only_loops_with_base(k, false, false)
    }

    fn read_only_loops_with_base(k: usize, identity: bool, conditional: bool) -> Body {
        let mut b = build();
        let root = b.open_block();
        let xs = if conditional {
            let xs = b.local(REF_LIST, Symbol::NONE, 0, AT);
            let flag = local(&mut b, Ty::BOOL);
            let condition = b.get(flag, Ty::BOOL, AT);
            let mut branches = Vec::new();
            for _ in 0..2 {
                let source = local(&mut b, REF_LIST);
                let branch = b.open_block();
                let source = b.get(source, REF_LIST, AT);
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
            let source = b.get(xs, REF_LIST, AT);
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
            let current = b.get(index, usize_ty(), AT);
            let end = b.get(bound, usize_ty(), AT);
            let condition = b.prim(PrimOp::Lt as u32, &[current, end], Ty::BOOL, AT);
            test_branch(&mut b, lp.0.raw(), condition);
            let at = b.get(index, usize_ty(), AT);
            let len = load(&mut b, 0);
            let out = b.prim(PrimOp::Ge as u32, &[at, len], Ty::BOOL, AT);
            let panic = b.open_block();
            call(&mut b, 2, &[], Ty::VOID);
            let panic = b.close_block(panic, None, Ty::VOID, AT);
            let arms = b.refs_record(&[panic, Ref(NONE)]);
            b.emit(Tag::If, out.0, arms, Ty::VOID, AT);
            load(&mut b, 1);
            let before = b.get(index, usize_ty(), AT);
            let step = b.prim(PrimOp::Add as u32, &[before, one], usize_ty(), AT);
            b.set(index, step, AT);
            let block = b.close_block(block, None, Ty::VOID, AT);
            b.close_loop(lp, block, Ty::VOID, AT);
        }
        let root = b.close_block(root, None, Ty::VOID, AT);
        finish(b, root)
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
    /// `k` read-only loops, each reading `rows[i][c]` with `i` a parameter
    /// and `c` its own counter.
    fn row_loops(k: usize) -> Body {
        let mut b = build();
        let root = b.open_block();
        let rows = local(&mut b, REF_ROWS);
        let i = local(&mut b, usize_ty());
        let zero = b.const_value(usize_ty(), 0);
        let one = b.const_value(usize_ty(), 1);
        for _ in 0..k {
            let c = b.local(usize_ty(), Symbol::NONE, 0, AT);
            b.set(c, zero, AT);
            let lp = b.open_loop();
            let block = b.open_block();
            let current = b.get(c, usize_ty(), AT);
            let condition = b.prim(PrimOp::Lt as u32, &[current, one], Ty::BOOL, AT);
            test_branch(&mut b, lp.0.raw(), condition);
            let (row, at) = (b.get(i, usize_ty(), AT), b.get(c, usize_ty(), AT));
            let word = b.place(&Place {
                root: PlaceRoot::Local(rows),
                proj: vec![Proj::Deref, Proj::Elem(row), Proj::Elem(at)],
            });
            b.emit(Tag::Read, word, ReadMode::Copy as u32, usize_ty(), AT);
            let before = b.get(c, usize_ty(), AT);
            let step = b.prim(PrimOp::Add as u32, &[before, one], usize_ty(), AT);
            b.set(c, step, AT);
            let block = b.close_block(block, None, Ty::VOID, AT);
            b.close_loop(lp, block, Ty::VOID, AT);
        }
        let root = b.close_block(root, None, Ty::VOID, AT);
        finish(b, root)
    }

    #[test]
    fn invariant_rows_leave_their_loops_in_linear_work() {
        let mut work = Vec::new();
        for k in [8, 16] {
            let mut body = row_loops(k);
            let ((), scanned) =
                count_scans(|| run(&mut body, &Facts, true).expect("hoisted rows splice"));
            work.push(scanned);
            let count = |keep: &dyn Fn(usize) -> bool| (0..body.len()).filter(|&i| keep(i)).count();
            // Each loop tests its row's flag once, and reads its element
            // from the local the row was read into before it.
            let not = PrimOp::Not as u32;
            assert_eq!(
                count(&|i| body.tags[i] == Tag::Prim && body.data[i][0] == not),
                k
            );
            let from_local = |i: usize| {
                body.tags[i] == Tag::Read
                    && body.decode_place(body.data[i][0]).is_some_and(|p| {
                        matches!(p.root, PlaceRoot::Local(l) if body.local_ty[l.idx()] == LIST)
                            && matches!(p.proj[..], [Proj::Elem(_)])
                    })
            };
            assert_eq!(count(&from_local), k, "{k} loops");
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
            let current = b.get(index, usize_ty(), AT);
            let condition = b.prim(PrimOp::Lt as u32, &[current, one], Ty::BOOL, AT);
            test_branch(&mut b, lp.0.raw(), condition);
            open.push((index, lp, block));
        }
        while let Some((index, lp, block)) = open.pop() {
            let before = b.get(index, usize_ty(), AT);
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

    /// `acc = []; i = 0; while i < n: (if c:) acc.push(i); i += 1`, then
    /// `xs = move acc`, then `k` loops `j = 0; while j < n: xs[j]; j += 1`
    /// that keep `xs`'s length, `n` a parameter. The accesses, per loop.
    fn built_list_loops(k: usize, filtered: bool) -> (Body, Vec<(u32, u32)>) {
        let mut b = build();
        let root = b.open_block();
        let n = local(&mut b, usize_ty());
        let acc = local(&mut b, LIST);
        let xs = local(&mut b, LIST);
        let flag = local(&mut b, Ty::BOOL);
        let zero = b.const_value(usize_ty(), 0);
        let one = b.const_value(usize_ty(), 1);
        let empty = b.refs_record(&[]);
        let fresh = b.emit(Tag::NewList, NONE, empty, LIST, AT);
        b.set(acc, fresh, AT);
        let counter = local(&mut b, usize_ty());
        b.set(counter, zero, AT);
        let lp = b.open_loop();
        let block = b.open_block();
        let current = b.get(counter, usize_ty(), AT);
        let end = b.get(n, usize_ty(), AT);
        let condition = b.prim(PrimOp::Lt as u32, &[current, end], Ty::BOOL, AT);
        test_branch(&mut b, lp.0.raw(), condition);
        let push = |b: &mut TirBuilder| {
            let list = b.get(acc, LIST, AT);
            let item = b.get(counter, usize_ty(), AT);
            let args = b.refs_record(&[list, item]);
            b.emit(
                Tag::Intrinsic,
                IntrinsicOp::ListPush as u32,
                args,
                Ty::VOID,
                AT,
            );
        };
        if filtered {
            let c = b.get(flag, Ty::BOOL, AT);
            let arm = b.open_block();
            push(&mut b);
            let arm = b.close_block(arm, None, Ty::VOID, AT);
            let arms = b.refs_record(&[arm, Ref(NONE)]);
            b.emit(Tag::If, c.0, arms, Ty::VOID, AT);
        } else {
            push(&mut b);
        }
        let before = b.get(counter, usize_ty(), AT);
        let step = b.prim(PrimOp::Add as u32, &[before, one], usize_ty(), AT);
        b.set(counter, step, AT);
        let block = b.close_block(block, None, Ty::VOID, AT);
        b.close_loop(lp, block, Ty::VOID, AT);
        let moved = b.emit(
            Tag::Read,
            acc.raw() | place::BARE_LOCAL,
            ReadMode::Move as u32,
            LIST,
            AT,
        );
        b.set(xs, moved, AT);
        let mut loops = Vec::new();
        for _ in 0..k {
            let index = local(&mut b, usize_ty());
            b.set(index, zero, AT);
            let lp = b.open_loop();
            let block = b.open_block();
            let current = b.get(index, usize_ty(), AT);
            let end = b.get(n, usize_ty(), AT);
            let condition = b.prim(PrimOp::Lt as u32, &[current, end], Ty::BOOL, AT);
            test_branch(&mut b, lp.0.raw(), condition);
            let at = b.get(index, usize_ty(), AT);
            let header = b.get(xs, LIST, AT);
            let access = element(&mut b, header, at);
            let before = b.get(index, usize_ty(), AT);
            let step = b.prim(PrimOp::Add as u32, &[before, one], usize_ty(), AT);
            b.set(index, step, AT);
            let block = b.close_block(block, None, Ty::VOID, AT);
            let l = b.close_loop(lp, block, Ty::VOID, AT);
            loops.push((l.0, access.0));
        }
        let root = b.close_block(root, None, Ty::VOID, AT);
        let mut body = finish(b, root);
        for &(l, _) in &loops {
            body.stable_lists
                .push([l, xs.raw() | place::BARE_LOCAL, NONE, NONE, 1]);
        }
        (body, loops)
    }

    /// In release, `[for i in 0..n => i]` holds at least `n` elements, so
    /// `j < n` bounds `j` below its length; a dev build, and a push in
    /// only some rounds, prove nothing. Each loop costs its own walk,
    /// and the count loop is walked once, not once per loop that reads
    /// the list.
    #[test]
    fn a_count_a_list_was_built_with_bounds_its_length_in_linear_work() {
        let (body, loops) = built_list_loops(2, false);
        inspect(&body, &|_| false, |facts| {
            for &(l, access) in &loops {
                assert_eq!(facts.proofs(l, true), [access as usize]);
                assert!(facts.proofs(l, false).is_empty());
            }
        });
        let (body, loops) = built_list_loops(2, true);
        inspect(&body, &|_| false, |facts| {
            for &(l, _) in &loops {
                assert!(facts.proofs(l, true).is_empty());
            }
        });
        let mut work = Vec::new();
        for k in [16, 32] {
            let (mut body, _) = built_list_loops(k, false);
            let ((), scanned) = count_scans(|| run(&mut body, &Facts, true).expect("no splice"));
            work.push(scanned);
        }
        assert!(work[1] <= 2 * work[0] + 64, "{work:?}");
    }

    /// `k` lists `acc = []; acc.reserve(n)`, then per list one loop
    /// `i = 0; while i < n: acc.push(i); i += 1`, or with `pushed`, a
    /// push onto each list between its reservation and its loop.
    fn reserved_loops(k: usize, pushed: bool) -> (Body, Vec<(u32, u32)>) {
        let mut b = build();
        let root = b.open_block();
        let n = local(&mut b, usize_ty());
        let zero = b.const_value(usize_ty(), 0);
        let one = b.const_value(usize_ty(), 1);
        let empty = b.refs_record(&[]);
        let push = |b: &mut TirBuilder, acc: hd_base::LocalId, item: Ref| {
            let list = b.get(acc, LIST, AT);
            let args = b.refs_record(&[list, item]);
            b.emit(
                Tag::Intrinsic,
                IntrinsicOp::ListPush as u32,
                args,
                Ty::VOID,
                AT,
            )
        };
        let mut lists = Vec::new();
        for _ in 0..k {
            let acc = b.local(LIST, Symbol::NONE, 0, AT);
            let fresh = b.emit(Tag::NewList, NONE, empty, LIST, AT);
            b.set(acc, fresh, AT);
            let list = b.get(acc, LIST, AT);
            let count = b.get(n, usize_ty(), AT);
            let args = b.refs_record(&[list, count]);
            b.emit(
                Tag::Intrinsic,
                IntrinsicOp::ListReserve as u32,
                args,
                Ty::VOID,
                AT,
            );
            lists.push(acc);
        }
        let mut loops = Vec::new();
        for acc in lists {
            if pushed {
                push(&mut b, acc, zero);
            }
            let counter = local(&mut b, usize_ty());
            b.set(counter, zero, AT);
            let lp = b.open_loop();
            let block = b.open_block();
            let current = b.get(counter, usize_ty(), AT);
            let end = b.get(n, usize_ty(), AT);
            let condition = b.prim(PrimOp::Lt as u32, &[current, end], Ty::BOOL, AT);
            test_branch(&mut b, lp.0.raw(), condition);
            let item = b.get(counter, usize_ty(), AT);
            let p = push(&mut b, acc, item);
            let before = b.get(counter, usize_ty(), AT);
            let step = b.prim(PrimOp::Add as u32, &[before, one], usize_ty(), AT);
            b.set(counter, step, AT);
            let block = b.close_block(block, None, Ty::VOID, AT);
            let l = b.close_loop(lp, block, Ty::VOID, AT);
            loops.push((l.0, p.0));
        }
        let root = b.close_block(root, None, Ty::VOID, AT);
        (finish(b, root), loops)
    }

    #[test]
    fn a_push_a_reservation_covers_has_room_in_linear_work() {
        let (body, loops) = reserved_loops(3, false);
        inspect(&body, &|_| false, |facts| {
            for &(l, p) in &loops {
                assert_eq!(facts.room(l), [p as usize]);
            }
        });
        let (body, loops) = reserved_loops(3, true);
        inspect(&body, &|_| false, |facts| {
            for &(l, _) in &loops {
                assert!(facts.room(l).is_empty());
            }
        });
        let (mut body, loops) = reserved_loops(2, false);
        run(&mut body, &Facts, false).expect("no splice");
        assert!(
            loops
                .iter()
                .all(|&(_, p)| !IntrinsicOp::has_room(body.data[p as usize][0]))
        );
        run(&mut body, &Facts, true).expect("no splice");
        assert!(
            loops
                .iter()
                .all(|&(_, p)| IntrinsicOp::has_room(body.data[p as usize][0]))
        );
        // Every reservation sits before every loop, so each walk back
        // passes the other lists' instructions; it lists only its own.
        let mut work = Vec::new();
        for k in [16, 32] {
            let (mut body, _) = reserved_loops(k, false);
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
            let current = b.get(index, usize_ty(), AT);
            let condition = b.prim(PrimOp::Lt as u32, &[current, bound], Ty::BOOL, AT);
            test_branch(&mut b, lp.0.raw(), condition);
            let vector = b.get(v, VECTOR, AT);
            let at = b.get(index, usize_ty(), AT);
            let args = b.refs_record(&[vector, at]);
            let lane = b.emit(Tag::Vector, VecOp::Lane as u32, args, Ty::I32, AT);
            lanes.push(lane.0);
            let before = b.get(index, usize_ty(), AT);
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
            let current = b.get(index, usize_ty(), AT);
            let condition = b.prim(PrimOp::Lt as u32, &[current, bound], Ty::BOOL, AT);
            test_branch(&mut b, lp.0.raw(), condition);
            let vector = b.get(v, VECTOR, AT);
            let at = b.get(index, usize_ty(), AT);
            let args = b.refs_record(&[vector, at]);
            lanes.push(b.emit(Tag::Vector, VecOp::Lane as u32, args, Ty::I32, AT).0);
            let before = b.get(index, usize_ty(), AT);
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
        let whole = b.get(text, Ty::STRING, AT);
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
            let value = b.get(k, usize_ty(), AT);
            b.set(offset, value, AT);
            b.set(at, zero, AT);
            let bound = b.const_value(usize_ty(), if m < n / 2 { 32 } else { 60 });
            let read = b.get(k, usize_ty(), AT);
            let condition = b.prim(PrimOp::Lt as u32, &[read, bound], Ty::BOOL, AT);
            let arm = b.open_block();
            let lp = b.open_loop();
            let block = b.open_block();
            let (whole, current) = (b.get(size, usize_ty(), AT), b.get(at, usize_ty(), AT));
            let left = b.prim(PrimOp::Sub as u32, &[whole, current], usize_ty(), AT);
            let fits = b.prim(PrimOp::Ge as u32, &[left, wide], Ty::BOOL, AT);
            test_branch(&mut b, lp.0.raw(), fits);
            let string = b.get(text, Ty::STRING, AT);
            let base = b.get(at, usize_ty(), AT);
            let by = b.get(if m == 0 { offset } else { k }, usize_ty(), AT);
            let index = b.prim(PrimOp::Add as u32, &[base, by], usize_ty(), AT);
            let args = b.refs_record(&[string, index]);
            let load = b.emit(Tag::Vector, VecOp::LoadStr as u32, args, VECTOR, AT);
            loads.push(load.0);
            let before = b.get(at, usize_ty(), AT);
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
            let value = b.get(from, REF_LIST, AT);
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
        let current = b.get(index, usize_ty(), AT);
        let end = b.get(bound, usize_ty(), AT);
        let condition = b.prim(PrimOp::Lt as u32, &[current, end], Ty::BOOL, AT);
        test_branch(&mut b, lp.0.raw(), condition);
        for &copy in &copies {
            load(&mut b, copy, 1);
        }
        let before = b.get(index, usize_ty(), AT);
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
}
