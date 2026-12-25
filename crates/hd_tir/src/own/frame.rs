//! Frame locals (`crates/hd_wasm/DESIGN.md` §23.38): locals that
//! local references point into, which the backend may keep in a slot of
//! the function's frame rather than a counted cell. A slot holds no count,
//! so every use of a value that may point into the local counts as a use
//! of it, and insertion drops it after the last one. Such uses stay in
//! the local's scope (`spec/lang/13-values-and-references.md#local-scope`).
//!
//! 1. **Candidates.** A local of the root sub-body, a parameter too but
//!    not a capture, every `Ref` of whose storage is local
//!    (`ref_word::LOCAL`) there, in a root with no suspension point,
//!    however many. A parameter's value moves into its slot at entry.
//! 2. **Origins.** Per value and local, the candidates it may point into,
//!    as the checker solves them (`hd_check/src/dep_results.rs`) but over
//!    this body, where the inliner binds parameters to locals: a `Ref`
//!    points where its place lies, a read of a reference holds what its
//!    place holds, a `Store` adds to what its place's locals hold (an
//!    element's is whatever holds its list, as for a `ListPush` or
//!    `MapSet`; through a pointer, only the locals whose type may hold a
//!    reference, [`note_inert`]), a
//!    `Break` to its target, and any other value that may hold a reference
//!    ([`OwnCx::holds_ref`]) or a suspension, which holds what its call's
//!    arguments held (`ref.dep.suspension`, [`OwnCx::holds_suspension`]),
//!    takes its operands' and its blocks'. A call result takes an
//!    argument `&place`'s only when the checker's call-loan rows link the
//!    two (`Body::loan_slots`, `ref.dep.call`), and else what the place
//!    holds ([`unlent_arg`]). A read
//!    through a reference may become a borrow, which lives on what it
//!    reads, so its uses keep those locals alive too (`dep`).
//! 3. **Escapes.** A candidate keeps its cell when a value with its origin
//!    is stored where no local of the body holds it, returned (a default
//!    argument's body returns its value), awaited,
//!    captured, read by a cleanup suite (which runs after a jump dropped
//!    what it leaves), or consumed by an instruction other than a call
//!    whose value holds no reference.
//!
//! Their `Ref`s get `ref_word::FRAME`, and move never takes their count.
//!
//! 4. **Cell locals.** In every sub-body, a local that keeps its cell (a closure captures it,
//!    or a candidate escapes) is tracked the same way, after the frame
//!    candidates: the uses of what points into it are its accesses too, so
//!    its drop follows them, as a frame local's does. A reference into
//!    what a cell holds (an element of a list in it) takes no count of the
//!    cell, so the local's own count keeps the cell alive until then.
//! 5. **Roots.** A counted local a place dereferences (`[*$p .items]`) or
//!    takes an element of (`[$xs [%i]]`), or whose value, or a part of it
//!    held in place (`[$h .p]`), a coercion or a call lends as a local
//!    reference (`ref.convert.lend`, [`OwnCx::lends`]), is tracked the
//!    same way (`ref.box.root`), a captured one too (`fn.capture.cell`:
//!    a read of it copies, the copy drops after the call that lends it,
//!    and no `Ref` makes it a cell local of rule 4), in a body with no
//!    frame candidate too: what a
//!    reference or a borrowed read through it points into holds no count
//!    of its object or buffer, so the uses of what may point there are the
//!    local's uses too, and its drop or a move of it waits for them (the
//!    move pass reads them through [`roots`]). A value such a coercion
//!    lends stays undropped until the reference's last use (insertion,
//!    rule 2).
//! 6. **Frame cells** ([`plan_cells`]). A local a closure of the root
//!    shares, whose closure never leaves the frame, could live in a frame
//!    slot: the closure value points into it, and rule 3's escapes apply,
//!    with a call that may keep its argument, a compiler-supplied call,
//!    another closure's capture, a slot of a collection, and a local
//!    declared outside the loop round that declares the cell (each round
//!    reuses the slot) added. Its captures become
//!    `CaptureMode::Frame`, and every use of what may point into it is
//!    its use, so insertion drops it after the closure's last use.
//! 7. **Raw uses** ([`UseKind::DropOnly`]). A use that reaches a local
//!    only through raw addresses (a `usize` or a `Ptr` computed from an
//!    address read out of it, then `load_u32`, `copy`, `[ptr %p]`) holds
//!    no loan of it: the memory such an address names moves with the
//!    local's value. It delays the local's drop (insertion counts it) but
//!    never makes a read of the local a copy (the move and derivation
//!    passes skip it). A local moved out before such a use has no drop,
//!    and one still owned there drops after it. A call that views a
//!    value's memory as an address (`CallMemory::Derive`:
//!    `string_bytes(text)`) makes the same raw uses of what it views: of
//!    a local it reads, and of a value no local holds (a call's result, a
//!    temporary's field, [`viewed_values`]), whose drop insertion places
//!    after them too. This is Go's `runtime.KeepAlive`, which the passes
//!    apply, so no lowering or std function has to; the verifier checks
//!    it on its own analysis (`ir::owned::raw_owners`).
//! 8. **Frame environments** (#2918, [`plan_cells`]). A closure of the
//!    root that makes a function object, whose value never leaves the
//!    frame by rule 6's escapes and that no aggregate holds (a release
//!    through an aggregate finds the count by the block that holds the
//!    address, and a thread's stack is a block), keeps its environment in a slot of the
//!    frame (`sub_flags::FRAME_ENV`): a zero count word, then its captures
//!    with no count. Each local it copies is planned as a frame cell is,
//!    so a call that may keep the value (the callee's summary keeps that
//!    parameter: it stores, returns, captures or suspends with it) lets it
//!    escape, and every use of what may point into the closure is that
//!    local's use, so its drop, or a move of it, follows the closure's
//!    last use. The environment's slot is the closure's, so a holder must
//!    not outlive the closure's loop round. Only insertion's run decides
//!    ([`Query::Insertion`]); the move pass moves no capture of such a closure, and
//!    the count packets state no copy of its captures. This is Swift's
//!    `partial_apply [on_stack]` of a non-escaping closure
//!    (`ClosureLifetimeFixup`), whose context borrows its captures and is
//!    freed by `dealloc_stack` after the last use; hd decides it from the
//!    value's uses and the callee summaries, not from a `@noescape` type.

use hd_base::SliceSort as _;

mod origins;
use origins::{Column, Origins, Worklist};

#[cfg(test)]
mod tests;

use super::{CallMemory, OwnCx, Role, fill, operands};
use crate::ir::{
    Body, BodyKind, Callee, DEREF, LoanSlot, NONE, PlaceView, Proj, ReadMode, Ref, Root, Tag,
    Topology, VARIANT, Word, local_flags, slots, u32_of,
};

enum Mark {
    Reference(usize),
    Capture(usize),
    /// A sub-body whose one `Closure` keeps its environment in the frame
    /// (rule 8).
    Env(usize),
    /// A `ClosureToFn` coercion that makes its object in the frame (rule 8).
    Coerce(usize),
}

/// How an instruction uses a local through what may point into it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UseKind {
    /// Through a reference, or a value read through one: a borrow of the
    /// local, which neither its drop nor a move of it may precede.
    Access,
    /// Through raw addresses alone (rule 7): only the local's drop waits
    /// for it.
    DropOnly,
}

/// Frame locals' dense tables, reused across bodies.
#[derive(Default)]
pub(crate) struct Tables {
    marks: Vec<Mark>,
    /// Per local: its candidate bit, or 0.
    bit: Vec<Origins>,
    /// Per local: whether some `Ref` of its storage rules it out.
    bad: Vec<bool>,
    /// The candidates, by bit.
    cands: Vec<u32>,
    /// Per value and per local: the candidates it may point into.
    val: Vec<Origins>,
    /// Root-owner queries only: the local each Read chain takes storage from.
    read_roots: Vec<Root>,
    held: Vec<Origins>,
    /// Per value and per local: the candidates a value read through a
    /// reference lives on, as a borrow of it does (a superset of `val`'s
    /// and `held`'s uses: these only extend a local's life).
    dep: Vec<Origins>,
    ldep: Vec<Origins>,
    /// Per value and per local: whether it may become an address
    /// ([`addresses`]).
    addr: Vec<bool>,
    /// Per value: whether a call views its memory as an address
    /// (`CallMemory::Derive`: `string_bytes(text)`'s `text`).
    viewed: Vec<bool>,
    /// Per local, the places in it a read of which may become an address:
    /// records of a length and that many step codes
    /// ([`PlaceView::push_steps`]).
    laddr: Vec<Vec<u32>>,
    /// Per value: the local whose own storage the address it holds was
    /// read out of (`[$xs .buffer .ptr]`, then `Ptr.offset` of it);
    /// `NONE` for none and [`MANY_OWNERS`] for more than one ([`owners`]).
    owner: Vec<u32>,
    /// [`addresses`]' derivation edges, (value, the value it is made
    /// from), and its adjacency scratch.
    edges: Vec<(u32, u32)>,
    edge_start: Vec<u32>,
    edge_to: Vec<u32>,
    // Reused per address walk. After collecting the edges the operand
    // buffer becomes the owners worklist.
    address_values: Vec<u32>,
    address_path: Vec<u32>,
    address_parts: Vec<hd_types::Ty>,
    made: Vec<bool>,
    /// The checker's call-loan rows (`Body::loan_slots`), as (call,
    /// argument position, origin), sorted ([`index_loans`]).
    loans: Vec<(u32, u32, u32)>,
    /// The candidates a use lets escape.
    out: Origins,
    /// The candidates whose local's type holds no reference and none of
    /// whose places may become an address ([`note_inert`]): no slot in them
    /// holds what a store through a pointer writes.
    inert: Origins,
    /// The candidates the last run found frame locals.
    frame: Origins,
    /// Projected places for a field-liveness query; empty for frame planning.
    targets: Vec<(u32, u32)>,
    ops: Vec<super::Operand>,
    /// Subscribers of the unbounded cell-origin analysis.
    work: Option<std::cell::RefCell<Worklist>>,
    /// Roots (rule 5): a value whose references are all counted, or a
    /// call's result of a counted type that holds no reference, keeps its
    /// own count of what it points into (or the borrow pass lends it only
    /// from a place that outlives it), so it carries no origin. A scalar
    /// read through the root still does: an address may become a `Ptr`
    /// and then a reference.
    roots: bool,
    /// Unbounded whole-local liveness has no projected-field mask.
    whole: bool,
    /// Frame cells ([`plan_cells`]): a closure points into the locals it
    /// shares, and a call that may keep an argument, an instruction the
    /// compiler supplies, or another closure's capture lets it escape.
    cells: bool,
    /// Frame cells only, per local: the first instruction of the innermost
    /// loop of the sub-body around its first store, and the loop's, or `NONE`.
    /// Each round reuses a slot, so a closure over it must not be stored in
    /// a local that outlives the round.
    round: Vec<(u32, u32)>,
    /// Frame cells only, per local: its first store, or `NONE` for a
    /// parameter, which holds a value from before any loop.
    decl: Vec<u32>,
    /// Frame cells only: the closures whose environment may live in the
    /// frame (rule 8), then those that do.
    envs: Vec<u32>,
    /// Frame cells only: each `ClosureToFn` coercion whose object may live
    /// in the frame and the local whose value it reads (rule 8), then
    /// those whose object does.
    coerces: Vec<(u32, u32)>,
    /// Insertion's run ([`Query::Insertion`]): no `copy` is decided yet, since the
    /// counted-copy elision may still lend one ([`super::derive`]).
    undecided: bool,
    /// Frame cells only, per instruction: the local a rule 8 coercion
    /// reads, or `NONE`.
    coerce_src: Vec<u32>,
    /// The verifier's query ([`Tables::loans`]).
    loans_only: bool,
}

impl Tables {
    /// Tables for a query of loans alone: a number lives on nothing,
    /// whatever it was counted from or read out of. A pass must take
    /// `n` in `n := count(&r)` for a possible address of `r`'s storage, so
    /// that `r` drops after its last use. The verifier asks what a move of
    /// a part of `r` empties, and the memory an address names moves with
    /// the value (rule 7), so an element `xs[n]`, or an iterator that
    /// holds `n` beside a reference, is no use of `r`.
    pub(crate) fn loans() -> Self {
        Self {
            loans_only: true,
            ..Self::default()
        }
    }

    /// Read an origin fact and subscribe the current transfer to it.
    fn fact(&self, kind: Column, index: usize) -> Origins {
        let column = match kind {
            Column::Value => &self.val,
            Column::Held => &self.held,
            Column::Dependency => &self.dep,
            Column::LocalDependency => &self.ldep,
        };
        let Some(value) = column.get(index) else {
            return Origins::default();
        };
        if let Some(work) = &self.work {
            work.borrow_mut().read(kind, index);
        }
        value.clone()
    }

    fn grow_fact(&mut self, kind: Column, index: usize, value: Origins) -> bool {
        let column = match kind {
            Column::Value => &mut self.val,
            Column::Held => &mut self.held,
            Column::Dependency => &mut self.dep,
            Column::LocalDependency => &mut self.ldep,
        };
        let grew = grow(&mut column[index], value);
        if grew && let Some(work) = &mut self.work {
            work.get_mut().grew(kind, index);
        }
        grew
    }

    /// Whether the last [`Query::run`] found local `l` a frame local.
    pub(crate) fn is_frame(&self, l: usize) -> bool {
        self.bit
            .get(l)
            .is_some_and(|m| m.clone() & self.frame.clone() != 0)
    }

    /// The candidates the value word `v` may point into.
    fn of(&self, v: u32) -> Origins {
        if v == NONE || Ref(v).as_inst().is_none() {
            return Origins::default();
        }
        self.fact(Column::Value, v as usize)
    }

    /// The one local whose own storage pointer `v` addresses ([`owners`]).
    fn owner_of(&self, v: u32) -> Option<u32> {
        let l = *self.owner.get(v as usize)?;
        (l != NONE && l != MANY_OWNERS).then_some(l)
    }

    /// The candidates whose memory pointer `v` addresses: where it points
    /// as a value, and the storage an address read lives on, as
    /// `[$xs .buffer .ptr]` lives on `$xs` ([`step`]'s `through`).
    fn addressed(&self, v: u32) -> Origins {
        if v == NONE || Ref(v).as_inst().is_none() {
            return Origins::default();
        }
        self.of(v) | self.fact(Column::Dependency, v as usize)
    }

    /// The candidates the place at `word` lies in and those the value there
    /// may point into; `None` for a place no local of the body holds (a
    /// parameter's referent, a top-level binding).
    fn place(&self, b: &Body, word: u32) -> Option<(Origins, Origins)> {
        let p = b.view(word);
        let (mut lies, mut held) = match p.root {
            Root::Local(l) => (
                self.bit[l as usize].clone(),
                self.fact(Column::Held, l as usize),
            ),
            // A read of all of a local (`%h = Read [$xs]`) is that local's
            // storage, a borrow's, or a copy sharing its buffer.
            Root::Value(v) if self.roots => (
                match self.read_roots[v as usize] {
                    Root::Local(local) => self.bit[local as usize].clone(),
                    _ => Origins::default(),
                },
                self.of(v),
            ),
            Root::Value(v) => match whole_local_read(b, v) {
                Some(w) => (
                    self.place(b, w)
                        .map_or_else(Origins::default, |(lies, _)| lies),
                    self.of(v),
                ),
                None => (Origins::default(), self.of(v)),
            },
            // The memory a pointer addresses, a list's buffer slot that std
            // code reads through `Buffer.at`: as an element, it lies in no
            // local's storage, and holds what the locals the pointer points
            // into hold (`ref.dep.scope`).
            Root::Ptr(v) => (
                Origins::default(),
                self.holdings(&self.addressed(v))
                    | self
                        .owner_of(v)
                        .map_or_else(Origins::default, |l| self.fact(Column::Held, l as usize)),
            ),
            _ => return None,
        };
        if let Root::Local(l) = p.root
            && !self.targets.is_empty()
            && !self.whole
        {
            // A direct field reference lends just that field. A reference
            // derived through another reference keeps its parent's origins.
            let prefix: Vec<_> = p
                .steps(b)
                .take_while(|s| matches!(s, Proj::Field(_) | Proj::Variant(_)))
                .collect();
            let mut mask = Origins::default();
            for (k, &(local, word)) in self.targets.iter().enumerate() {
                if local == l
                    && prefix
                        .iter()
                        .copied()
                        .zip(b.view(word).steps(b))
                        .all(|(a, c)| a == c)
                {
                    mask |= Origins::bit(k);
                }
            }
            lies &= mask;
        }
        for s in p.steps(b) {
            match s {
                // Through a reference: where it points, and what is there.
                Proj::Deref if held != 0 => (lies, held) = (held.clone(), self.holdings(&held)),
                Proj::Deref if !self.targets.is_empty() => {
                    return Some((lies, held));
                }
                // Through a reference no candidate holds: no origin known.
                Proj::Deref => lies = Origins::default(),
                _ => {}
            }
        }
        Some((lies, held))
    }

    /// The locals whose values hold the slot at `word`, as a store into it
    /// reaches them: the root local when no reference lies on the way, and
    /// the candidates a reference on the way points into.
    fn slot_holders(&self, b: &Body, word: u32) -> (Option<u32>, Origins) {
        let p = b.view(word);
        let (mut direct, mut lies, mut held) = match p.root {
            Root::Local(l) => (
                Some(l),
                self.bit[l as usize].clone(),
                self.fact(Column::Held, l as usize),
            ),
            Root::Value(v) => (
                whole_local_read(b, v).and_then(|w| b.view(w).local()),
                whole_local_read(b, v)
                    .and_then(|w| self.place(b, w))
                    .map_or_else(Origins::default, |(lies, _)| lies),
                self.of(v),
            ),
            // A store through a pointer, into a list's buffer slot as std's
            // `IndexSet` makes one, reaches the locals it points into: the
            // list's own local, which now holds what is stored.
            Root::Ptr(v) => (
                self.owner_of(v),
                self.addressed(v),
                self.holdings(&self.addressed(v)),
            ),
            _ => return (None, Origins::default()),
        };
        for s in p.steps(b) {
            if s == Proj::Deref {
                direct = None;
                (lies, held) = (held.clone(), self.holdings(&held));
            }
        }
        (direct, lies)
    }

    /// A slot `holders` hold now holds what `m` points into: if no local
    /// of the body holds it, that escapes. Whether any set grew.
    fn stored(&mut self, (direct, holders): (Option<u32>, Origins), m: Origins) -> bool {
        let mut changed = false;
        if let Some(l) = direct {
            changed |= self.hold(l, m.clone());
        }
        for k in holders.bits() {
            if let Some(&l) = self.cands.get(k).filter(|&&l| l != NONE) {
                changed |= self.hold(l, m.clone());
            }
        }
        if direct.is_none() && holders == 0 {
            changed |= grow(&mut self.out, m);
        }
        changed
    }

    /// Local `l` holds what `m` points into. What it outlives the round of
    /// escapes (a local reference cannot: `ref.dep.scope.loop`).
    fn hold(&mut self, l: u32, m: Origins) -> bool {
        let mut out = Origins::default();
        if !self.round.is_empty() {
            for k in m.bits() {
                let Some(&c) = self.cands.get(k).filter(|&&c| c != NONE) else {
                    continue;
                };
                let (first, end) = self.round[c as usize];
                if first != NONE && !(first..=end).contains(&self.decl[l as usize]) {
                    out |= Origins::bit(k);
                }
            }
        }
        self.grow_fact(Column::Held, l as usize, m) | grow(&mut self.out, out)
    }

    /// What the candidates `m` hold.
    fn holdings(&self, m: &Origins) -> Origins {
        let mut out = Origins::default();
        for k in m.bits() {
            if let Some(&c) = self.cands.get(k).filter(|&&c| c != NONE) {
                out |= self.fact(Column::Held, c as usize);
            }
        }
        out
    }
}

/// The set bits of `m`.
fn bits(mut m: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        (m != 0).then(|| {
            let k = m.trailing_zeros() as usize;
            m &= m - 1;
            k
        })
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Query {
    /// Before copy elision, also place closure environments (rule 8).
    Insertion,
    /// All uses after insertion, including roots and cells.
    All,
    /// Only frame results matter. Skip independent non-frame walks.
    Frames,
}

impl Query {
    /// Finds frame locals and marks their references. Insertion also marks
    /// closure environments (rule 8) and needs every use for drop placement.
    /// The move pass reads only frame uses here and queries roots separately.
    pub(crate) fn run(
        self,
        b: &mut Body,
        topo: &Topology,
        cx: &dyn OwnCx,
        t: &mut Tables,
        uses: impl FnMut(u32, u32, bool, UseKind),
    ) {
        let mut marks = std::mem::take(&mut t.marks);
        marks.clear();
        analyze(b, topo, cx, t, self, uses, &mut |mark| marks.push(mark));
        for mark in marks.drain(..) {
            match mark {
                Mark::Reference(i) => b.data[i][1] |= crate::ir::ref_word::FRAME,
                Mark::Capture(c) => b.cap_mode[c] = crate::ir::CaptureMode::Frame,
                Mark::Env(sub) => {
                    if self == Self::Insertion {
                        b.sub_flags[sub] |= crate::ir::sub_flags::FRAME_ENV;
                    }
                }
                Mark::Coerce(i) => {
                    if self == Self::Insertion && !b.closure_to_frame_fn(i) {
                        b.set_closure_in_frame(i);
                    }
                }
            }
        }
        t.marks = marks;
    }

    /// Observe frame/cell uses without changing reference or capture marks.
    pub(crate) fn uses(
        self,
        b: &Body,
        topo: &Topology,
        cx: &dyn OwnCx,
        t: &mut Tables,
        uses: impl FnMut(u32, u32, bool, UseKind),
    ) {
        analyze(b, topo, cx, t, self, uses, &mut |_| {});
    }
}

/// The sub-body whose frame holds each local's view slot, or `NONE`
/// (#3136). A match guard's view (`local_flags::VIEW`,
/// `flow.match.guard.borrow`) holds its payload with no count, so a
/// counted cell, which releases what it holds, can never keep it. When
/// every `Ref` of a view is a local reference in one sub-body, and no
/// closure captures the view, its address stays in the guard. It then
/// lives in a slot of that sub-body's frame: the frame object of a
/// suspending root or closure, or else the local stack. One scan of the
/// body.
pub(crate) fn view_homes(b: &Body, topo: &Topology) -> Vec<u32> {
    use crate::ir::{local_flags, ref_word};
    const BAD: u32 = NONE - 1;
    let mut home: Vec<u32> = b
        .local_flags
        .iter()
        .map(|&f| {
            if f & local_flags::VIEW != 0 {
                NONE
            } else {
                BAD
            }
        })
        .collect();
    if home.iter().all(|&h| h == BAD) {
        return vec![NONE; home.len()];
    }
    for c in &b.cap_local {
        home[c.idx()] = BAD;
    }
    for i in 0..b.len() {
        if b.tags[i] != Tag::Ref {
            continue;
        }
        let Some(l) = b.local_in_place(b.data[i][0]).map(hd_base::LocalId::idx) else {
            continue;
        };
        let sub = topo.sub[i];
        home[l] = match home[l] {
            BAD => BAD,
            _ if b.data[i][1] & ref_word::LOCAL == 0 => BAD,
            NONE => sub,
            h if h == sub => h,
            _ => BAD,
        };
    }
    for h in &mut home {
        if *h == BAD {
            *h = NONE;
        }
    }
    home
}

/// Marks `ref_word::FRAME` on each `Ref` of a view that has a slot
/// ([`view_homes`]); `storage::run` places the slot from the same homes.
fn view_slots(b: &Body, topo: &Topology, marks: &mut impl FnMut(Mark)) {
    let home = view_homes(b, topo);
    if home.iter().all(|&h| h == NONE) {
        return;
    }
    for i in (0..b.len()).filter(|&i| b.tags[i] == Tag::Ref) {
        if b.local_in_place(b.data[i][0])
            .is_some_and(|l| home[l.idx()] != NONE)
        {
            marks(Mark::Reference(i));
        }
    }
}

fn analyze(
    b: &Body,
    topo: &Topology,
    cx: &dyn OwnCx,
    t: &mut Tables,
    query: Query,
    mut uses: impl FnMut(u32, u32, bool, UseKind),
    marks: &mut impl FnMut(Mark),
) {
    let (n, locals) = (b.len(), b.local_ty.len());
    t.undecided = query == Query::Insertion;
    fill(&mut t.bit, locals, Origins::default());
    fill(&mut t.bad, locals, false);
    t.cands.clear();
    t.targets.clear();
    t.out = Origins::default();
    t.frame = Origins::default();
    view_slots(b, topo, marks);
    // A suspending root keeps its locals in its frame object, so none is
    // a frame slot but a view's, and a reference into one of its cells,
    // or one its synchronous closures lend, holds no count of the cell.
    if runs_framed(b, topo, cx) {
        if query != Query::Frames {
            extra_cell_uses(b, cx, t, |_| true, &mut uses);
            root_uses(b, cx, t.undecided, &mut uses);
        }
        return;
    }
    cell_uses(b, topo, cx, t.undecided, &mut uses, marks);
    for c in &b.cap_local {
        t.bad[c.idx()] = true;
    }
    for i in 0..n {
        if b.tags[i] != Tag::Ref {
            continue;
        }
        let Some(l) = b.local_in_place(b.data[i][0]).map(hd_base::LocalId::idx) else {
            continue;
        };
        if b.data[i][1] & crate::ir::ref_word::LOCAL == 0 || topo.sub[i] != 0 {
            t.bad[l] = true;
        }
    }
    let lends = lent_owners(b, cx, t);
    for &(i, l) in &lends {
        if topo.sub[i as usize] != 0 {
            t.bad[l as usize] = true;
        }
    }
    // The frame candidates take the first bits, then cell locals from
    // every sub-body. Only the root may use physical frame slots.
    for cells in [false, true] {
        let refs = (0..n).filter(|&i| b.tags[i] == Tag::Ref).filter_map(|i| {
            let l = b.local_in_place(b.data[i][0])?.idx();
            Some((i, l))
        });
        let lent = lends.iter().map(|&(i, l)| (i as usize, l as usize));
        for (i, l) in refs.chain(lent) {
            if !cells && topo.sub[i] != 0 {
                continue;
            }
            if t.bad[l] == cells && t.bit[l] == 0 {
                t.bit[l] = Origins::bit(t.cands.len());
                t.cands.push(u32_of(l));
            }
        }
    }
    for k in 0..t.cands.len() {
        if t.bad[t.cands[k] as usize] {
            t.out |= Origins::bit(k);
        }
    }
    if t.cands.is_empty() {
        if query != Query::Frames {
            root_uses(b, cx, t.undecided, &mut uses);
        }
        return;
    }
    fill(&mut t.val, n, Origins::default());
    fill(&mut t.held, locals, Origins::default());
    fill(&mut t.dep, n, Origins::default());
    fill(&mut t.ldep, locals, Origins::default());
    if lends.is_empty() {
        addresses(b, cx, t);
    }
    index_loans(b, t);
    let mut ops = std::mem::take(&mut t.ops);
    note_inert(b, cx, t);
    let mut changed = true;
    while changed {
        changed = false;
        for i in 0..n {
            changed |= step(b, cx, t, &mut ops, i);
        }
    }
    escape_exits(b, t);
    t.ops = ops;
    let tracked = Origins::below(t.cands.len());
    let frame = tracked.without(&t.out);
    t.frame = frame.clone();
    let mut ops = std::mem::take(&mut t.ops);
    for i in 0..n {
        let a = b.data[i][0];
        let (m, raw) = used_at(b, cx, t, i, &mut ops);
        for k in (m & tracked.clone()).bits() {
            let kind = use_kind(&raw, k);
            uses(u32_of(i), t.cands[k], frame.contains(k), kind);
        }
        if b.tags[i] == Tag::Ref
            && let Some(l) = b.local_in_place(a)
            && frame.clone() & t.bit[l.idx()].clone() != 0
        {
            marks(Mark::Reference(i));
        }
    }
    t.ops = ops;
    // Both queries report only non-frame uses and change no marks.
    if query != Query::Frames {
        extra_cell_uses(b, cx, t, |_| true, &mut uses);
        root_uses(b, cx, t.undecided, &mut uses);
    }
}

/// Each call that makes a reference from an address one local's own
/// storage owns ([`Tables::owner`]), with that local. Which calls do is a
/// declared fact, not a name: [`OwnCx::plain_result`] says the result is
/// a plain reference, and [`OwnCx::raw_addresses`] marks the argument it
/// is made from (`Ptr.as_ref`, `Ptr.as_mut`). The copy of
/// `List.index_mut` reads `[$xs .buffer .ptr]` once sroa forwards `self`
/// to `$xs`, where the call it was copied from passed `&mut xs`; the
/// reference lends the local as that `Ref` did (rule 1), so the local is
/// a candidate and what is stored through the reference is held by it
/// (rule 2). An address no one local owns (two lists', or one read
/// through a reference) lends nothing here, as before. Runs
/// [`addresses`] when there is any such call.
fn lent_owners(b: &Body, cx: &dyn OwnCx, t: &mut Tables) -> Vec<(u32, u32)> {
    let made_from = |i: usize| {
        let c = (b.tags[i] == Tag::Call).then(|| b.callee(i)).flatten()?;
        let mask = cx.raw_addresses(&c);
        (cx.plain_result(&c) && mask.is_power_of_two()).then(|| mask.trailing_zeros() as usize)
    };
    if !(0..b.len()).any(|i| made_from(i).is_some()) {
        return Vec::new();
    }
    addresses(b, cx, t);
    (0..b.len())
        .filter_map(|i| {
            let &v = b.call_args(i).get(made_from(i)?)?;
            Some((u32_of(i), t.owner_of(v)?))
        })
        .collect()
}

/// Whether the root of `b` runs over a frame object: it has a suspension
/// point, or its item suspends and it isn't an entry root, which would
/// end on its first poll.
pub(crate) fn runs_framed(b: &Body, topo: &Topology, cx: &dyn OwnCx) -> bool {
    let point = (0..b.len()).any(|i| b.tags[i].is_await() && topo.sub[i] == 0);
    point || b.kind != BodyKind::Default && cx.suspending(b.item) && !cx.entry_root(b.item)
}

/// Each local's first store and the loop round around it ([`Tables::round`]).
/// Only a store in the sub-body that declares the local counts: a
/// closure's store to a local it captures (`base = base + 5` in its body)
/// assigns the outer local, and may come first in instruction order, as
/// it does when a pattern binds the local after the closure is lowered.
///
/// Cost: one pass over the body, plus a sort of the captures.
fn rounds(b: &Body, topo: &Topology, t: &mut Tables) {
    let locals = b.local_ty.len();
    fill(&mut t.round, locals, (NONE, NONE));
    fill(&mut t.decl, locals, NONE);
    let mut captured: Vec<(u32, u32)> = Vec::new();
    for i in 0..b.len() {
        if b.tags[i] == Tag::Closure {
            let sub = b.data[i][0];
            captured.extend(closure_caps(b, i).map(|(l, _)| (sub, l.raw())));
        }
    }
    captured.sort_stable();
    for i in (0..b.len()).rev() {
        if b.tags[i] != Tag::Store {
            continue;
        }
        let Some(l) = b.view(b.data[i][0]).local().map(|l| l as usize) else {
            continue;
        };
        if b.local_flags[l] & local_flags::PARAM != 0
            || captured.binary_search(&(topo.sub[i], u32_of(l))).is_ok()
        {
            continue;
        }
        t.decl[l] = u32_of(i);
        let lp = topo.loop_of[i];
        t.round[l] = if lp != NONE && topo.sub[lp as usize] == topo.sub[i] {
            (topo.first[lp as usize], lp)
        } else {
            (NONE, NONE)
        };
    }
}

/// Frame cells: plans each local of the root a closure shares (a
/// `Shared` capture) that may live in a frame slot into `t`, and returns
/// their bits. The closure value points into the cell, and the cell
/// escapes as a frame candidate's value does (rule 3), and also when a
/// call that may keep an argument ([`super::keeps_arg`]) is passed it, an
/// `Intrinsic` or host call reads it, or another closure captures it. A
/// local some closure copies or moves, one a closure outside the root
/// shares, or one with a `Ref` that rule 1 rules out, is none.
///
/// Frame environments (rule 8) take bits here too: each local a closure
/// of [`env_closures`] copies is a candidate its value points into, so
/// that value escapes as a frame cell's does. The environment's slot is
/// the closure's, so the round a holder must not outlive is the
/// closure's loop round. Another root closure may copy such a local too,
/// as any read does. A local two such closures in different rounds copy,
/// or one some closure both copies and shares, is none. The
/// closures whose every capture stays in the frame are left in
/// `t.envs`, and the bits returned are the frame cells' and their
/// locals'.
///
/// Cost: one pass to number the candidates, then a worklist over the
/// body's transfers: a fact only grows, by at most one bit per
/// candidate, and each growth schedules only the transfers that read it,
/// so the work is O(candidates a fact holds * (instructions + fact
/// reads)), whatever the loop nesting. A fact keeps only its nonzero
/// words, so independent references cost one bit each.
fn plan_cells(b: &Body, topo: &Topology, cx: &dyn OwnCx, t: &mut Tables) -> Origins {
    let (n, locals) = (b.len(), b.local_ty.len());
    t.cells = true;
    t.cands.clear();
    t.targets.clear();
    t.out = Origins::default();
    t.frame = Origins::default();
    fill(&mut t.bit, locals, Origins::default());
    fill(&mut t.bad, locals, false);
    rounds(b, topo, t);
    env_closures(b, topo, cx, &mut t.envs);
    closure_coercions(b, topo, &mut t.coerces);
    crate::work::frame_env_work(3 * n);
    fill(&mut t.coerce_src, n, NONE);
    for &(i, l) in &t.coerces {
        t.coerce_src[i as usize] = l;
    }
    // Per local a rule 8 closure copies, or whose value a rule 8 coercion
    // reads: the round of that closure or coercion, or `None` for one no
    // such closure or coercion copies.
    let mut lent: Vec<Option<(u32, u32)>> = vec![None; locals];
    let mut shared = vec![false; locals];
    // Per local a root closure outside rule 8 copies: a copy of its value
    // is no frame cell's, but leaves a value a rule 8 closure lends.
    let mut plain = vec![false; locals];
    for &(i, l) in &t.coerces {
        let round = loop_round(topo, i as usize);
        if lent[l as usize].is_some_and(|r| r != round) {
            t.bad[l as usize] = true;
        }
        lent[l as usize] = Some(round);
    }
    let mut env = t.envs.iter().copied().peekable();
    for i in 0..n {
        match b.tags[i] {
            Tag::Ref => {
                if let Some(l) = b.local_in_place(b.data[i][0])
                    && (b.data[i][1] & crate::ir::ref_word::LOCAL == 0 || topo.sub[i] != 0)
                {
                    t.bad[l.idx()] = true;
                }
            }
            Tag::Closure => {
                let is_env = env.next_if_eq(&u32_of(i)).is_some();
                let round = loop_round(topo, i);
                for (l, m) in closure_caps(b, i) {
                    let copied = is_env && *m == crate::ir::CaptureMode::Copy;
                    if topo.sub[i] == 0 && !copied && *m == crate::ir::CaptureMode::Copy {
                        plain[l.idx()] = true;
                    } else if topo.sub[i] != 0 || !(m.shares() || copied) {
                        t.bad[l.idx()] = true;
                    } else if copied {
                        if lent[l.idx()].is_some_and(|r| r != round) {
                            t.bad[l.idx()] = true;
                        }
                        lent[l.idx()] = Some(round);
                    } else {
                        shared[l.idx()] = true;
                    }
                }
            }
            _ => {}
        }
    }
    for l in 0..locals {
        if (shared[l] && lent[l].is_some()) || (plain[l] && lent[l].is_none()) {
            t.bad[l] = true;
        }
    }
    for &(sub, capture) in &b.inlined.shared {
        if sub.raw() != 0 {
            t.bad[b.cap_local[capture as usize].idx()] = true;
        }
    }
    // Shared locals first, so frame cells keep their bits; then the
    // locals rule 8's closures copy.
    for copies in [false, true] {
        for i in (0..n).filter(|&i| b.tags[i] == Tag::Closure && topo.sub[i] == 0) {
            for (l, _) in closure_caps(b, i) {
                if lent[l.idx()].is_some() == copies && !t.bad[l.idx()] && t.bit[l.idx()] == 0 {
                    t.bit[l.idx()] = Origins::bit(t.cands.len());
                    t.cands.push(l.raw());
                }
            }
        }
        if copies {
            for &(_, l) in &t.coerces {
                let l = l as usize;
                if !t.bad[l] && t.bit[l] == 0 {
                    t.bit[l] = Origins::bit(t.cands.len());
                    t.cands.push(u32_of(l));
                }
            }
        } else {
            for &(sub, capture) in &b.inlined.shared {
                let l = b.cap_local[capture as usize];
                if sub.raw() == 0 && !t.bad[l.idx()] && t.bit[l.idx()] == 0 {
                    t.bit[l.idx()] = Origins::bit(t.cands.len());
                    t.cands.push(l.raw());
                }
            }
        }
    }
    if t.cands.is_empty() {
        t.envs.clear();
        t.coerces.clear();
        return Origins::default();
    }
    // A copied local's slot is its closure's environment.
    let mut lent_bits = Origins::default();
    for &l in &t.cands {
        if let Some(round) = lent[l as usize] {
            t.round[l as usize] = round;
            lent_bits |= t.bit[l as usize].clone();
        }
    }
    fill(&mut t.val, n, Origins::default());
    fill(&mut t.held, locals, Origins::default());
    fill(&mut t.dep, n, Origins::default());
    fill(&mut t.ldep, locals, Origins::default());
    addresses(b, cx, t);
    index_loans(b, t);
    let mut ops = std::mem::take(&mut t.ops);
    note_inert(b, cx, t);
    t.work = Some(std::cell::RefCell::new(Worklist::new(n, locals)));
    loop {
        let next = t.work.as_mut().and_then(|work| work.get_mut().next());
        let Some(i) = next else {
            break;
        };
        crate::work::frame_env_work(1);
        step(b, cx, t, &mut ops, i);
    }
    t.work = None;
    escape_exits(b, t);
    t.ops = ops;
    let kept = Origins::below(t.cands.len()).without(&t.out);
    // A frame environment is a function value only locals and calls hold:
    // an aggregate's release finds its count through the block that holds
    // it, and a thread's stack is such a block.
    let in_aggregates = aggregated(b, t);
    let kept_env = kept.without(&in_aggregates);
    // A closure keeps its environment in the frame when every local it
    // captures stays there; one a pass already moved there stays.
    let mut envs = std::mem::take(&mut t.envs);
    envs.retain(|&i| {
        let sub = b.data[i as usize][0] as usize;
        b.sub_flags[sub] & crate::ir::sub_flags::FRAME_ENV != 0
            || closure_caps(b, i as usize)
                .all(|(l, _)| t.bit[l.idx()].clone() & kept_env.clone() != 0)
    });
    let mut staying = Origins::default();
    for &i in &envs {
        for (l, _) in closure_caps(b, i as usize) {
            if lent[l.idx()].is_some() {
                staying |= t.bit[l.idx()].clone();
            }
        }
    }
    t.envs = envs;
    // A coercion's object stays in the frame with the local it reads.
    let mut coerces = std::mem::take(&mut t.coerces);
    coerces.retain(|&(i, l)| {
        b.closure_to_frame_fn(i as usize) || t.bit[l as usize].clone() & kept_env.clone() != 0
    });
    for &(_, l) in &coerces {
        staying |= t.bit[l as usize].clone();
    }
    t.coerces = coerces;
    t.frame = kept.without(&lent_bits) | staying;
    t.frame.clone()
}

/// Rule 8's candidates, in instruction order: each `Closure` of the root
/// that makes a closure object ([`OwnCx::closure_object`]) with at least
/// one capture, of a plain sub-body (not generic, not run once), whose
/// function does not suspend, that is the one `Closure` reading its
/// capture range, captures no name of its own (a recursive local
/// function), and captures nothing by move. Its environment may live in
/// the frame when its value never leaves the frame; one a pass already
/// moved there (`sub_flags::FRAME_ENV`) is always one. Cost: one pass.
fn env_closures(b: &Body, topo: &Topology, cx: &dyn OwnCx, out: &mut Vec<u32>) {
    out.clear();
    let mut readers = vec![0u32; b.cap_local.len()];
    let closures = || (0..b.len()).filter(|&i| b.tags[i] == Tag::Closure);
    for i in closures() {
        if let [start, len, ..] = *b.record(b.data[i][1])
            && len != 0
            && let Some(r) = readers.get_mut(start as usize)
        {
            *r += 1;
        }
    }
    let recursive = super::RecursiveBindings::new(b);
    for i in closures() {
        let sub = b.data[i][0] as usize;
        let flags = b.sub_flags.get(sub).copied().unwrap_or_default();
        let [start, len] = b.record(b.data[i][1])[..] else {
            continue;
        };
        let plain = crate::ir::sub_flags::GENERIC | crate::ir::sub_flags::ONCE;
        if flags & crate::ir::sub_flags::FRAME_ENV != 0
            || (topo.sub[i] == 0
                && sub != 0
                && len != 0
                && flags & plain == 0
                && readers[start as usize] == 1
                && recursive.self_local(i).is_none()
                && cx.closure_object(b.ty[i])
                && !cx.function_suspends(b.ty[i])
                && closure_caps(b, i).all(|(_, m)| *m != crate::ir::CaptureMode::Move))
        {
            out.push(u32_of(i));
        }
    }
}

/// The origins of every value an aggregate holds: an operand of a
/// constructor, or the value a `Store` writes into a part of a place or
/// through a reference. Cost: one pass over the operands.
fn aggregated(b: &Body, t: &Tables) -> Origins {
    let mut held = Origins::default();
    let mut ops = Vec::new();
    for i in 0..b.len() {
        let into = match b.tags[i] {
            Tag::NewStruct | Tag::CopyStruct | Tag::NewVariant | Tag::NewTuple => true,
            Tag::Store => {
                let p = b.view(b.data[i][0]);
                !p.whole() || p.local().is_none()
            }
            _ => false,
        };
        if into {
            super::operands(b, i, &mut ops);
            crate::work::frame_env_work(1 + ops.len());
            for op in &ops {
                held |= t.of(op.value);
            }
        }
    }
    held
}

/// Rule 8's coercions: each `ClosureToFn` of the root whose operand is a
/// whole read of a local that one `Store` declares and nothing else
/// writes, as (coercion, local). Its object copies the local's value; the
/// local, which keeps the value's counts, lives over every use of the
/// object, so it must not change under it. One already made in the
/// frame (`Body::closure_to_frame_fn`) is always one. Cost: two passes.
fn closure_coercions(b: &Body, topo: &Topology, out: &mut Vec<(u32, u32)>) {
    out.clear();
    let source = |i: usize| {
        let v = Ref(b.data[i][0]).as_inst()?.0 as usize;
        if b.tags[v] != Tag::Read {
            return None;
        }
        let p = b.view(b.data[v][0]);
        p.whole().then_some(p.local()?)
    };
    let mut stores = vec![0u32; b.local_ty.len()];
    for i in 0..b.len() {
        if matches!(b.tags[i], Tag::Store | Tag::Ref)
            && let Some(l) = b.local_in_place(b.data[i][0])
        {
            // A loan bound to the local owns no count of what it holds.
            let loan = b.tags[i] == Tag::Store && b.loan_value(b.data[i][1]).is_some();
            stores[l.idx()] += if loan || b.tags[i] == Tag::Ref { 2 } else { 1 };
        }
    }
    for i in 0..b.len() {
        let made = b.closure_to_frame_fn(i);
        if (made || (topo.sub[i] == 0 && b.closure_to_fn(i)))
            && let Some(l) = source(i)
            && (made || stores[l as usize] == 1)
        {
            out.push((u32_of(i), l));
        }
    }
}

/// The innermost loop of `i`'s sub-body around it, as [`Tables::round`]
/// records one: its first instruction and the loop's, or `NONE`.
fn loop_round(topo: &Topology, i: usize) -> (u32, u32) {
    let lp = topo.loop_of[i];
    if lp != NONE && topo.sub[lp as usize] == topo.sub[i] {
        (topo.first[lp as usize], lp)
    } else {
        (NONE, NONE)
    }
}

/// Rules 6 and 8 in a body with no suspension point in its root: each
/// frame cell's captures become `CaptureMode::Frame`, each frame
/// environment's sub-body gets `sub_flags::FRAME_ENV`, and `uses` gets
/// each instruction that uses a value or a local that may point into a
/// frame cell or a local a frame environment copies, as (instruction,
/// local, true, how), so its drop follows the closure's last use.
fn cell_uses(
    b: &Body,
    topo: &Topology,
    cx: &dyn OwnCx,
    undecided: bool,
    uses: &mut impl FnMut(u32, u32, bool, UseKind),
    marks: &mut impl FnMut(Mark),
) {
    if b.cap_local.is_empty() {
        return;
    }
    let mut t = Tables {
        undecided,
        ..Tables::default()
    };
    let frame = plan_cells(b, topo, cx, &mut t);
    if frame == 0 {
        return;
    }
    let mut ops = std::mem::take(&mut t.ops);
    for i in 0..b.len() {
        let (m, raw) = used_at(b, cx, &t, i, &mut ops);
        for k in (m & frame.clone()).bits() {
            uses(u32_of(i), t.cands[k], true, use_kind(&raw, k));
        }
        if b.tags[i] == Tag::Closure {
            let rec = b.record(b.data[i][1]);
            let (start, len) = (rec[0] as usize, rec[1] as usize);
            for c in start..start + len {
                if b.cap_mode[c] == crate::ir::CaptureMode::Shared
                    && t.bit[b.cap_local[c].idx()].clone() & frame.clone() != 0
                {
                    marks(Mark::Capture(c));
                }
            }
        }
    }
    for &(_, capture) in &b.inlined.shared {
        let c = capture as usize;
        if t.bit[b.cap_local[c].idx()].clone() & frame.clone() != 0 {
            marks(Mark::Capture(c));
        }
    }
    for &i in &t.envs {
        marks(Mark::Env(b.data[i as usize][0] as usize));
    }
    for &(i, _) in &t.coerces {
        marks(Mark::Coerce(i as usize));
    }
}

/// Closure `i`'s captures: each local and how it is captured.
fn closure_caps(
    b: &Body,
    i: usize,
) -> impl Iterator<Item = (&hd_base::LocalId, &crate::ir::CaptureMode)> {
    let rec = b.record(b.data[i][1]);
    let (start, len) = (rec[0] as usize, rec[1] as usize);
    b.cap_local[start..start + len]
        .iter()
        .zip(&b.cap_mode[start..start + len])
}

/// Whether `Store` `i`, after insertion, writes a whole local `l` that
/// holds no value on any path to it, so the store releases nothing: `i`
/// is `l`'s only whole store, and either no loop of its sub-body runs it
/// again, or every path from it back to the loop drops `l`. That holds
/// when a block around `i`, inside the loop's body, drops or moves all of
/// `l` after the statement holding `i` (a move leaves it empty as a drop
/// does), and each `Break` or `Continue` under that block
/// that leaves it either comes right after drops that include `l`'s or
/// is a `Break` that lands outside every loop. A `Return` ends the body,
/// whose exit set drops `l`; a `ToArm` counts as leaving.
#[must_use]
pub fn store_finds_empty(b: &Body, topo: &Topology, i: usize) -> bool {
    let whole_local = |x: usize, tag: Tag| -> Option<u32> {
        (b.tags[x] == tag)
            .then(|| b.view(b.data[x][0]))
            .filter(|p| p.whole())
            .and_then(PlaceView::local)
    };
    let Some(l) = whole_local(i, Tag::Store) else {
        return false;
    };
    if (0..b.len()).any(|x| x != i && whole_local(x, Tag::Store) == Some(l)) {
        return false;
    }
    let lp = topo.loop_of[i];
    if lp == NONE || topo.sub[lp as usize] != topo.sub[i] {
        return true;
    }
    // The block that drops `l` after the statement around `i`, inside
    // the loop's body.
    let mut chain = Vec::new();
    super::values::statement_chain(topo, u32_of(i), &mut chain);
    // A move of all of `l` empties it as its drop does.
    let empties = |x: usize| {
        whole_local(x, Tag::Drop) == Some(l)
            || (whole_local(x, Tag::Read) == Some(l) && b.data[x][1] == ReadMode::Move as u32)
    };
    let dropped_in = chain
        .iter()
        .take_while(|&&(_, _, x)| x != lp)
        .find(|&&(blk, pos, _)| {
            b.record(b.data[blk as usize][0])[pos as usize + 1..]
                .iter()
                .any(|&x| empties(x as usize))
        });
    let Some(&(h, _, _)) = dropped_in else {
        return false;
    };
    let mut chain = Vec::new();
    let mut under_h = |x: u32| {
        super::values::statement_chain(topo, x, &mut chain);
        chain.iter().any(|&(blk, _, _)| blk == h)
    };
    for j in 0..b.len() {
        let target = match b.tags[j] {
            Tag::Break | Tag::Continue => b
                .label_inst
                .get(b.data[j][0] as usize)
                .copied()
                .unwrap_or(NONE),
            Tag::ToArm => NONE,
            _ => continue,
        };
        if topo.sub[j] != topo.sub[i] || !under_h(u32_of(j)) {
            continue;
        }
        if target != NONE && target != h && under_h(target) {
            continue;
        }
        // A `Break` that lands outside every loop never comes back.
        let outer = topo
            .loop_of
            .get(target as usize)
            .copied()
            .unwrap_or_default();
        if b.tags[j] == Tag::Break
            && target != NONE
            && (outer == NONE || topo.sub[outer as usize] != topo.sub[i])
        {
            continue;
        }
        let jl = b.record(b.data[topo.blk[j] as usize][0]);
        let mut drops = jl[..topo.pos[j] as usize]
            .iter()
            .rev()
            .take_while(|&&x| b.tags[x as usize] == Tag::Drop);
        if !drops.any(|&x| whole_local(x as usize, Tag::Drop) == Some(l)) {
            return false;
        }
    }
    true
}

/// Whether instruction `i` reads, out of a local's own storage, a raw
/// address: a value the passes do not track, an integer (`Arc.block`) or
/// a `Ptr` (`Buffer.ptr`), which may then become a reference into what
/// the local owns. Such a value carries no origin of its own, so the
/// storage it was read out of is the only owner of its referent the
/// passes can name, as the local a reference to it would be had the read
/// gone through one (`[*$self .buffer .ptr]` before sroa forwards
/// `self`). A tracked value, a reference or one that owns what it points
/// to, carries its origin or its ownership itself.
fn address_read(b: &Body, cx: &dyn OwnCx, i: usize) -> bool {
    b.tags[i] == Tag::Read
        && b.view(b.data[i][0]).in_place(b)
        && b.view(b.data[i][0]).local().is_some()
        && raw_address(cx, b.ty[i])
}

/// Whether a value of `ty` is a raw address, when it is one: the passes
/// track nothing in it (no reference, count or `Drop` value).
fn raw_address(cx: &dyn OwnCx, ty: hd_types::Ty) -> bool {
    !cx.tracked(ty) && cx.holds_drop(ty) == super::Tri::No
}

/// The place word of value `v` when it is a read of all of a local
/// (`%h = Read [$xs]`), which a place rooted at `%h` goes through.
fn whole_local_read(b: &Body, v: u32) -> Option<u32> {
    let x = Ref(v).as_inst()?.0 as usize;
    let w = b.data[x][0];
    (b.tags[x] == Tag::Read && b.view(w).whole() && b.view(w).local().is_some()).then_some(w)
}

/// Rules 4 and 5 alone: `uses` gets each use of a cell local (one a local
/// `Ref` that is no frame slot's addresses) or a root local through what may
/// point into it, as (instruction, local). The move pass reads them, so
/// neither is moved, nor its cell taken, before a reference's last use.
pub(crate) fn roots(b: &Body, cx: &dyn OwnCx, mut uses: impl FnMut(u32, u32, UseKind)) {
    let t = Tables::default();
    let mut each = |i, l, _, kind| uses(i, l, kind);
    extra_cell_uses(
        b,
        cx,
        &t,
        |i| {
            let w = b.data[i][1];
            w & crate::ir::ref_word::LOCAL != 0 && w & crate::ir::ref_word::FRAME == 0
        },
        &mut each,
    );
    root_uses(b, cx, false, &mut each);
}

/// Rule 5, roots (`ref.box.root`): a counted local, captured or not,
/// whose value a place dereferences (`[*$p .items]`, a `*T`) or takes an
/// element of (`[$xs [%i]]`, a list or a map), or whose value or in-place
/// part a coercion or a call lends (`[$h .p]`), is the root of
/// what a reference or a borrowed read through it points into, which
/// holds no count of that object. Each use of such a value is a use of
/// the root, so its drop, or a move of it, follows the reference's last
/// use, in a suspending body's frame too.
fn root_uses(
    b: &Body,
    cx: &dyn OwnCx,
    undecided: bool,
    uses: &mut impl FnMut(u32, u32, bool, UseKind),
) {
    let read_roots = b.read_roots();
    let mut locals = Vec::new();
    let mut lent_reads: Vec<u32> = Vec::new();
    let mut lent = Vec::new();
    for c in 0..b.len() {
        super::lent_values(b, cx, c, &mut lent);
        lent_reads.extend_from_slice(&lent);
        // A call whose result is an address into its argument's memory
        // (`string_bytes(text)`) lends that argument as a raw view: what
        // the address reaches lives in the value read, so each raw use of
        // the address is a use of its local (rule 7), and the local's drop
        // follows the last write through it, as Go's `runtime.KeepAlive`
        // asks by hand.
        if b.tags[c] == Tag::Call
            && let Some(callee) = b.callee(c)
            && let CallMemory::Derive(k) = cx.call_memory(&callee)
            && let Some(&v) = b.call_args(c).get(usize::from(k))
            && Ref(v).as_inst().is_some()
        {
            lent_reads.push(v);
        }
    }
    lent_reads.sort_stable();
    lent_reads.dedup();
    // A local that owns what an address read out of it points to (an
    // `Arc` whose `block` field becomes a `Ptr`) roots that address too.
    let mut probe = Tables::default();
    addresses(b, cx, &mut probe);
    for i in 0..b.len() {
        if !matches!(b.tags[i], Tag::Ref | Tag::Read) {
            continue;
        }
        if probe.addr[i]
            && address_read(b, cx, i)
            && let Some(l) = b.local_in_place(b.data[i][0])
            && (cx.counted(b.local_ty[l.idx()])
                || cx.holds_drop(b.local_ty[l.idx()]) != super::Tri::No)
        {
            locals.push(l.raw());
        }
        let p = b.view(b.data[i][0]);
        // A read of a counted local, or of a counted part it holds in
        // place, that a coercion or a call lends as a local reference
        // roots the reference there too.
        let lent = b.tags[i] == Tag::Read
            && (lent_reads.binary_search(&u32_of(i)).is_ok() || super::lending_read(b, cx, i));
        if let Some(l) = b.root_local(&read_roots, b.data[i][0])
            && (lent || p.derefs(b) > 0)
            && cx.counted(b.local_ty[l as usize])
        {
            locals.push(l);
        }
    }
    locals.sort_stable();
    locals.dedup();
    let mut extra = Tables {
        roots: true,
        whole: true,
        read_roots,
        undecided,
        ..probe
    };
    let targets: Vec<_> = locals
        .iter()
        .map(|&l| (l, l | crate::ir::place::BARE_LOCAL))
        .collect();
    origin_uses(b, cx, &mut extra, &targets, &[], |i, k, kind| {
        uses(i, locals[k], false, kind);
    });
}

/// What a coercion `i` that lends a counted reference as a local one
/// (`ref.convert.lend`) points into: where the counted reference it reads
/// lies, as a `Ref` through it would (`[*$p]`), so the local holding the
/// counted reference lives until the local one's last use.
/// Indexes the checker's call-loan rows (`Body::loan_slots`) for
/// [`lends_result`]: one sort of the rows, which copies and splices leave
/// in no order. A row names its argument by position, so a pass that
/// substitutes an argument's value leaves it true (invariant 16).
fn index_loans(b: &Body, t: &mut Tables) {
    t.loans.clear();
    t.loans
        .extend(b.loan_slots.iter().map(|r| (r.call, r.arg, r.origin)));
    t.loans.sort_stable();
    t.loans.dedup();
}

/// Whether argument `k` of call `i` lends its own reference to the
/// call's result: `Some` when the checker gave the result rows, and then
/// whether a row of argument `k` has the origin of one of the result's.
/// A call made after checking has none. A binary search for the call's
/// rows, then a merge of two sorted runs.
fn lends_result(t: &Tables, i: usize, k: u32) -> Option<bool> {
    let call = u32_of(i);
    let lo = t.loans.partition_point(|r| r.0 < call);
    let rows = &t.loans[lo..lo + t.loans[lo..].partition_point(|r| r.0 == call)];
    let run = |x: u32| {
        let lo = rows.partition_point(|r| r.1 < x);
        let hi = lo + rows[lo..].partition_point(|r| r.1 == x);
        rows[lo..hi].iter().map(|r| r.2).filter(|&o| o != NONE)
    };
    let result = rows.partition_point(|r| r.1 < LoanSlot::RESULT);
    if result == rows.len() {
        return None;
    }
    let (mut a, mut c) = (run(k).peekable(), run(LoanSlot::RESULT).peekable());
    while let (Some(&x), Some(&y)) = (a.peek(), c.peek()) {
        match x.cmp(&y) {
            std::cmp::Ordering::Less => _ = a.next(),
            std::cmp::Ordering::Greater => _ = c.next(),
            std::cmp::Ordering::Equal => return Some(true),
        }
    }
    Some(false)
}

/// A call result points where an argument `&place` does only when the
/// checker's call-loan rows give the two one origin (`ref.dep.call`).
/// Otherwise the result reaches at most what the place holds
/// (`ref.generic.body`, `fn.type.lifetime.result.param`): those origins,
/// for such an argument of call `i`, and `None` for any other operand.
fn unlent_arg(b: &Body, t: &Tables, i: usize, op: &super::Operand) -> Option<Origins> {
    let v = op.value;
    (matches!(b.tags[i], Tag::Call | Tag::CallValue)
        && Ref(v).as_inst().is_some()
        && b.tags[v as usize] == Tag::Ref
        && matches!(op.role, Role::Arg(k) if lends_result(t, i, k) == Some(false)))
    .then(|| t.place(b, b.data[v as usize][0]).unwrap_or_default().1)
}

fn lent_from(b: &Body, cx: &dyn OwnCx, t: &Tables, i: usize) -> Origins {
    let mut lent = Vec::new();
    super::lent_values(b, cx, i, &mut lent);
    lent.iter()
        .filter(|&&v| b.tags[v as usize] == Tag::Read)
        .fold(Origins::default(), |m, &v| {
            m | t
                .place(b, b.data[v as usize][0])
                .map_or_else(Origins::default, |(lies, _)| lies)
        })
}

/// Frame-slot promotion is bounded, but cell liveness is required for
/// every uncounted reference. Track all remaining owners together.
fn extra_cell_uses(
    b: &Body,
    cx: &dyn OwnCx,
    t: &Tables,
    eligible: impl Fn(usize) -> bool,
    uses: &mut impl FnMut(u32, u32, bool, UseKind),
) {
    let mut locals = Vec::new();
    for (i, &tag) in b.tags.iter().enumerate() {
        if tag == Tag::Ref
            && eligible(i)
            && let Some(l) = b.local_in_place(b.data[i][0])
            && t.bit.get(l.idx()).is_none_or(|m| m == 0)
            // A counted Ref retains the cell itself. Only a local view
            // needs the local's count to outlive its uses (ref.count.local).
            && b.data[i][1] & crate::ir::ref_word::LOCAL != 0
        {
            locals.push(l.raw());
        }
    }
    locals.sort_stable();
    locals.dedup();
    let targets: Vec<_> = locals
        .iter()
        .map(|&l| (l, l | crate::ir::place::BARE_LOCAL))
        .collect();
    origin_uses(
        b,
        cx,
        &mut Tables {
            whole: true,
            undecided: t.undecided,
            ..Tables::default()
        },
        &targets,
        &[],
        |i, k, kind| uses(i, locals[k], false, kind),
    );
}

/// Uses through references into up to 64 projected places. Reuse the
/// frame-origin fixed point, but seed each field separately and leave
/// frame planning and reference flags alone. The returned bits escaped
/// the body's tracked locals and cannot be moved based on local liveness.
/// Rule 7 for a value no local holds: each value whose own memory a call
/// views as an address (`string_bytes(new_string(n))`, or a field of a
/// temporary, `string_bytes(named().text)`), and each use of what may
/// point into it, as (value, instruction). A raw write through the
/// address after the value's last use of its own is such a use, so the
/// value's drop follows it, as a local's does. 64 values per run.
pub(crate) fn viewed_values(b: &Body, cx: &dyn OwnCx, mut uses: impl FnMut(u32, u32)) {
    let mut viewed = Vec::new();
    for c in 0..b.len() {
        if b.tags[c] != Tag::Call {
            continue;
        }
        let Some(callee) = b.callee(c) else {
            continue;
        };
        let CallMemory::Derive(k) = cx.call_memory(&callee) else {
            continue;
        };
        let Some(x) = b
            .call_args(c)
            .get(usize::from(k))
            .and_then(|&v| Ref(v).as_inst())
        else {
            continue;
        };
        let x = x.0 as usize;
        // The argument itself, or the value whose in-place part it reads.
        let root = if matches!(b.tags[x], Tag::Read | Tag::Ref) {
            let view = b.view(b.data[x][0]);
            match view.root {
                Root::Value(v) if view.in_place(b) => Some(v),
                _ => None,
            }
        } else {
            Some(u32_of(x))
        };
        viewed.extend(root.filter(|&v| (v as usize) < b.len()));
    }
    viewed.sort_stable();
    viewed.dedup();
    for chunk in viewed.chunks(64) {
        let mut t = Tables {
            whole: true,
            ..Tables::default()
        };
        origin_uses(b, cx, &mut t, &[], chunk, |i, k, _| uses(chunk[k], i));
    }
}

pub(crate) fn part_uses(
    b: &Body,
    cx: &dyn OwnCx,
    t: &mut Tables,
    targets: &[(u32, u32)],
    mut uses: impl FnMut(u32, usize, UseKind),
) -> u64 {
    debug_assert!(targets.len() <= 64);
    t.undecided = false;
    origin_uses(b, cx, t, targets, &[], &mut uses);
    t.out.first_word()
}

/// The uses of what may point into each of `targets`, (local, place
/// word), then into each of `values`, by bit in that order: `uses` gets
/// (instruction, bit, kind). A value target is a root value whose own
/// parts are read in place, so what lives on it starts from the value.
fn origin_uses(
    b: &Body,
    cx: &dyn OwnCx,
    t: &mut Tables,
    targets: &[(u32, u32)],
    values: &[u32],
    mut uses: impl FnMut(u32, usize, UseKind),
) {
    t.out = Origins::default();
    if targets.is_empty() && values.is_empty() {
        return;
    }
    let (n, locals) = (b.len(), b.local_ty.len());
    fill(&mut t.bit, locals, Origins::default());
    t.cands.clear();
    t.targets.clear();
    t.targets.extend_from_slice(targets);
    t.out = Origins::default();
    t.frame = Origins::default();
    for (k, &(local, _)) in targets.iter().enumerate() {
        t.bit[local as usize] |= Origins::bit(k);
        t.cands.push(local);
    }
    fill(&mut t.val, n, Origins::default());
    fill(&mut t.held, locals, Origins::default());
    fill(&mut t.dep, n, Origins::default());
    fill(&mut t.ldep, locals, Origins::default());
    // A value target has no local, so no slot holds it: its bit's
    // candidate is `NONE`, which `stored`, `hold` and `holdings` skip.
    for (j, &v) in values.iter().enumerate() {
        t.cands.push(NONE);
        t.grow_fact(
            Column::Dependency,
            v as usize,
            Origins::bit(targets.len() + j),
        );
    }
    // Root selection has already computed addresses on this body.
    if !t.roots {
        addresses(b, cx, t);
    }
    index_loans(b, t);
    let mut ops = std::mem::take(&mut t.ops);
    note_inert(b, cx, t);
    t.work = Some(std::cell::RefCell::new(Worklist::new(n, locals)));
    loop {
        let next = t.work.as_mut().and_then(|work| work.get_mut().next());
        let Some(i) = next else {
            break;
        };
        step(b, cx, t, &mut ops, i);
    }
    t.work = None;
    escape_exits(b, t);
    for i in 0..n {
        if b.tags[i] == Tag::Drop {
            continue;
        }
        let (origins, raw) = used_at(b, cx, t, i, &mut ops);
        for k in origins.bits() {
            uses(u32_of(i), k, use_kind(&raw, k));
        }
    }
    t.ops = ops;
}

/// The candidates instruction `i` uses through what may point into them
/// (what the local it reads, writes or lends holds or lives on, and what
/// its operands point into or live on), and those of them it reaches
/// through raw addresses alone (rule 7). What a local holds or a value
/// points into (`Held`, `Value`) is a reference's, a loan. What one
/// lives on (`LocalDependency`, `Dependency`) is a loan's only when it
/// may hold a reference: one of a type that tracks nothing
/// ([`raw_address`]) carries an address's.
fn used_at(
    b: &Body,
    cx: &dyn OwnCx,
    t: &Tables,
    i: usize,
    ops: &mut Vec<super::Operand>,
) -> (Origins, Origins) {
    let (mut access, mut raw) = (Origins::default(), Origins::default());
    if matches!(b.tags[i], Tag::Read | Tag::Store | Tag::Ref)
        && let Some(l) = b.view(b.data[i][0]).local()
    {
        access |= t.fact(Column::Held, l as usize);
        let lives = t.fact(Column::LocalDependency, l as usize);
        // Read the fact even when empty so the worklist sees the dependency.
        // Only a nonempty set needs a type query to choose its destination.
        if !lives.is_empty() {
            if raw_address(cx, b.local_ty[l as usize]) {
                raw |= lives;
            } else {
                access |= lives;
            }
        }
    }
    operands(b, i, ops);
    for op in ops.iter() {
        access |= t.of(op.value);
        let lives = t.fact(Column::Dependency, op.value as usize);
        if lives.is_empty() {
            continue;
        }
        if Ref(op.value).as_inst().is_some()
            && (op.value as usize) < b.len()
            && !matches!(b.tags[op.value as usize], Tag::Ref | Tag::Coerce)
            && raw_address(cx, b.ty[op.value as usize])
        {
            raw |= lives;
        } else {
            access |= lives;
        }
    }
    if raw.is_empty() {
        return (access, raw);
    }
    let only = raw.without(&access);
    (access | raw, only)
}

/// How a use reaches candidate `k`, given the candidates `raw` it reaches
/// through raw addresses alone ([`used_at`]).
fn use_kind(raw: &Origins, k: usize) -> UseKind {
    if raw.contains(k) {
        UseKind::DropOnly
    } else {
        UseKind::Access
    }
}

/// Returned values outlive the ordinary instruction sequence, in both
/// frame planning and projected-place liveness.
fn escape_exits(b: &Body, t: &mut Tables) {
    for &r in &b.sub_root {
        t.out |= t.val.get(r as usize).cloned().unwrap_or_default();
    }
}

/// Sets [`Tables::inert`] for the numbered candidates: a store through a
/// pointer that may point into one of them writes a slot that holds a
/// value of the stored type, and no part of such a candidate's type can
/// hold a reference or an address. This is the declared-type filter of
/// points-to sets (Lhotak and Hendren, Spark, CC 2003): without it, every
/// candidate a list's elements point into would hold every other
/// element's origins, a clique of candidates squared.
///
/// Cost: one type query per candidate.
fn note_inert(b: &Body, cx: &dyn OwnCx, t: &mut Tables) {
    let mut inert = Vec::new();
    for (k, &l) in t.cands.iter().enumerate() {
        let l = l as usize;
        if l < b.local_ty.len()
            && !holds(cx, b.local_ty[l])
            && t.laddr.get(l).is_none_or(Vec::is_empty)
        {
            inert.push(k);
        }
    }
    t.inert = Origins::of_bits(&inert);
}

/// Adds `m` to `set`: whether it grew. A fact that already holds `m`,
/// the common case once a fixed point nears, is tested without building
/// a set.
fn grow(set: &mut Origins, m: Origins) -> bool {
    if m.is_subset(set) {
        return false;
    }
    *set = set.clone() | m;
    true
}

/// Marks in `t.addr` each value that may become an address, and in
/// `t.laddr` each local: a field of a value built that may hold a
/// reference (`Ptr { address: .. }`, where an integer gains a referent),
/// each raw address an access goes through ([`raw_access`]: a
/// `[ptr %p]` place, `load_u32`'s address, the pointer `Ptr.as_ref` makes
/// a reference from), the raw address value a part read out of one is
/// part of (`[%p .address]`), and, backward, an operand of a `Prim` or a
/// call that is one (`address_of(&x) + 8`), the tail of a block and the blocks of a
/// branch that is one, the value a `Break` gives one, and the value
/// stored where a read of one may find it: a store whose place overlaps
/// such a read's (one's steps a prefix of the other's). A read of `[$x .buffer .ptr]` reaches back to a
/// store of all of `$x` or of `.buffer`, never to one of `.len`, so a
/// list's length stays an integer that points nowhere. [`step`] carries
/// origins through these values only: other integers point nowhere.
///
/// Cost: one backward pass over the body, and one more each time a local
/// gains an addressed place. A store compares its steps with its local's
/// addressed places, whose number the local's type bounds (each distinct
/// field path), not the body.
fn addresses(b: &Body, cx: &dyn OwnCx, t: &mut Tables) {
    crate::ir::flow::charge(b.len());
    fill(&mut t.addr, b.len(), false);
    fill(&mut t.viewed, b.len(), false);
    t.laddr.truncate(b.local_ty.len());
    t.laddr.iter_mut().for_each(Vec::clear);
    t.laddr.resize_with(b.local_ty.len(), Vec::new);
    let path = &mut t.address_path;
    let steps = |a: u32, path: &mut Vec<u32>| {
        path.clear();
        let v = b.view(a);
        v.push_steps(b, path);
        v.local()
    };
    let (ops, found) = (&mut t.address_values, &mut t.ops);
    let mut value_operands = |i: usize, ops: &mut Vec<u32>| {
        operands(b, i, found);
        ops.extend(found.iter().map(|o| o.value));
    };
    let parts = &mut t.address_parts;
    parts.clear();
    let mut again = true;
    let mut edges = std::mem::take(&mut t.edges);
    while std::mem::take(&mut again) {
        edges.clear();
        for i in (0..b.len()).rev() {
            let ([a, w], tag) = (b.data[i], b.tags[i]);
            ops.clear();
            raw_access(b, cx, i, ops);
            // The values `i`'s address is made from, past its accesses.
            let made_from = ops.len();
            match tag {
                Tag::Break
                    if b.label_inst
                        .get(a as usize)
                        .is_some_and(|&x| t.addr.get(x as usize) == Some(&true)) =>
                {
                    ops.push(w);
                }
                Tag::Store
                    if steps(a, path).is_some_and(|l| {
                        records(&t.laddr[l as usize]).any(|r| {
                            let k = r.len().min(path.len());
                            r[..k] == path[..k] && !owned_within(b, cx, l, r, k, parts)
                        })
                    }) =>
                {
                    ops.push(w);
                }
                // A tracked value read whole (a `List` copied around a
                // spill) carries its parts' origins itself (`step`), and a
                // read through a reference (`[*$r .buffer .ptr]`) lives on
                // what the reference points into, so only a raw address
                // read out of a local's own storage names a place in it.
                Tag::Read if t.addr[i] => {
                    if raw_address(cx, b.ty[i])
                        && b.view(a).in_place(b)
                        && let Some(l) = steps(a, path)
                    {
                        let held = &mut t.laddr[l as usize];
                        if !records(held).any(|r| r == path.as_slice()) {
                            held.push(u32_of(path.len()));
                            held.extend_from_slice(path);
                            again = true;
                        }
                    }
                    // A part of a raw address value (`[%p .address]` of a
                    // `Ptr`) is that value's address.
                    if let Root::Value(v) = b.view(a).root
                        && (v as usize) < b.len()
                        && raw_address(cx, b.ty[v as usize])
                    {
                        ops.push(v);
                    }
                }
                Tag::NewStruct if holds(cx, b.ty[i]) => value_operands(i, ops),
                // A compiler-supplied call whose result derives its address
                // from one argument (`Ptr.offset`'s pointer, never its
                // count) or is a fresh allocation names only that one.
                Tag::Call
                    if t.addr[i]
                        && let Some(c) = Callee::from_words(b.record(a))
                        && let memory @ (CallMemory::Derive(_) | CallMemory::Allocate) =
                            cx.call_memory(&c) =>
                {
                    if let CallMemory::Derive(k) = memory
                        && let Some(&v) = b.call_args(i).get(usize::from(k))
                    {
                        ops.push(v);
                        if let Some(x) = Ref(v).as_inst()
                            && let Some(seen) = t.viewed.get_mut(x.0 as usize)
                        {
                            *seen = true;
                        }
                    }
                }
                Tag::Prim | Tag::Block | Tag::Call | Tag::CallValue | Tag::Intrinsic
                    if t.addr[i] =>
                {
                    value_operands(i, ops);
                }
                _ if !t.addr[i] => {}
                // A branch's value is its blocks'.
                _ => slots(b, i, |_, x, word| {
                    if word == Word::Block {
                        ops.push(x);
                    }
                }),
            }
            // A break's value is its label's.
            let to = match tag {
                Tag::Break => b.label_inst.get(a as usize).copied().unwrap_or(NONE),
                _ => u32_of(i),
            };
            for (k, &v) in ops.iter().enumerate() {
                if Ref(v).as_inst().is_some()
                    && (v as usize) < b.len()
                    && !numeric(b.ty[v as usize])
                {
                    t.addr[v as usize] = true;
                    if k >= made_from && to != NONE {
                        edges.push((to, v));
                    }
                }
            }
        }
    }
    t.edges = edges;
    owners(b, cx, t);
}

/// [`Tables::owner`] of a value made from the addresses of more than one
/// local, `if c: xs.buffer.ptr else: ys.buffer.ptr`, or from one no
/// local is known to own: no one local owns what it addresses.
const MANY_OWNERS: u32 = NONE - 1;

/// [`Tables::owner`], a must-analysis: the local whose own storage owns
/// the memory each address value reaches, where that is certain.
///
/// A seed is a raw address read out of a field path of a local whose type
/// owns a drop (`[$xs .buffer .ptr]` of a `List`): the local owns that
/// memory. A plain index or count (`usize`) and a copy of a raw pointer
/// held in a local of its own (`[$p]` of a `Ptr`) own nothing, so they are
/// no seeds. A value made along [`addresses`]' edges owns what all of its
/// sources own: their meet, where a source that is no seed and made from
/// nothing is unknown ([`MANY_OWNERS`]). A wrong owner would hold a store
/// in the wrong local, so every doubt gives none.
/// Cost: O(instructions + edges): the edges are bucketed by source once,
/// and each value's owner falls at most twice (unset, a local,
/// `MANY_OWNERS`), each fall following its edges once.
fn owners(b: &Body, cx: &dyn OwnCx, t: &mut Tables) {
    let n = b.len();
    fill(&mut t.owner, n, NONE);
    // Only sources with outgoing edges can seed an owner.
    if t.edges.is_empty() {
        return;
    }
    // Counting sort of the edges by source: `edge_start[k]` ends as the
    // first of `k`'s targets in `edge_to`, and `edge_start[k + 1]` as one
    // past its last.
    fill(&mut t.edge_start, n + 1, 0);
    for &(_, from) in &t.edges {
        t.edge_start[from as usize] += 1;
    }
    for k in 1..=n {
        t.edge_start[k] += t.edge_start[k - 1];
    }
    fill(&mut t.edge_to, t.edges.len(), NONE);
    // Whether a value is made from another: no such value is a leaf.
    fill(&mut t.made, n, false);
    for &(to, from) in &t.edges {
        t.edge_start[from as usize] -= 1;
        t.edge_to[t.edge_start[from as usize] as usize] = to;
        t.made[to as usize] = true;
    }
    let queue = &mut t.address_values;
    queue.clear();
    for i in 0..n {
        let (lo, hi) = (t.edge_start[i], t.edge_start[i + 1]);
        if lo == hi || t.made[i] {
            continue;
        }
        // A leaf source: a seed, or unknown.
        let a = b.data[i][0];
        let view = b.view(a);
        t.owner[i] = match view.local() {
            Some(l)
                if b.tags[i] == Tag::Read
                    && t.addr[i]
                    && raw_address(cx, b.ty[i])
                    && b.ty[i] != hd_types::Ty::prim(hd_types::Prim::Usize)
                    && view.in_place(b)
                    && !view.whole()
                    && cx.holds_drop(b.local_ty[l as usize]) == super::Tri::Yes =>
            {
                l
            }
            _ => MANY_OWNERS,
        };
        queue.push(u32_of(i));
    }
    while let Some(v) = queue.pop() {
        let (lo, hi) = (t.edge_start[v as usize], t.edge_start[v as usize + 1]);
        let from = t.owner[v as usize];
        for k in lo..hi {
            let to = t.edge_to[k as usize] as usize;
            let met = match t.owner[to] {
                NONE => from,
                l if l == from => continue,
                _ => MANY_OWNERS,
            };
            if t.owner[to] != met {
                t.owner[to] = met;
                queue.push(u32_of(to));
            }
        }
    }
}

/// Whether `ty` is a scalar other than `usize`, which holds no address:
/// an address is a `usize` (`Ptr.address`, `load_u32`'s), so a value of
/// another scalar type an address is computed from (a number's digit
/// count in `${total}`, an `i32` field) is a count or a value, never one.
fn numeric(ty: hd_types::Ty) -> bool {
    use hd_types::Prim;
    Prim::ALL
        .iter()
        .any(|&p| !matches!(p, Prim::Usize | Prim::String) && hd_types::Ty::prim(p) == ty)
}

/// Pushes onto `ops` each raw address instruction `i` accesses memory
/// through: the pointer of a place `[ptr %p]` a `Read`, `Store`, `Ref` or
/// `Drop` reads, writes, lends or drops (`Ptr.read` and
/// `Ptr.write` once checking lowers them), and each argument of a call
/// the intrinsic table marks ([`OwnCx::raw_addresses`]: `load_u32`,
/// `copy`'s two, `fill`, the atomics, `Ptr.as_ref`). Every raw memory
/// access reaches the passes in one of these two forms, so each such
/// address is an address ([`addresses`]) and the access is a use of what
/// owns its memory.
fn raw_access(b: &Body, cx: &dyn OwnCx, i: usize, ops: &mut Vec<u32>) {
    let a = b.data[i][0];
    let tag = b.tags[i];
    if matches!(tag, Tag::Read | Tag::Store | Tag::Ref | Tag::Drop)
        && let Root::Ptr(p) = b.view(a).root
    {
        ops.push(p);
    }
    let Some(callee) = (tag == Tag::Call).then(|| b.callee(i)).flatten() else {
        return;
    };
    let mut mask = cx.raw_addresses(&callee);
    let args = b.call_args(i);
    while mask != 0 {
        let k = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        if let Some(&v) = args.get(k) {
            ops.push(v);
        }
    }
}

/// The step-code records of a local's addressed places ([`addresses`]).
fn records(held: &[u32]) -> impl Iterator<Item = &[u32]> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let n = *held.get(at)? as usize;
        let r = held.get(at + 1..at + 1 + n)?;
        at += 1 + n;
        Some(r)
    })
}

/// Whether the value a store writes at the first `depth` steps of local
/// `l`'s addressed place `r` owns the memory `r` addresses: a part of
/// it on the way to `r`, it included, has a `Drop` of its own (the
/// `List` of `[$xs .buffer .ptr]` or `[$r .rules .len]`). Such a value
/// brought its memory with it, which no other value owns (a `Buffer`'s
/// room has one owner, `module.rt.buffer.not-copyable`), so the address
/// is not made from the values the stored one was made from: a call's
/// result made from `&current` points into no `current`. A walk that
/// cannot see a part's type gives no.
fn owned_within(
    b: &Body,
    cx: &dyn OwnCx,
    l: u32,
    r: &[u32],
    depth: usize,
    parts: &mut Vec<hd_types::Ty>,
) -> bool {
    let mut ty = b.local_ty[l as usize];
    let mut variant = None;
    for (at, &code) in r.iter().enumerate() {
        if variant.is_none() && at >= depth && cx.own_drop(ty) == super::Tri::Yes {
            return true;
        }
        if code == DEREF {
            return false;
        }
        if code & VARIANT != 0 {
            variant = Some(code & !VARIANT);
            continue;
        }
        if !cx.parts(ty, variant, parts) {
            return false;
        }
        let Some(&next) = parts.get(code as usize) else {
            return false;
        };
        (ty, variant) = (next, None);
    }
    false
}

/// One instruction's constraints: whether any set grew. A read through a
/// reference may become a borrow, which lives on the place it reads, so
/// its value's uses and a local it is stored into keep the place's
/// locals alive (`dep`).
fn step(b: &Body, cx: &dyn OwnCx, t: &mut Tables, ops: &mut Vec<super::Operand>, i: usize) -> bool {
    if t.roots
        && (cx.counted_refs_only(b.ty[i])
            || matches!(b.tags[i], Tag::Call | Tag::CallValue)
                && cx.counted(b.ty[i])
                && !holds(cx, b.ty[i]))
    {
        return false;
    }
    let [a, w] = b.data[i];
    let dep = |t: &Tables, v: u32| match Ref(v).as_inst() {
        Some(_) => t.fact(Column::Dependency, v as usize) | t.of(v),
        None => Origins::default(),
    };
    let p = b.view(a);
    let d = match b.tags[i] {
        _ if t.loans_only && raw_address(cx, b.ty[i]) && !holds(cx, b.ty[i]) => Origins::default(),
        // A read that copies or moves its value: the value carries its
        // own counts and lives on nothing it was read from, as a string or
        // a `*T` read out of a list's element (a counted reference is never
        // made from a local one, [`owns_referents`]). A local reference it
        // holds points where the place's did, which its value's origins
        // say (`Column::Value`), not into the place: `best = seen[0]` of a
        // `List[&User]` borrows no `seen`, as in Rust. Until the elision
        // decides it (`undecided`), a `copy` may still borrow
        // ([`super::derive`]), so it lives on its root.
        Tag::Read
            if (w == ReadMode::Move as u32 || w == ReadMode::Copy as u32 && !t.undecided)
                && !t.cells
                && !t.addr[i] =>
        {
            Origins::default()
        }
        Tag::Read | Tag::Ref => {
            let root = match p.root {
                Root::Local(l) => t.fact(Column::LocalDependency, l as usize),
                Root::Value(v) => dep(t, v),
                _ => Origins::default(),
            };
            // An address read out of a local's own storage
            // (`Ptr { address: self.block + VALUE }`, or
            // `self.buffer.ptr.offset(i).as_ref()`, once sroa forwards
            // `self` to the local) lives on that storage, as one read
            // through a reference to it does: the local owns what the
            // address points to.
            // So does a read of a local's value whose memory a call views
            // as an address (`string_bytes(text)`): the address points
            // into what the local holds.
            let through = p.steps(b).any(|s| s == Proj::Deref)
                || (b.tags[i] == Tag::Read
                    && t.addr[i]
                    && (address_read(b, cx, i)
                        || t.viewed.get(i) == Some(&true) && p.in_place(b) && p.local().is_some()));
            root | if through {
                t.place(b, a)
                    .map_or_else(Origins::default, |(lies, _)| lies)
            } else {
                Origins::default()
            }
        }
        Tag::Coerce => dep(t, a) | lent_from(b, cx, t, i),
        // A value that may hold a reference, a `Ptr` too, made from
        // others lives on what they live on: `Ptr.as_ref` of an address
        // read out of a borrowed buffer points into its owner. So does
        // arithmetic on an address (`Ptr { address: self.block + VALUE }`).
        Tag::Store | Tag::Break => Origins::default(),
        _ if owns_referents(b, cx, t, i) => Origins::default(),
        _ if holds(cx, b.ty[i]) || t.addr[i] => {
            operands(b, i, ops);
            let mut m = ops.iter().fold(Origins::default(), |m, op| {
                m | unlent_arg(b, t, i, op).unwrap_or_else(|| dep(t, op.value))
            }) | lent_from(b, cx, t, i);
            slots(b, i, |_, x, word| {
                if word == Word::Block {
                    m |= dep(t, x);
                }
            });
            m
        }
        _ => Origins::default(),
    };
    let mut changed = t.grow_fact(Column::Dependency, i, d);
    if b.tags[i] == Tag::Break
        && let Some(&x) = b.label_inst.get(a as usize)
        && x != NONE
        && (x as usize) < t.dep.len()
    {
        let m = dep(t, w);
        changed |= t.grow_fact(Column::Dependency, x as usize, m);
    }
    // What a local holds never keeps the local itself alive (a `Buffer`
    // storing `Ptr { address: room(self.capacity, ..) }` into itself): an
    // address into its storage or memory read back out of it is an
    // address read (`through` above), and a move of it takes that memory
    // along. With its own bit, every access of the local, a store that
    // ends its old value too, would use it, and a move before such a
    // store (sroa's spill around a call) could never be its last use.
    if let (Tag::Store, Root::Local(l)) = (b.tags[i], p.root)
        && p.in_place(b)
    {
        let own = t.bit.get(l as usize).cloned().unwrap_or_default();
        let m = dep(t, w).without(&own);
        changed |= t.grow_fact(Column::LocalDependency, l as usize, m);
    }
    changed | step_val(b, cx, t, ops, i)
}

/// Whether a value of `ty` may carry origins: a reference, or a
/// suspension, whose type does not show the references it holds.
fn holds(cx: &dyn OwnCx, ty: hd_types::Ty) -> bool {
    cx.holds_ref(ty) || cx.holds_suspension(ty)
}

/// Whether call `i` keeps its argument `k` in its result alone: a
/// compiler-supplied address derivation (`Ptr.offset`, `string_bytes`,
/// `Ptr.as_ref`, `Ptr.as_mut`) whose result's origins take the argument's
/// ([`step_val`]), so that a use of the result that lets it escape lets
/// the argument escape. LLVM's `CaptureTracking` follows such a call's
/// result in place of counting the call as a capture
/// (`isIntrinsicReturningPointerAliasingArgumentWithoutCapturing`).
fn derives_result(b: &Body, cx: &dyn OwnCx, t: &Tables, i: usize, k: u32) -> bool {
    let Some(c) = (b.tags[i] == Tag::Call).then(|| b.callee(i)).flatten() else {
        return false;
    };
    let derived = u8::try_from(k).is_ok_and(|k| cx.call_memory(&c) == CallMemory::Derive(k))
        || cx.plain_result(&c) && cx.raw_addresses(&c) == 1u32.checked_shl(k).unwrap_or(0);
    derived && holds(cx, b.ty[i]) && !owns_referents(b, cx, t, i)
}

/// Whether call `i`'s result keeps its own count of everything it points
/// to: all its references are counted (`*T`), and a counted reference is
/// made only from a counted one, never from the local references the call
/// is lent. So it points into no local storage its arguments reach, as
/// rule 5's roots already read it: a `take_stdout(&mut child)` pipe read
/// after `child` moves into `wait!` (#2613). So does a function value a
/// call returns: it never captures a local reference
/// (`ref.local.escape.fn-capture`), and a closure whose environment lives
/// in this frame (rule 8) never leaves it, so no call returns one. A
/// function value made from `&holder` thus leaves `holder` free to move
/// into its own call. Frame cells aside, where what a call may keep
/// escapes through `keeps_arg` and the origins stay.
fn owns_referents(b: &Body, cx: &dyn OwnCx, t: &Tables, i: usize) -> bool {
    !t.cells
        && matches!(b.tags[i], Tag::Call | Tag::CallValue)
        && (cx.counted_refs_only(b.ty[i]) || cx.function_value(b.ty[i]))
}

/// [`step`]'s origins: what a value or a local may point into.
fn step_val(
    b: &Body,
    cx: &dyn OwnCx,
    t: &mut Tables,
    ops: &mut Vec<super::Operand>,
    i: usize,
) -> bool {
    let [a, w] = b.data[i];
    let tag = b.tags[i];
    match tag {
        Tag::Ref => {
            // A frame cell's reference to an element takes what is there.
            let m = t.place(b, a).map_or_else(Origins::default, |(lies, held)| {
                lies | if t.cells { held } else { Origins::default() }
            });
            return t.grow_fact(Column::Value, i, m);
        }
        Tag::Coerce if super::lending_coercion(b, cx, i) || (t.cells && b.closure_to_fn(i)) => {
            // A closure's object points into the local whose value it
            // copies (rule 8): only a coercion's source has a bit.
            let mut m = lent_from(b, cx, t, i) | t.of(a);
            if let Some(&l) = t.coerce_src.get(i).filter(|&&l| t.cells && l != NONE) {
                m |= t.bit[l as usize].clone();
            }
            return t.grow_fact(Column::Value, i, m);
        }
        Tag::Read if holds(cx, b.ty[i]) => {
            let (lies, held) = t.place(b, a).unwrap_or_default();
            let m = if super::lending_read(b, cx, i) {
                lies | held
            } else {
                held
            };
            return t.grow_fact(Column::Value, i, m);
        }
        Tag::Store if t.of(w) != 0 => {
            let m = t.of(w);
            let (direct, holders) = t.slot_holders(b, a);
            // Only a candidate whose value may hold a reference can hold
            // what is stored ([`Tables::inert`]). When none of them can,
            // the slot is elsewhere, and the store keeps its old holders.
            let typed = holders.without(&t.inert);
            let holders = if direct.is_some() || !typed.is_empty() {
                typed
            } else {
                holders
            };
            return t.stored((direct, holders), m);
        }
        Tag::Store => return false,
        // A capture of a reference is a checker error; one that held it
        // would keep it past the local.
        Tag::Closure => {
            let rec = b.record(w);
            let (start, len) = (rec[0] as usize, rec[1] as usize);
            let mut m = Origins::default();
            for c in &b.cap_local[start..start + len] {
                m |= t.fact(Column::Held, c.idx());
            }
            if t.cells {
                // A frame cell's closure captured by another escapes; the
                // closure points into the cells it shares.
                // A frame environment's closure points into the locals
                // it copies too (rule 8): only theirs have bits.
                let mut cells = Origins::default();
                for (l, _) in closure_caps(b, i) {
                    cells |= t.bit[l.idx()].clone();
                }
                return grow(&mut t.out, m) | t.grow_fact(Column::Value, i, cells);
            }
            // The closure points where the references it captured do; a
            // use that lets it escape lets them escape.
            return t.grow_fact(Column::Value, i, m);
        }
        Tag::Break => {
            let m = t.of(w);
            return match b.label_inst.get(a as usize) {
                Some(&x) if x != NONE && (x as usize) < t.val.len() => {
                    t.grow_fact(Column::Value, x as usize, m)
                }
                _ => false,
            };
        }
        _ => {}
    }
    operands(b, i, ops);
    let mut m = Origins::default();
    let mut consumed = Origins::default();
    for op in ops.iter() {
        let o = t.of(op.value);
        if op.role == Role::Consume {
            consumed |= o.clone();
        }
        m |= match unlent_arg(b, t, i, op) {
            Some(held) => held,
            None => o,
        };
    }
    // A result that depends on a counted reference the call lends points
    // where that reference lies (`ref.dep.call`).
    if matches!(tag, Tag::Call | Tag::CallValue) {
        m |= lent_from(b, cx, t, i);
    }
    // An awaited call lends its arguments until it returns, as a call
    // does: what its result holds, `ref.dep.suspension` gives it below.
    // Frame planning keeps a candidate whose reference is awaited in its
    // cell (rule 3), but a use count of given places (`origin_uses`) ends
    // there, so a field of a local lent to `copy!(&mut src, &mut sink)`
    // may move out after it.
    let call =
        matches!(tag, Tag::Call | Tag::CallValue) || (tag.is_await() && !t.targets.is_empty());
    if tag == Tag::Return || (tag.is_await() && !call) {
        return grow(&mut t.out, m);
    }
    let mut changed = false;
    if t.cells {
        // What a frame cell's closure is passed to may keep it.
        for op in ops.iter() {
            let kept = match (tag, op.role) {
                (Tag::Intrinsic, _) => true,
                (Tag::Call | Tag::CallValue, Role::Arg(k)) => {
                    super::keeps_arg(b, cx, i, k) && !derives_result(b, cx, t, i, k)
                }
                _ => false,
            };
            if kept {
                let m = t.of(op.value);
                changed |= grow(&mut t.out, m);
            }
        }
    }
    // A call may store what its other arguments point into through a
    // `&mut` of a local whose type holds a reference (`ref.generic.store`,
    // `ref.lifetime.store.call`), so that local holds them: a candidate
    // the reference points into, or the local a `Ref`'s place lies in. A
    // `&mut` a local holds (`r := &mut ps; put(r, &q)`, a copied callee's
    // `&mut` parameter) points where its origins say, and what it takes is
    // a reference: a suspension stored so (`list.push(size(&a))`) is built
    // by the counting constructor, which keeps its referents' cells.
    if call {
        for op in ops.iter() {
            let v = op.value as usize;
            let made = b.tags[v] == Tag::Ref;
            if Ref(op.value).as_inst().is_none()
                || !(made && b.data[v][1] & crate::ir::ref_word::MUT != 0
                    || !made && cx.mutable_ref(b.ty[v]))
            {
                continue;
            }
            let others = ops
                .iter()
                .filter(|o| o.value != op.value)
                .filter(|o| made || b.value_ty(o.value).is_some_and(|ty| cx.holds_ref(ty)))
                .filter(|o| match (tag, op.role, o.role) {
                    (Tag::Call, Role::Arg(into), Role::Arg(from)) => b
                        .callee(i)
                        .is_none_or(|c| cx.stores_arg(&c, into as usize, from as usize)),
                    _ => true,
                })
                .fold(Origins::default(), |acc, o| acc | t.of(o.value));
            if others == 0 {
                continue;
            }
            for k in t.of(op.value).bits() {
                let l = t.cands[k] as usize;
                if holds(cx, b.local_ty[l]) {
                    changed |= t.grow_fact(Column::Held, l, others.clone());
                }
            }
            if made
                && let Some(l) = b.local_in_place(b.data[v][0]).map(hd_base::LocalId::idx)
                && holds(cx, b.local_ty[l])
            {
                changed |= t.grow_fact(Column::Held, l, others.clone());
            }
        }
    }
    if !holds(cx, b.ty[i]) || owns_referents(b, cx, t, i) {
        let call = matches!(tag, Tag::Call | Tag::CallValue | Tag::Drop);
        return (!call && grow(&mut t.out, consumed)) | changed;
    }
    slots(b, i, |_, x, word| {
        if word == Word::Block {
            m |= t.of(x);
        }
    });
    // A call's result may point wherever its arguments reach, not only
    // where they point: `next(&mut it)` of a cursor over `&users` returns
    // a reference into `users`, which the cursor's local holds. So it
    // takes what the locals it points into hold, to a fixed point (at
    // most one step per candidate), as a read through a reference does.
    if call {
        // An address argument points where the storage it was read out of
        // lies: `Ptr.as_ref` of a cursor's buffer address is a reference
        // into the list the cursor walks.
        for op in ops.iter() {
            if Ref(op.value).as_inst().is_some() && t.addr[op.value as usize] {
                m |= t.addressed(op.value);
            }
        }
        loop {
            let more = t.holdings(&m).without(&m);
            if more.is_empty() {
                break;
            }
            m |= more;
        }
    }
    t.grow_fact(Column::Value, i, m) | changed
}
