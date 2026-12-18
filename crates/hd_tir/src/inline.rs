//! The inliner's body copy (`docs/compiler/tir-v2.md`, "The inliner"): a
//! `Call` or driven `Await` of a small body becomes a copy, run before the
//! ownership passes so they see the combined body. The copy's locals,
//! labels, constants, strings and records move past the caller's; its
//! used parameters are bound by a `Store` of the call's argument (an
//! unused earlier default argument needs no binding); each `Return` is
//! a `Break` to its root block, which a `Scope` with no suites owns in the
//! call's place. The caller substitutes the call's type arguments first
//! ([`crate::ir::map_body_types`]); choosing what to inline is the
//! driver's.

use hd_base::SliceSort as _;
use hd_base::{DefId, HashMap, HashSet, LocalId, NodeIdx, SubId};
use hd_types::{Ty, TyList};

use crate::ir::{
    Body, BodyKind, Callee, ChoiceKind, INLINED, NONE, Op, Ref, Remap, SideRows, Tag, Through,
    Word, copy_rows, grow, local_flags, place, push_frame, renumber, slots, u32_of,
};
use crate::own::splice::permute_columns;

mod captures;
mod closures;
pub mod owned;
pub(crate) use captures::exposure_routes;
pub use captures::{settle_captures, storage_exposure};
pub(crate) use closures::extract_subs;
pub use closures::{
    bind_captures, function_body, inline_local_closures, remove_unused_instantiations,
    writes_beyond_cells,
};

/// The statically known callee of call `i` when its requirement context
/// needs no copying: a `Call` or driven `Await` with no providers. Its
/// argument record may still contain an omitted argument's `DefaultCall`.
#[must_use]
pub fn known_call(b: &Body, i: usize) -> Option<Callee> {
    if b.call_providers(i) != crate::ir::Providers::None {
        return None;
    }
    if b.tags[i] == Tag::DefaultCall {
        let [def, targs] = b.record(b.data[i][0]) else {
            return None;
        };
        return Some(Callee::Item {
            def: DefId::from_raw(*def),
            targs: TyList(*targs),
        });
    }
    if !b.tags[i].is_call() {
        return None;
    }
    b.callee(i)
}

/// Arguments of any call, excluding its provider footer and dynamic header.
#[must_use]
pub fn arguments(b: &Body, i: usize) -> &[u32] {
    b.call_args(i)
}

/// The callee of call `i` under the ordinary inlining rule: a
/// [`known_call`] with no omitted argument.
#[must_use]
pub fn plain_call(b: &Body, i: usize) -> Option<Callee> {
    let callee = known_call(b, i)?;
    plain_args(b, i).then_some(callee)
}

/// The one call a forwarder runs: its row, its tag (`Call`, or `Await`
/// in a suspending forwarder), its callee item and type arguments. A
/// forwarder's root gives that call's result, through blocks only, and
/// the call passes the parameters in order, each read whole once, with
/// no provider and at most an identity guard transfer. A forwarder can
/// call its callee directly, as LLVM resolves a call of an alias to its
/// aliasee (`GlobalAlias::getAliaseeObject`). `None` for any other body.
#[must_use]
pub fn forwarder(b: &Body) -> Option<(usize, Tag, DefId, TyList)> {
    let [root] = b.sub_root[..] else {
        return None;
    };
    let params = crate::own::params(b);
    if params.len() != b.local_ty.len() || params.iter().zip(0u32..).any(|(&p, k)| p != k) {
        return None;
    }
    let (mut v, mut wrappers) = (root, 0);
    let call = loop {
        let i = Ref(v).as_inst()?.0 as usize;
        match b.tags.get(i)? {
            Tag::Block if b.data[i][1] != NONE => v = b.data[i][1],
            Tag::Call | Tag::Await => break i,
            _ => return None,
        }
        wrappers += 1;
    };
    let Some(Callee::Item { def, targs }) = plain_call(b, call) else {
        return None;
    };
    let args = b.call_args(call);
    let passed = args.len() == params.len()
        && args.iter().zip(0usize..).all(|(&a, k)| {
            Ref(a)
                .as_inst()
                .and_then(|a| b.local_read(a.0 as usize))
                .is_some_and(|l| l.idx() == k)
        });
    // Taking and immediately returning the very same guard is an
    // identity, too. Calling the target directly leaves its guard in
    // the return channel for the original caller. No other loan is inert.
    let guard = b.tags.get(call + 1) == Some(&Tag::LoanBegin)
        && b.data[call + 1] == [u32_of(call), crate::ir::loan_word::RESULT]
        && b.tags.get(call + 2) == Some(&Tag::LoanClose)
        && b.data[call + 2] == [u32_of(call + 1), crate::ir::loan_word::TRANSFER];
    (passed && b.len() == wrappers + 1 + args.len() + 2 * usize::from(guard)).then_some((
        call,
        b.tags[call],
        def,
        targs,
    ))
}

/// Makes call `c` of `b` call `target` in place of the forwarders
/// `through` ([`forwarder`]), each the one before's callee, the first
/// the call's: each gets an inlined frame of its one call row, called
/// at the one before's, so a panic in `target`, as a call or a copy,
/// reports every forwarder's frame, as their copies would.
pub fn call_through(b: &mut Body, c: usize, through: &[(DefId, u32)], target: &Callee) {
    if b.anchors.is_empty() {
        b.anchors = (0..u32_of(b.len())).collect();
    }
    let mut call = b.anchors[c];
    for &(def, row) in through {
        push_frame(b, std::iter::once(row), def.raw(), call);
        call = INLINED | b.inlined.frames.last().map_or(0, |f| f[0]);
    }
    b.anchors[c] = call;
    let callee = b.push_record(&target.words());
    b.data[c][0] = callee;
}

/// Whether call `i` passes every argument, none an omitted one's
/// `DefaultCall`.
#[must_use]
pub fn plain_args(b: &Body, i: usize) -> bool {
    let args = arguments(b, i);
    !args
        .iter()
        .any(|&a| b.tags.get(a as usize) == Some(&Tag::DefaultCall))
}

/// What a trait call chosen through a bound runs once its receiver is
/// concrete: an impl item, or a compiler-supplied implementation, whose
/// word is the checker's (`1 +` the solver's `BuiltinImpl`, or 0 for one
/// the solver does not name, `hd_check` `choice_of`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chosen {
    Impl(DefId),
    Builtin(u32),
}

impl Chosen {
    /// The callee record's choice words.
    #[must_use]
    pub fn choice(self) -> (ChoiceKind, u32) {
        match self {
            Chosen::Impl(d) => (ChoiceKind::Impl, d.raw()),
            Chosen::Builtin(v) => (ChoiceKind::Builtin, v),
        }
    }
}

/// Chooses each `Bound` trait call of `k` again as what `pick` names for
/// its trait, receiver type and type arguments, as substitution may have
/// made them concrete: an impl call or a builtin call. A call `pick`
/// answers `None` for (an open receiver, a trait value) stays `Bound`.
/// One pass over the instructions. The calls whose choice changed.
pub fn rechoose(k: &mut Body, pick: &dyn Fn(DefId, Ty, TyList) -> Option<Chosen>) -> Vec<u32> {
    let mut changed = Vec::new();
    for i in 0..k.len() {
        let at = k.data[i][0] as usize;
        if k.tags[i].is_call()
            && let Some(Callee::TraitMethod {
                trait_,
                self_ty,
                targs,
                choice: (ChoiceKind::Bound, _),
                ..
            }) = k.callee(i)
            && let Some(chosen) = pick(trait_, self_ty, targs)
        {
            // `[len, 1, trait, method, self_ty, targs, kind, value]`.
            let (kind, value) = chosen.choice();
            if k.extra[at + 6] != kind as u32 || k.extra[at + 7] != value {
                changed.push(u32_of(i));
            }
            k.extra[at + 6] = kind as u32;
            k.extra[at + 7] = value;
        }
    }
    changed
}

/// Whether `c` may be copied structurally: a function, a value default or
/// a derived instance, of one live sub-body, its root block last, with no
/// `defer`, closure, escaping context or ownership statement, and no call
/// with explicit providers. A generic
/// local function's instantiation, which names its item's sub-body, is
/// not a closure here: only that item's bodies copy one. A copied `With`
/// retains its lexical scope. Direct awaits are allowed while preparing
/// nested copies; the optimizer must eliminate every suspension point before
/// publishing an inline copy. Copied `ProviderGet`s resolve there, exactly
/// as they resolved at the call. Context construction keeps its call boundary.
#[must_use]
pub fn copyable(c: &Body) -> bool {
    let n = c.len();
    let held: usize = (0..n)
        .filter(|&i| c.is_instantiation(i))
        .map(|i| c.record(c.data[i][1])[1] as usize)
        .sum();
    let refused = |i: usize| match c.tags[i] {
        Tag::Call | Tag::Await => c.record(c.data[i][1]).iter().rev().nth(2) != Some(&0),
        Tag::Closure => !c.is_instantiation(i),
        t => matches!(
            t,
            Tag::AwaitValue
                | Tag::AwaitAll
                | Tag::Defer
                | Tag::Closure
                | Tag::ContextNew
                | Tag::Hole
                | Tag::Poison
                | Tag::Drop
                | Tag::LoanEnd
                | Tag::Retain
                | Tag::Release
                | Tag::FlagSet
                | Tag::FlagClear
                | Tag::Box
        ),
    };
    matches!(
        c.kind,
        BodyKind::Fn | BodyKind::Default | BodyKind::DeriveInstance
    ) && n >= 1
        && c.sub_root.first() == Some(&u32_of(n - 1))
        // Any other sub-body is a deleted closure's (`hd_opt::dead`): an
        // empty block with no parameters, not a generic local function's,
        // which no row names once no `Closure` is left.
        && (1..c.sub_root.len()).all(|s| {
            let r = c.sub_root[s] as usize;
            c.sub_params[s].len == 0
                && !c.sub_is_generic(s)
                && c.tags.get(r) == Some(&Tag::Block)
                && c.record(c.data[r][0]).is_empty()
        })
        // Only eliminated shared-cell facts and instantiations' captures
        // remain, not a callee environment.
        && c.cap_local.len() == c.inlined.shared.len() + held

        && c.label.is_empty()
        && !(0..n).any(refused)
}

/// What one row of a body costs once lowered, in the backend's units,
/// as LLVM's `InlineCost` asks `TargetTransformInfo` what each instruction
/// costs on the target (`getInstructionCost`), a free one costing 0. The
/// backend owns the table (`hd_wasm::cost`); the pricing here keeps no
/// list of tags or names of its own.
pub trait RowCost {
    /// The cost of row `i` of `body`: what its lowering emits, its
    /// operands' rows aside. `labelled` marks a target in `body.label_inst`.
    fn row(&self, body: &Body, i: usize, labelled: bool) -> usize;
    /// The cost of `Read` or `Store` row `i` when the reference its
    /// place starts at lends a caller's local slot, which the copy's
    /// splice names in its place and scalar replacement then splits: the
    /// access to that slot's own part.
    fn slot_access(&self, body: &Body, i: usize) -> usize {
        self.row(body, i, false)
    }
    /// Whether row `i` of `body` stays a call once lowered: a call of a
    /// body, a closure's, or an intrinsic the backend lowers to one. The
    /// inliner charges such a call what LLVM's `CallPenalty` charges for
    /// "merely making the call".
    fn lowers_to_call(&self, body: &Body, i: usize) -> bool {
        let _ = (body, i);
        false
    }
}

/// A [`RowCost`] for one site's copy whose reference parameters in
/// `slots` (per local) lend caller slots: an access through one costs
/// what it costs on the slot ([`RowCost::slot_access`]), LLVM's
/// `SROACostSavings` for an argument that points to a caller's alloca.
pub struct SlotArgs<'a> {
    pub cost: &'a dyn RowCost,
    pub slots: Vec<bool>,
}

impl RowCost for SlotArgs<'_> {
    fn row(&self, body: &Body, i: usize, labelled: bool) -> usize {
        if matches!(body.tags[i], Tag::Read | Tag::Store) {
            let v = body.view(body.data[i][0]);
            if let crate::ir::Root::Local(l) = v.root
                && self.slots.get(l as usize).copied().unwrap_or(false)
                && v.first(body) == Some(crate::ir::Proj::Deref)
            {
                return self.cost.slot_access(body, i);
            }
        }
        self.cost.row(body, i, labelled)
    }

    fn lowers_to_call(&self, body: &Body, i: usize) -> bool {
        self.cost.lowers_to_call(body, i)
    }
}

/// The parameters in `candidates` (a mask by parameter index) that scalar
/// replacement can take apart once the copy names the caller's slot, as
/// LLVM's `CallAnalyzer` keeps an alloca argument's `SROAArgValues`: each
/// use of the parameter is a `Read` or a `Store` through it, at a part
/// fixed by its fields and variants. Any other use (the reference itself
/// read, re-borrowed or captured, so its address may escape) withdraws
/// the parameter, as a use SROA cannot remove disables it in LLVM. Loan
/// bookkeeping rows, which lower to nothing, use no address. Per local of
/// `copy`; `false` for every other local.
///
/// cost: one pass over the copy's place operands.
#[must_use]
pub fn slot_params(copy: &Body, candidates: u64) -> Vec<bool> {
    let params = crate::own::params(copy);
    let mut slots = vec![false; copy.local_ty.len()];
    for (k, &l) in params.iter().enumerate() {
        if k < 64 && candidates >> k & 1 != 0 {
            slots[l as usize] = true;
        }
    }
    if !slots.contains(&true) {
        return slots;
    }
    for i in 0..copy.len() {
        let tag = copy.tags[i];
        if matches!(
            tag,
            Tag::LoanBegin | Tag::LoanEnd | Tag::LoanClose | Tag::OwnLoans
        ) {
            continue;
        }
        let (a, b) = tag.operands();
        for (k, op) in [a, b].into_iter().enumerate() {
            if op != Op::Place {
                continue;
            }
            let v = copy.view(copy.data[i][k]);
            let crate::ir::Root::Local(l) = v.root else {
                continue;
            };
            if !slots.get(l as usize).copied().unwrap_or(false) {
                continue;
            }
            let through = k == 0
                && matches!(tag, Tag::Read | Tag::Store)
                && v.first(copy) == Some(crate::ir::Proj::Deref);
            if !through {
                slots[l as usize] = false;
            }
        }
    }
    slots
}

/// One unit per row: the raw-row measure, for tests of the passes that
/// take a [`RowCost`] and check only that the rule holds at some size.
#[cfg(any(test, feature = "test-utils"))]
pub struct EachRow;

#[cfg(any(test, feature = "test-utils"))]
impl RowCost for EachRow {
    fn row(&self, _: &Body, _: usize, _: bool) -> usize {
        1
    }
}

/// Whether `c` is [`copyable`] and its lowering, priced by `cost`, fits
/// the caller's size budget ([`lowered_size`]).
#[must_use]
pub fn inlinable(c: &Body, limit: usize, cost: &dyn RowCost) -> bool {
    sized(c, limit, cost) && copyable(c)
}

/// Whether `c` fits the caller's size budget as [`inlinable`] prices it,
/// [`copyable`] or not: a callee whose own simplification may still make
/// it copyable (a closure that nothing reads once its calls are copied).
#[must_use]
pub fn sized(c: &Body, limit: usize, cost: &dyn RowCost) -> bool {
    lowered_size(c, limit, cost).is_some()
}

/// The price of `c`'s lowering, if it is at most `limit`: the sum of its
/// rows' [`RowCost`], in one pass stopped once it passes `limit`. An arm
/// that ends in a call that never returns (a failed check's `panic`)
/// costs that call alone ([`cold_arms`]), as LLVM's `InlineCost` does not
/// charge the cold path that leads to `unreachable`: what it runs, it
/// runs once.
///
/// cost: one pass over `c` for its cold arms and one for the sum, each
/// row priced once. Index labels once in the existing row column after
/// finding cold arms, so a cold target stays free. O(rows + labels).
#[must_use]
pub fn lowered_size(c: &Body, limit: usize, cost: &dyn RowCost) -> Option<usize> {
    let mut cold = cold_arms(c);
    for &target in &c.label_inst {
        if let Some(state @ Cold::Warm) = cold.get_mut(target as usize) {
            *state = Cold::Labelled;
        }
    }
    let mut size = 0usize;
    for i in 0..c.len() {
        if cold[i] == Cold::Run {
            continue;
        }
        size = size.saturating_add(cost.row(c, i, cold[i] == Cold::Labelled));
        if size > limit {
            return None;
        }
    }
    Some(size)
}

/// Argument substitution on one site's copy, as LLVM's inliner maps a
/// callee's argument to the call's operand: each parameter `k` that the
/// site gives a constant `(ty, bits)` (`constants`, by argument index, as
/// [`crate::own::params`] orders them) is read through its constant
/// wherever the copy reads it, so a later fold sees the value. A
/// parameter qualifies when its type is the constant's, a plain scalar
/// the caller chose (`scalar`), so it needs no drop, and every use of it
/// is a `Read` of the whole local: nothing stores into it, borrows it or
/// reads a part of it. The splice still binds it, and the unread binding
/// goes with the dead stores. Returns how many parameters it replaced.
///
/// cost: one pass over the copy's rows and their operand slots.
pub fn substitute_constants(
    copy: &mut Body,
    constants: &[(u32, Ty, u64)],
    scalar: &dyn Fn(Ty) -> bool,
) -> usize {
    let params = crate::own::params(copy);
    // Per local: the constant word its reads take, or NONE.
    let mut word = vec![NONE; copy.local_ty.len()];
    for &(k, ty, _) in constants {
        if let Some(&l) = params.get(k as usize)
            && copy.local_ty[l as usize] == ty
            && copy.local_flags[l as usize] & local_flags::CAPTURED_ASSIGNED == 0
            && scalar(ty)
        {
            word[l as usize] = 0;
        }
    }
    if word.iter().all(|&w| w == NONE) {
        return 0;
    }
    // Every place naming a candidate must be a whole `Read` of it.
    let mut read_of = vec![NONE; copy.len()];
    for i in 0..copy.len() {
        let (a, b) = copy.tags[i].operands();
        for (k, op) in [a, b].into_iter().enumerate() {
            if op != Op::Place {
                continue;
            }
            let w = copy.data[i][k];
            let Some(l) = copy.view(w).local() else {
                continue;
            };
            let l = l as usize;
            if word.get(l).is_none_or(|&x| x == NONE) {
                continue;
            }
            if copy.tags[i] == Tag::Read && k == 0 && copy.view(w).whole() {
                read_of[i] = u32_of(l);
            } else {
                word[l] = NONE;
            }
        }
    }
    let mut replaced = 0;
    for &(k, _, bits) in constants {
        if let Some(&l) = params.get(k as usize)
            && word[l as usize] == 0
        {
            let ty = copy.local_ty[l as usize];
            word[l as usize] = crate::ir::Ref::konst(u32_of(copy.consts.len())).0;
            copy.consts.push((ty, bits));
            replaced += 1;
        }
    }
    if replaced == 0 {
        return 0;
    }
    // Each use of a replaced read takes the constant instead.
    let mut edits = Vec::new();
    for i in 0..copy.len() {
        slots(copy, i, |loc, v, w| {
            if matches!(w, Word::Value(_))
                && v & crate::ir::Ref::CONST_BIT == 0
                && let Some(&l) = read_of.get(v as usize)
                && l != NONE
                && word[l as usize] != NONE
                && word[l as usize] != 0
            {
                edits.push((i, loc, word[l as usize]));
            }
        });
    }
    for (i, loc, w) in edits {
        match loc {
            crate::ir::Loc::Data(k) => copy.data[i][usize::from(k)] = w,
            crate::ir::Loc::Extra(x) => copy.extra[x as usize] = w,
        }
    }
    replaced
}

/// The fields a site knows of the slot a reference parameter lends: per
/// fact, parameter `param`'s referent holds constant `(ty, bits)` in field
/// `field` when the call is made ([`crate::ir::FieldStores::lent_fields`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotField {
    pub param: u32,
    pub field: u32,
    pub ty: Ty,
    pub bits: u64,
}

/// Argument promotion on one site's copy, as LLVM's `ArgumentPromotion`
/// passes a local struct's fields as scalars and IPSCCP folds the constant
/// ones: each `Read` of field `f` through a parameter
/// ([`slot_params`], so every use of it is a read or a store through it)
/// (`lent`, per local) that a fact gives a constant becomes that constant, where no store
/// through the parameter to the whole referent or to that field can run
/// first: one before it in the copy's preorder, or any at all when the
/// read is in a loop. Returns how many reads it replaced.
///
/// cost: one pass over the copy's rows and operand slots, one topology.
pub fn substitute_fields(
    copy: &mut Body,
    facts: &[SlotField],
    lent: &[bool],
    scalar: &dyn Fn(Ty) -> bool,
) -> usize {
    use crate::ir::{Proj, Root};
    let params = crate::own::params(copy);
    // Per parameter local, its facts.
    let fact_of = |l: u32, f: u32| {
        facts
            .iter()
            .find(|x| params.get(x.param as usize) == Some(&l) && x.field == f && scalar(x.ty))
    };
    if !facts.iter().any(|x| {
        params
            .get(x.param as usize)
            .is_some_and(|&l| lent.get(l as usize) == Some(&true))
    }) {
        return 0;
    }
    // The place `[$p, *, .f]` a row's place names, or `[$p, *]` with NONE.
    let target = |b: &Body, word: u32| -> Option<(u32, u32, bool)> {
        let v = b.view(word);
        let Root::Local(l) = v.root else { return None };
        if !lent.get(l as usize).copied().unwrap_or(false) {
            return None;
        }
        let mut steps = v.steps(b);
        if steps.next() != Some(Proj::Deref) {
            return None;
        }
        match (steps.next(), steps.next()) {
            (None, _) => Some((l, NONE, true)),
            (Some(Proj::Field(f)), None) => Some((l, f, true)),
            (Some(Proj::Field(f)), Some(_)) => Some((l, f, false)),
            _ => Some((l, NONE, false)),
        }
    };
    let topo = crate::ir::Topology::new(copy);
    let nest = crate::ir::Nest::new(copy, &topo);
    // Per (local, field): the earliest store that may write it.
    let mut first_store: HashMap<(u32, u32), u32> = HashMap::default();
    for i in 0..copy.len() {
        if copy.tags[i] != Tag::Store {
            continue;
        }
        if let Some((l, f, _)) = target(copy, copy.data[i][0]) {
            let at = nest.entry(u32_of(i));
            let e = first_store.entry((l, f)).or_insert(u32::MAX);
            *e = (*e).min(at);
        }
    }
    let written_before = |l: u32, f: u32, i: usize| {
        let at = nest.entry(u32_of(i));
        let looped = topo.loop_of[i] != NONE;
        [f, NONE]
            .iter()
            .any(|&g| first_store.get(&(l, g)).is_some_and(|&s| looped || s <= at))
    };
    let mut word = vec![NONE; copy.len()];
    for i in 0..copy.len() {
        if copy.tags[i] != Tag::Read {
            continue;
        }
        let Some((l, f, true)) = target(copy, copy.data[i][0]) else {
            continue;
        };
        if f == NONE || written_before(l, f, i) {
            continue;
        }
        if let Some(x) = fact_of(l, f)
            && copy.ty[i] == x.ty
        {
            word[i] = crate::ir::Ref::konst(u32_of(copy.consts.len())).0;
            copy.consts.push((x.ty, x.bits));
        }
    }
    // A whole read of the referent that one store binds to a local the copy
    // stores nowhere else, lends nowhere and captures nowhere (`let s =
    // *p`): that local's field reads after the binding read the referent's
    // fields as of the whole read.
    let mut bound = vec![NONE; copy.local_ty.len()];
    let mut stores = vec![0u32; copy.local_ty.len()];
    for i in 0..copy.len() {
        let (a, b) = copy.tags[i].operands();
        for (k, op) in [a, b].into_iter().enumerate() {
            if op != Op::Place {
                continue;
            }
            let Some(l) = copy.view(copy.data[i][k]).local() else {
                continue;
            };
            match copy.tags[i] {
                Tag::Store => stores[l as usize] += 1,
                Tag::Read | Tag::LoanBegin | Tag::LoanEnd | Tag::LoanClose | Tag::OwnLoans => {}
                _ => stores[l as usize] += 2,
            }
        }
        if copy.tags[i] == Tag::Store
            && copy.data[i][0] & place::BARE_LOCAL != 0
            && let Some(r) = crate::ir::Ref(copy.data[i][1]).as_inst()
            && copy.tags[r.0 as usize] == Tag::Read
            && let Some((_, NONE, true)) = target(copy, copy.data[r.0 as usize][0])
        {
            let l = (copy.data[i][0] & !place::BARE_LOCAL) as usize;
            bound[l] = u32_of(i);
        }
    }
    for c in &copy.cap_local {
        stores[c.idx()] = 2;
    }
    for i in 0..copy.len() {
        if copy.tags[i] != Tag::Read || word[i] != NONE {
            continue;
        }
        let v = copy.view(copy.data[i][0]);
        let Root::Local(s) = v.root else { continue };
        let s = s as usize;
        let bind = bound.get(s).copied().unwrap_or(NONE);
        if bind == NONE || stores[s] != 1 {
            continue;
        }
        let mut steps = v.steps(copy);
        let (Some(Proj::Field(f)), None) = (steps.next(), steps.next()) else {
            continue;
        };
        let whole = crate::ir::Ref(copy.data[bind as usize][1])
            .as_inst()
            .map_or(0, |r| r.0 as usize);
        let Some((p, _, _)) = target(copy, copy.data[whole][0]) else {
            continue;
        };
        if nest.entry(u32_of(i)) <= nest.entry(bind) || written_before(p, f, whole) {
            continue;
        }
        if let Some(x) = fact_of(p, f)
            && copy.ty[i] == x.ty
        {
            word[i] = crate::ir::Ref::konst(u32_of(copy.consts.len())).0;
            copy.consts.push((x.ty, x.bits));
        }
    }
    let mut edits = Vec::new();
    for i in 0..copy.len() {
        slots(copy, i, |loc, v, w| {
            if matches!(w, Word::Value(_))
                && v & crate::ir::Ref::CONST_BIT == 0
                && word.get(v as usize).is_some_and(|&x| x != NONE)
            {
                edits.push((i, loc, word[v as usize]));
            }
        });
    }
    let replaced = word.iter().filter(|&&x| x != NONE).count();
    for (i, loc, w) in edits {
        match loc {
            crate::ir::Loc::Data(k) => copy.data[i][usize::from(k)] = w,
            crate::ir::Loc::Extra(x) => copy.extra[x as usize] = w,
        }
    }
    replaced
}

/// Whether each row of `c` runs in a cold arm ([`cold_arms`]), its
/// never-returning call included: what LLVM's static block frequencies
/// make a cold block, one that leads to `unreachable`.
#[must_use]
pub fn cold_rows(c: &Body) -> Vec<bool> {
    cold_arms(c).into_iter().map(|r| r != Cold::Warm).collect()
}

/// A row's part in a cold arm ([`cold_arms`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cold {
    /// Outside every cold arm.
    Warm,
    /// A warm target marked only during pricing, after cold discovery.
    Labelled,
    /// Inside one: the arm and what it runs before its last call.
    Run,
    /// The never-returning call that ends one.
    Call,
}

/// Each row's part in the cold arms of `c`: an `if` or `match` arm whose
/// last row is a call of type `never`. One pass over the branches, and
/// each row of an arm is marked once: a block lists every row it runs,
/// its nested blocks among them.
fn cold_arms(c: &Body) -> Vec<Cold> {
    let n = c.len();
    let mut cold = vec![Cold::Warm; n];
    let mut stack = Vec::new();
    for i in 0..n {
        let arms = match c.tags[i] {
            Tag::If => c.record(c.data[i][1]),
            Tag::Match => c.record(c.data[i][1]).get(1..).unwrap_or(&[]),
            _ => continue,
        };
        for &arm in arms {
            let a = arm as usize;
            if a >= n || c.tags[a] != Tag::Block || cold[a] != Cold::Warm {
                continue;
            }
            let Some(&last) = c.record(c.data[a][0]).last() else {
                continue;
            };
            let last = last as usize;
            if !(matches!(c.tags[last], Tag::Call | Tag::CallValue) && c.ty[last] == Ty::NEVER) {
                continue;
            }
            stack.push(a);
            while let Some(x) = stack.pop() {
                if cold[x] != Cold::Warm {
                    continue;
                }
                cold[x] = Cold::Run;
                if c.tags[x] == Tag::Block {
                    stack.extend(c.record(c.data[x][0]).iter().map(|&m| m as usize));
                }
            }
            cold[last] = Cold::Call;
        }
    }
    cold
}

/// Whether `c` calls nothing, not even a function value, so that its copy
/// adds no call to its caller.
#[must_use]
pub fn leaf(c: &Body) -> bool {
    !c.tags.iter().any(|t| {
        matches!(
            t,
            Tag::Call
                | Tag::CallValue
                | Tag::DefaultCall
                | Tag::Await
                | Tag::AwaitValue
                | Tag::AwaitAll
        )
    })
}

/// A call to copy ([`inline_calls`]): the caller's `Call` `call` and the
/// callee's copy `copy` with the call's types. Each parameter in
/// `by_value` (bit k: parameter k) takes the value its argument, a `Ref`
/// of the caller's (`crate::own::promote::inline_args`), refers to: the
/// copy is promoted (`crate::own::promote::promote`), and the `Ref`
/// becomes a `Read` of its place.
pub struct Site {
    pub call: usize,
    pub copy: Body,
    pub by_value: u64,
    /// Reference parameters substituted with their already evaluated
    /// argument, without an intermediate owning binding. The caller proves
    /// that removing the binding preserves the call-entry loan boundary.
    pub by_ref: u64,
    /// Those of `by_ref` whose argument names a place the copy names
    /// directly ([`place_params`]): a dereference of the parameter
    /// becomes the place itself, as if the caller had written the copy.
    pub places: u64,
    /// Whether the call, a `CallValue`, passes its callee value after its
    /// written arguments, to the copy's last parameter: the closure whose
    /// captures the copy reads ([`bind_captures`], #2910).
    pub callee: bool,
}

/// A site that passed its checks: its parameters a `Store` binds (local,
/// argument), the call's block, and where the copy will start.
struct Ready {
    c: usize,
    k: Body,
    params: Vec<(u32, usize)>,
    /// A by-reference parameter, its argument, and what its places root
    /// at instead ([`Target`]).
    refs: Vec<(u32, usize, Target)>,
    outer: usize,
    base: u32,
    /// The copy's free captured locals and their already evaluated caller locals.
    environment: Vec<(u32, u32)>,
    sub: SubId,
}

impl Ready {
    /// The rows of the cleanup suite that keeps the environment's locals
    /// alive across the copy: a read of each, then their block. A copy of
    /// a body that runs once (`sub_flags::ONCE`) takes them instead.
    fn kept(&self) -> usize {
        let once = self.k.sub_flags.first().copied().unwrap_or(0) & crate::ir::sub_flags::ONCE;
        if self.environment.is_empty() || once != 0 {
            0
        } else {
            self.environment.len() + 1
        }
    }
}

/// Replaces each site's `Call` of `b` by its copy, all in one rebuild:
/// the caller is renumbered once and its columns permuted once, however
/// many calls are copied. `sites` come in descending call order, which is
/// the order the copies' locals, constants, labels and records are
/// appended in; the result says which sites were copied. The copy stands
/// where its call stood, keeping evaluation order, the `Scope` that holds
/// it last.
///
/// A site is skipped, the rest still copied, when its callee's parameters
/// do not match the call's arguments, or the call is in no block. A caller
/// the renumbering
/// refuses (a call's providers of an unknown kind) copies none and is
/// unchanged.
///
/// # Errors
/// If the renumbering refuses what that check let through, or a
/// by-value argument is no `Ref`.
pub fn inline_calls(b: &mut Body, sites: Vec<Site>) -> Result<Vec<bool>, String> {
    inline_bound_calls(
        b,
        None,
        sites.into_iter().map(|site| (site, Vec::new())).collect(),
    )
}

/// [`inline_calls`] with each site's environment: the copy's captured
/// locals, sorted, and the caller's locals each stands for, and the
/// caller's [`crate::ir::Topology::sub`] when the caller has it.
///
/// # Errors
/// As [`inline_calls`].
pub fn inline_bound_calls(
    b: &mut Body,
    subs: Option<Vec<u32>>,
    sites: Vec<(Site, Vec<(u32, u32)>)>,
) -> Result<Vec<bool>, String> {
    inline_bound_calls_fresh(b, subs, sites).map(|(copied, _)| copied)
}

/// [`inline_bound_calls`], with the calls the copies added, ascending:
/// the sites an inliner's next round judges, as LLVM's `InlinerPass::run`
/// queues an inlined body's call sites (`InlinedCallSites`) and does not
/// scan its caller again.
///
/// # Errors
/// As [`inline_calls`].
pub fn inline_bound_calls_fresh(
    b: &mut Body,
    subs: Option<Vec<u32>>,
    sites: Vec<(Site, Vec<(u32, u32)>)>,
) -> Result<(Vec<bool>, Vec<u32>), String> {
    let mut copied = vec![false; sites.len()];
    if sites.is_empty() {
        return Ok((copied, Vec::new()));
    }
    // Each instruction's block, the first that lists it.
    let mut outer = vec![NONE; b.len()];
    for i in (0..b.len()).filter(|&i| b.tags[i] == Tag::Block) {
        for &x in b.record(b.data[i][0]) {
            if let Some(o) = outer.get_mut(x as usize).filter(|o| **o == NONE) {
                *o = u32_of(i);
            }
        }
    }
    let subs = subs.unwrap_or_else(|| b.inst_subs());
    let (mut ready, mut by_value_reads) = (Vec::new(), Vec::new());
    for (s, (site, environment)) in sites.into_iter().enumerate() {
        let (c, by_value, callee) = (site.call, site.by_value, site.callee);
        if let Some(mut r) = prepare(b, site, &outer) {
            if callee {
                pass_callee(b, c).ok_or("a callee passed on a call with no footer")?;
            }
            r.environment = environment;
            r.sub = SubId::from_raw(subs[c]);
            // A by-value parameter's argument reads its place, at the
            // type the copy's local has.
            let args = b.record(b.data[c][1]);
            for &(l, a) in r
                .params
                .iter()
                .filter(|p| p.1 < 64 && by_value & (1 << p.1) != 0)
            {
                let arg = crate::ir::Ref(args[a])
                    .as_inst()
                    .filter(|v| b.tags[v.0 as usize] == Tag::Ref);
                by_value_reads.push((
                    arg.ok_or("a by-value argument that is no `Ref`")?.0,
                    r.k.local_ty[l as usize],
                ));
            }
            copied[s] = true;
            ready.push(r);
        }
    }
    // An inlined call is a call no more: its call-loan rows go with it
    // (invariant 16). `ready` runs from the last call to the first.
    b.loan_slots.retain(|r| {
        ready
            .binary_search_by(|x| (r.call as usize).cmp(&x.c))
            .is_err()
    });
    // Each caller instruction moves past every copy at or before it, so a
    // call's number becomes its `Scope`'s; each copy starts where its call
    // moves to, less its own rows.
    let n = b.len();
    let (mut fin, mut shift, mut s) = (Vec::with_capacity(n), 0, ready.len());
    for i in 0..n {
        while s > 0 && ready[s - 1].c == i {
            s -= 1;
            ready[s].base = u32_of(i + shift);
            shift += ready[s].params.len() + ready[s].k.len() + 1 + ready[s].kept();
        }
        fin.push(u32_of(i + shift));
    }
    renumber(
        b,
        &mut Through {
            new_of: &fin,
            konst: 0,
        },
    )?;
    // Rows keep their places until the permutation below.
    for (i, ty) in by_value_reads {
        b.tags[i as usize] = Tag::Read;
        b.data[i as usize][1] = crate::ir::ReadMode::Copy as u32;
        b.ty[i as usize] = ty;
    }
    if b.anchors.is_empty() {
        b.anchors = (0..u32_of(n)).collect();
    }
    // The copies' rows go at the columns' end, then into place by one
    // permutation, as a pass's rebuild does.
    let mut spans = Vec::with_capacity(ready.len());
    let rows = b.fallback.len();
    // Each call's block gains the copy's bindings and root before its
    // `Scope`. A block holding many calls is rebuilt once, after every
    // copy is in: one new record per site would leave a stale copy of
    // the block's list in `extra` each time, quadratic in its length.
    let mut inserts: HashMap<usize, HashMap<u32, Vec<u32>>> = HashMap::default();
    for r in ready {
        let (c, start) = (r.c, b.len());
        let (outer, scope, members) = copy_in(b, r)?;
        inserts.entry(outer).or_default().insert(scope, members);
        spans.push((c, start..b.len()));
    }
    let mut outers: Vec<usize> = inserts.keys().copied().collect();
    outers.sort_stable();
    for outer in outers {
        let before = &inserts[&outer];
        let mut list = Vec::new();
        for &x in b.record(b.data[outer][0]) {
            if let Some(members) = before.get(&x) {
                list.extend_from_slice(members);
            }
            list.push(x);
        }
        b.data[outer][0] = b.push_record(&list);
    }
    let mut order = Vec::with_capacity(b.len());
    for i in 0..n {
        match spans.last() {
            Some((c, span)) if *c == i => {
                order.extend(span.clone().map(u32_of));
                spans.pop();
            }
            _ => order.push(u32_of(i)),
        }
    }
    permute_columns(b, &order);
    if b.fallback.len() > rows {
        b.fallback.sort_stable_by_key(|r| r[0]);
    }
    // A by-value binding reads what a `Ref` took (`Site::by_value`) and a
    // substituted reference parameter names its place: a local may have
    // nothing left that reaches it.
    if copied.contains(&true) {
        settle_captures(b);
    }
    let fresh = (order.iter().zip(0u32..))
        .filter(|&(&from, i)| {
            from as usize >= n
                && matches!(
                    b.tags[i as usize],
                    Tag::Call | Tag::Await | Tag::CallValue | Tag::DefaultCall
                )
        })
        .map(|(_, i)| i)
        .collect();
    Ok((copied, fresh))
}

/// Appends `CallValue` `c`'s callee value to its arguments, before the
/// provider footer, for a copy that takes it as its last parameter
/// ([`Site::callee`]).
fn pass_callee(b: &mut Body, c: usize) -> Option<()> {
    let footer = b.call_footer(c)?;
    let mut words = arguments(b, c).to_vec();
    words.push(b.data[c][0]);
    words.extend_from_slice(b.extra.get(footer..footer + 3)?);
    b.data[c][1] = b.push_record(&words);
    Some(())
}

/// Checks `site` against the caller, unchanged yet, and lists the
/// parameters it binds; `None` skips it.
fn prepare(b: &Body, site: Site, outer: &[u32]) -> Option<Ready> {
    let Site {
        call: c,
        copy: mut k,
        by_ref,
        places,
        by_value,
        callee,
    } = site;
    let args = arguments(b, c);
    // Earlier default arguments are already evaluated for the enclosing
    // call. Bind only the ones this copy actually reads or addresses.
    // Inspect places instead of declaration flags, including raw TIR bodies.
    let default_uses = (k.kind == BodyKind::Default).then(|| {
        let mut used = vec![false; k.local_ty.len()];
        for (i, tag) in k.tags.iter().enumerate() {
            let (a, b) = tag.operands();
            for (side, op) in [a, b].into_iter().enumerate() {
                if op == Op::Place
                    && let Some(local) = k.view(k.data[i][side]).local()
                {
                    used[local as usize] = true;
                }
            }
        }
        used
    });
    let mut params = Vec::new();
    let mut refs = Vec::new();
    let mut count = 0;
    for l in 0..k.local_flags.len() {
        if k.local_flags[l] & local_flags::PARAM == 0 {
            continue;
        }
        if default_uses.as_ref().is_none_or(|used| used[l]) {
            if count < 64 && by_ref & (1 << count) != 0 {
                let target = args.get(count).map_or(Target::Value, |&a| {
                    let place = (places & (1 << count) != 0)
                        .then(|| plain_target(b, a, &|_| true, &[]))
                        .flatten();
                    place
                        .or_else(|| stable_local(b, a).map(Target::Local))
                        .unwrap_or(Target::Value)
                });
                refs.push((u32_of(l), count, target));
            } else {
                params.push((u32_of(l), count));
            }
        }
        count += 1;
    }
    let outer = *outer.get(c).filter(|&&o| o != NONE)?;
    // Promotion consumes the referent by value, so it carries no borrowed
    // parameter context. Keep already-bound nested call rows unchanged.
    let promoted: HashSet<_> = params
        .iter()
        .filter_map(|&(local, argument)| {
            (argument < 64 && by_value & (1 << argument) != 0).then_some(local)
        })
        .collect();
    k.inlined
        .borrowed
        .retain(|&(local, argument)| argument != NONE || !promoted.contains(&local.raw()));
    let passed = args.len() + usize::from(callee);
    (passed == count && by_ref & by_value == 0 && !k.is_empty()).then_some(Ready {
        c,
        k,
        params,
        refs,
        outer: outer as usize,
        base: 0,
        environment: Vec::new(),
        sub: SubId::from_raw(0),
    })
}

/// The copy's tables: its rows' numbers once permuted, its records,
/// constants, locals and labels after the caller's, a captured local's the
/// caller's.
struct Moved<'a> {
    new_of: Vec<u32>,
    xbase: u32,
    konst: u32,
    lbase: u32,
    environment: &'a [(u32, u32)],
    lab: u32,
}

impl Remap for Moved<'_> {
    fn inst(&self, w: u32) -> Option<u32> {
        self.new_of.get(w as usize).copied()
    }

    fn konst(&mut self, _: &mut Body, c: u32) -> Option<u32> {
        Some(c + self.konst)
    }

    fn local(&self, l: u32) -> Option<u32> {
        Some(relocated_local(l, self.lbase, self.environment))
    }

    fn label(&mut self, _: &mut Body, l: u32) -> Option<u32> {
        Some(l + self.lab)
    }

    fn at(&self, w: u32) -> Option<u32> {
        Some(w + self.xbase)
    }
}

/// The owned columns of copy `k` (`owned::prepare`), in the caller `out`
/// at sub-body `sub`: each local's storage, now the call's sub-body's, and
/// each forwarding identity. A column `prepare` states as instructions
/// (exit sets, chains, cancel blocks, tail calls) must be empty. A
/// checker's body has none. O(the rows).
fn owned_rows(k: &Body, out: &mut Body, map: &Moved<'_>, sub: SubId) -> Result<(), String> {
    if !(k.exit_drops.is_empty()
        && k.exit_tree.is_empty()
        && k.exits.is_empty()
        && k.exit_empty.is_empty()
        && k.cancel.is_empty()
        && k.tail_calls.is_empty())
    {
        return Err("an owned copy whose boundary is not stated".into());
    }
    if !k.storage.is_empty() {
        for &(s, l, st) in &k.storage {
            // A copy of an owned body has one sub-body (`owned::prepare`).
            if s.raw() != 0 || st == crate::ir::Storage::Slot && sub.raw() != 0 {
                return Err(format!(
                    "a copied local ${} stored {} out of its frame",
                    l.raw(),
                    st.name()
                ));
            }
            let l = LocalId::from_raw(relocated_local(l.raw(), map.lbase, map.environment));
            out.storage.push((sub, l, st));
        }
        out.storage.sort_stable_by_key(|r| (r.0.raw(), r.1.raw()));
    }
    if !k.forwarded_reads.is_empty() {
        let inst = |w: u32| {
            map.new_of
                .get(w as usize)
                .copied()
                .ok_or("a forwarding row out of range")
        };
        for &(value, read) in &k.forwarded_reads {
            out.forwarded_reads.push((inst(value)?, inst(read)?));
        }
        out.forwarded_reads.sort_stable();
    }
    Ok(())
}

fn relocated_local(local: u32, lbase: u32, environment: &[(u32, u32)]) -> u32 {
    environment
        .binary_search_by_key(&local, |&(copy, _)| copy)
        .map_or(local + lbase, |i| environment[i].1)
}

/// Appends site `r`'s rows to the renumbered caller, numbered as they will
/// stand once permuted: the `Store`s, the callee's instructions but its
/// root, the captured reads and their cleanup, the final `Break`, the
/// root, the `Scope`. Each `Return` becomes a `Break` to the root. Returns
/// the call's block, the `Scope`, and the members the block lists before
/// it.
fn copy_in(out: &mut Body, r: Ready) -> Result<(usize, u32, Vec<u32>), String> {
    let keep = r.kept();
    let Ready {
        c,
        mut k,
        params,
        refs,
        outer,
        base,
        environment,
        sub,
    } = r;
    let (m, np) = (k.len(), params.len());
    let args = out.record(out.data[c][1]).to_vec();
    // Pending rows describe declaration reference roles, before fits_call
    // changes their types to the counted arguments' kinds.
    let pending: Vec<_> = k
        .inlined
        .borrowed
        .iter()
        .copied()
        .filter(|&(_, argument)| argument == NONE)
        .collect();
    k.inlined.borrowed.retain(|&(_, argument)| argument != NONE);
    let root_at = base + u32_of(np + m + keep);
    let (start, lbase) = (out.len(), u32_of(out.local_ty.len()));
    let arguments: HashMap<_, _> = params
        .iter()
        .map(|&(local, argument)| (local, (argument, false)))
        .chain(
            refs.iter()
                .map(|&(local, argument, _)| (local, (argument, true))),
        )
        .collect();
    for (parameter, _) in pending {
        if let Some(&(argument, substituted)) = arguments.get(&parameter.raw()) {
            let local = if substituted {
                NONE
            } else {
                relocated_local(parameter.raw(), lbase, &environment)
            };
            out.inlined
                .borrowed
                .push((LocalId::from_raw(local), args[argument]));
        }
    }
    let label = u32_of(out.label_inst.len() + k.label_inst.len());
    let mut map = Moved {
        new_of: (0..m)
            .map(|j| {
                if j + 1 == m {
                    root_at
                } else {
                    base + u32_of(np + j)
                }
            })
            .collect(),
        xbase: u32_of(out.extra.len()),
        konst: u32_of(out.consts.len()),
        lbase,
        environment: &environment,
        lab: u32_of(out.label_inst.len()),
    };
    let root = start + np + m + keep;
    grow(out, root + 2);
    // The callee's records move whole, after the caller's.
    out.extra.extend_from_slice(&k.extra);
    let rows: Vec<(u32, u32)> = (0..m)
        .map(|j| {
            (
                u32_of(j),
                u32_of(if j + 1 == m { root } else { start + np + j }),
            )
        })
        .collect();
    copy_rows(&k, &rows, out, &mut map)?;
    SideRows::take(&mut k).copy(out, &mut map)?;
    owned_rows(&k, out, &map, sub)?;
    out.label_inst
        .extend(k.label_inst.iter().map(|&x| map.new_of[x as usize]));
    out.label_inst.push(root_at);
    for &(_, n) in &rows[..m - 1] {
        let n = n as usize;
        if out.tags[n] == Tag::Return {
            out.tags[n] = Tag::Break;
            out.data[n] = [label, out.data[n][0]];
        }
    }
    let refs: Vec<(u32, u32, Target)> = refs
        .into_iter()
        .map(|(local, arg, target)| {
            (
                relocated_local(local, lbase, &environment),
                args[arg],
                target,
            )
        })
        .collect();
    substitute_refs(out, start + np..start + np + m - 1, &refs)?;
    let syn = out.syn[c];
    let ty = out.ty[c];
    // The bindings stand right before the `Scope` in the call's block, so
    // an argument is consumed in the block that made it; the block also
    // lists the blocks the `Scope` runs, its cleanup suite and its root: a
    // child block stands in the block around its runner (`Topology::blk`).
    let scope = root_at + 1;
    let cleanup_root = if keep == 0 { root_at } else { root_at - 2 };
    let mut before: Vec<u32> = (0..np).map(|p| base + u32_of(p)).collect();
    before.extend((cleanup_root != root_at).then_some(cleanup_root));
    before.push(root_at);
    // The root's members: the callee's, then the final `Break`.
    let [members, tail] = out.data[root];
    let mut list = out.record(members).to_vec();
    list.push(root_at - 1);
    let rec = out.push_record(&list);
    let cleanup_start = base + u32_of(np + m - 1);
    let cleanup_members: Vec<u32> = (0..u32_of(keep.saturating_sub(1)))
        .map(|i| cleanup_start + i)
        .collect();
    let cleanup_record = out.push_record(&cleanup_members);
    let cleanups = out.push_record(&if keep == 0 {
        Vec::new()
    } else {
        vec![cleanup_root]
    });
    // The copy's own instructions name the callee's as their anchors
    // ([`Body::inlined`]), so a panic in the copy reports the callee's
    // frame, then the call's; one without a position keeps none, as in
    // the callee, and so reports its enclosing one. A copy that holds
    // copies of its own (a release build's, inlined bottom-up) brings their
    // rows after its own, each called at its anchor in the copy.
    let anchor = out.anchors[c];
    let first = out.inlined.frames.last().map_or(0, |e| e[0] + e[1]);
    // A sparse closure body retains enclosing-body source indices. Give
    // every referenced source row a dense virtual ID, instead of reserving
    // its entire enclosing body's address range for each call.
    let mut source_rows: Vec<u32> = if k.anchors.is_empty() {
        (0..u32_of(m)).collect()
    } else {
        k.anchors
            .iter()
            .copied()
            .chain(k.inlined.frames.iter().map(|f| f[3]))
            .filter(|&a| a != NONE && a & INLINED == 0)
            .collect()
    };
    source_rows.sort_stable();
    source_rows.dedup();
    if source_rows.is_empty() {
        source_rows.push(0);
    }
    let nested = first + u32_of(source_rows.len());
    let source_ids: HashMap<_, _> = source_rows
        .iter()
        .enumerate()
        .map(|(i, &a)| (a, u32_of(i)))
        .collect();
    let moved = |a: u32| match a {
        NONE => anchor,
        a if a & INLINED != 0 => INLINED | (nested + (a & !INLINED)),
        // Ruled out: the same anchor and call-site columns populated source_ids.
        a => INLINED | (first + source_ids[&a]),
    };
    push_frame(out, source_rows.iter().copied(), k.item.raw(), anchor);
    for &[f, len, callee, call] in &k.inlined.frames {
        out.inlined
            .frames
            .push([nested + f, len, callee, moved(call)]);
    }
    for &[at, source] in &k.inlined.origins {
        out.inlined.origins.push([nested + at, source]);
    }
    // Each row the copy adds takes the call's position; the callee's keep
    // theirs, or none.
    let mut put = |n: usize, row: Option<(Tag, [u32; 2], Ty)>, own: Option<usize>| {
        if let Some((tag, data, ty)) = row {
            out.tags[n] = tag;
            out.data[n] = data;
            out.ty[n] = ty;
        }
        let own = own.map(|j| (k.syn[j], moved(k.anchor(u32_of(j)))));
        out.syn[n] = match own {
            Some((NodeIdx::NONE, _)) => NodeIdx::NONE,
            _ => syn,
        };
        out.anchors[n] = own.map_or(anchor, |o| o.1);
    };
    for (p, &(l, a)) in params.iter().enumerate() {
        let data = [(l + lbase) | place::BARE_LOCAL, args[a]];
        put(start + p, Some((Tag::Store, data, Ty::VOID)), None);
    }
    for j in 0..m - 1 {
        put(start + np + j, None, Some(j));
    }
    let mut n = start + np + m - 1;
    for &(local, parent) in environment.iter().take(keep.saturating_sub(1)) {
        let data = [
            place::BARE_LOCAL | parent,
            crate::ir::ReadMode::Borrow as u32,
        ];
        put(n, Some((Tag::Read, data, k.local_ty[local as usize])), None);
        n += 1;
    }
    if keep != 0 {
        put(
            n,
            Some((Tag::Block, [cleanup_record, NONE], Ty::VOID)),
            None,
        );
        n += 1;
    }
    put(n, Some((Tag::Break, [label, tail], Ty::NEVER)), None);
    // The root takes the call's type, which its `Break`s carry.
    put(root, Some((Tag::Block, [rec, NONE], ty)), Some(m - 1));
    put(root + 1, Some((Tag::Scope, [root_at, cleanups], ty)), None);
    let sbase = out.strings.len() as u64;
    for l in 0..k.local_ty.len() {
        out.local_ty.push(k.local_ty[l]);
        out.local_name.push(k.local_name[l]);
        out.local_syn.push(syn);
        out.local_flags.push(k.local_flags[l] & !local_flags::PARAM);
    }
    for &(local, ..) in &refs {
        out.local_flags[local as usize] = 0;
    }
    for &(t, bits) in &k.consts {
        out.consts
            .push((t, if t == Ty::STRING { bits + sbase } else { bits }));
    }
    out.strings.append(&mut k.strings);
    // An instantiation's captures moved with it (`copy_rows`); the shared
    // cells' facts take rows of their own.
    for &(_, c) in &k.inlined.shared {
        let local = relocated_local(k.cap_local[c as usize].raw(), lbase, &environment);
        out.inlined.shared.push((sub, u32_of(out.cap_local.len())));
        out.cap_local.push(LocalId::from_raw(local));
        out.cap_mode.push(k.cap_mode[c as usize]);
    }
    out.inlined
        .captures
        .extend(k.inlined.captures.iter().map(|&(_, snapshot, creator)| {
            (
                sub,
                LocalId::from_raw(relocated_local(snapshot.raw(), lbase, &environment)),
                LocalId::from_raw(relocated_local(creator.raw(), lbase, &environment)),
            )
        }));
    Ok((outer, scope, before))
}

/// What a substituted reference parameter's places root at instead of
/// the parameter ([`substitute_refs`]).
#[derive(Clone, Debug)]
enum Target {
    /// The argument's evaluated reference, `[*%a ..]`.
    Value,
    /// A caller local that holds the argument's reference throughout
    /// ([`stable_local`]): `[*$r ..]` becomes `[*$p ..]`.
    Local(LocalId),
    /// The place a `Ref` argument takes: `[*$r ..]` becomes that place
    /// with the rest of the steps ([`plain_target`]).
    Place(crate::ir::Place),
}

/// The parameter `argument` reads whole, at its own type, when the body
/// never assigns or captures it: it holds that reference throughout, so a
/// place through the argument may name the parameter instead. A write the
/// copy makes through it then stays rooted at a local, as the writer's own
/// body roots it at its parameter.
/// Asked of the caller before its renumbering, while `argument` still
/// numbers its row.
fn stable_local(body: &Body, argument: u32) -> Option<LocalId> {
    stable_read(body, crate::ir::Ref(argument).as_inst()?.0 as usize)
}

/// [`stable_local`] of instruction `i`.
fn stable_read(body: &Body, i: usize) -> Option<LocalId> {
    let local = body.local_read(i)?;
    let flags = body.local_flags[local.idx()];
    (body.ty[i] == body.local_ty[local.idx()]
        && flags & local_flags::PARAM != 0
        && flags & (local_flags::ASSIGNED | local_flags::CAPTURED) == 0)
        .then_some(local)
}

/// The place reference argument `argument` names, when naming it again at
/// each of the copy's uses finds the same address the call's binding
/// would hold, and no run-time loan (spec `ref.excl.alias.untracked-path`)
/// starts at the call: a whole read of an unchanged parameter of a local
/// reference type (`local_ref`; [`stable_local`]) or its weakening
/// (`&mut T` to `&T`), whose places then name that parameter; or a `Ref`
/// of a local no closure captures, or through such an unchanged reference
/// parameter (`&mut self.items`), then fields, which the copy then names
/// itself. Neither root changes while the copy runs, the parameter's
/// referent stays put while it borrows it, and a field step moves nothing,
/// so the address holds. A `Ref` through another dereference, an element
/// or a payload, or of a variable a closure shares, may cross a pointer or
/// move: the checker made it a run-time loan site (`sites`,
/// [`loan_sites`]), and it keeps its loan and its binding. Asked of the
/// caller before its renumbering.
///
/// cost: O(1) words plus one step per projection of the argument's place.
fn plain_target(
    body: &Body,
    argument: u32,
    local_ref: &dyn Fn(Ty) -> bool,
    sites: &[bool],
) -> Option<Target> {
    use crate::ir::{Coercion, PlaceRoot, Proj};
    let unchanged = |i: usize| {
        stable_read(body, i)
            .filter(|l| local_ref(body.local_ty[l.idx()]))
            .map(Target::Local)
    };
    let i = crate::ir::Ref(argument).as_inst()?.0 as usize;
    match body.tags[i] {
        Tag::Read => unchanged(i),
        Tag::Coerce if body.record(body.data[i][1]).first() == Some(&(Coercion::Weaken as u32)) => {
            unchanged(crate::ir::Ref(body.data[i][0]).as_inst()?.0 as usize)
        }
        Tag::Ref if !sites.get(i).copied().unwrap_or(false) => {
            let place = body.decode_place(body.data[i][0])?;
            let PlaceRoot::Local(l) = place.root else {
                return None;
            };
            let captured = local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED;
            let flags = body.local_flags[l.idx()];
            work!(1 + place.proj.len());
            let fields = |steps: &[Proj]| steps.iter().all(|s| matches!(s, Proj::Field(_)));
            let named = match place.proj.split_first() {
                // Through an unchanged reference parameter, whose referent
                // holds still while the parameter borrows it.
                Some((Proj::Deref, rest)) => {
                    flags & local_flags::PARAM != 0
                        && flags & (local_flags::ASSIGNED | captured) == 0
                        && local_ref(body.local_ty[l.idx()])
                        && fields(rest)
                }
                _ => flags & captured == 0 && fields(&place.proj),
            };
            named.then_some(Target::Place(place))
        }
        _ => None,
    }
}

/// The reference parameters of `copy`, the callee of call `call` in
/// `caller` (bit k: parameter k), that may name their argument's place
/// directly ([`Site::places`]), as rustc's MIR inliner reuses a plain
/// argument and its reference propagation replaces `*_r` by the place
/// `_r = &mut place` took. Both the parameter and its argument are local
/// references (`local_ref`); the argument is a [`plain_target`]; and the
/// copy uses the parameter only through a leading dereference, or by a
/// whole read nothing uses: never whole otherwise, so it never stores,
/// passes on, returns or reassigns the reference, and takes no address of
/// it, and no closure captures it. A parameter used whole keeps its
/// binding. `sites` are the caller's [`loan_sites`].
///
/// cost: one pass over the copy's instructions, one O(1) check of each
/// place operand's root and first step, and one [`plain_target`] per
/// parameter: linear in the copy and the arguments' places.
#[must_use]
pub fn place_params(
    caller: &Body,
    call: usize,
    copy: &Body,
    local_ref: &dyn Fn(Ty) -> bool,
    sites: &[bool],
) -> u64 {
    let args = arguments(caller, call);
    let params = crate::own::params(copy);
    let mut ordinal = vec![NONE; copy.local_ty.len()];
    let mut mask = 0u64;
    work!(copy.local_ty.len());
    for (k, (&local, &argument)) in params.iter().zip(args).enumerate().take(64) {
        work!(1);
        let l = local as usize;
        let flags = copy.local_flags[l];
        if flags & (local_flags::ASSIGNED | local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED)
            == 0
            && local_ref(copy.local_ty[l])
            && caller.value_ty(argument).is_some_and(local_ref)
            && plain_target(caller, argument, local_ref, sites).is_some()
        {
            mask |= 1 << k;
            ordinal[l] = u32_of(k);
        }
    }
    if mask == 0 {
        return 0;
    }
    // A whole read nothing uses passes the reference nowhere: the argument
    // of a call the copy itself copied with this reference in place.
    let mut used = vec![false; copy.len()];
    for i in 0..copy.len() {
        slots(copy, i, |_, value, word| {
            work!(1);
            if matches!(word, Word::Value(_) | Word::Provider | Word::ProviderRef)
                && let Some(v) = crate::ir::Ref(value).as_inst()
                && let Some(u) = used.get_mut(v.0 as usize)
            {
                *u = true;
            }
        });
    }
    for i in 0..copy.len() {
        work!(1);
        let (a, b) = copy.tags[i].operands();
        for (x, op) in [a, b].into_iter().enumerate() {
            if op != Op::Place {
                continue;
            }
            work!(1);
            let view = copy.view(copy.data[i][x]);
            let Some(k) = view
                .local()
                .map(|l| ordinal[l as usize])
                .filter(|&k| k != NONE)
            else {
                continue;
            };
            let unused = copy.tags[i] == Tag::Read
                && !used[i]
                && copy.data[i][1] != crate::ir::ReadMode::Move as u32;
            if view.whole() && !unused
                || !view.whole() && view.steps(copy).next() != Some(crate::ir::Proj::Deref)
            {
                mask &= !(1 << k);
            }
        }
    }
    mask
}

/// The instructions of `b` a `LoanBegin` names: its run-time loan sites
/// (`crate::own::loans`), each a `Ref` or lent argument the checker found
/// may cross a pointer (spec `ref.excl.alias.call-loan`).
///
/// cost: one pass over the instructions.
#[must_use]
pub fn loan_sites(b: &Body) -> Vec<bool> {
    let mut sites = vec![false; b.len()];
    for i in 0..b.len() {
        work!(1);
        if b.tags[i] == Tag::LoanBegin
            && let Some(site) = sites.get_mut(b.data[i][0] as usize)
        {
            *site = true;
        }
    }
    sites
}

/// The reader proof permits only reads through a reference parameter,
/// including a whole read used as a match scrutinee. Substitute the
/// caller's evaluated reference in the copied rows `rows`, so the argument
/// is neither duplicated nor mistaken for a callee value; a place through
/// a parameter with a [`Target::Place`] becomes that place, as written.
fn substitute_refs(
    body: &mut Body,
    rows: std::ops::Range<usize>,
    refs: &[(u32, u32, Target)],
) -> Result<(), String> {
    use crate::ir::{PlaceRoot, Proj};
    if refs.is_empty() {
        return Ok(());
    }
    for i in rows {
        let ops = body.tags[i].operands();
        for (x, op) in [ops.0, ops.1].into_iter().enumerate() {
            if op != Op::Place {
                continue;
            }
            let Some(mut place) = body.decode_place(body.data[i][x]) else {
                return Err("a reader with a malformed place".to_owned());
            };
            let PlaceRoot::Local(local) = place.root else {
                continue;
            };
            let Some((_, argument, target)) = refs.iter().find(|r| r.0 == local.raw()) else {
                continue;
            };
            if place.proj.is_empty() {
                if body.tags[i] != Tag::Read {
                    return Err("a reader that changes its reference binding".to_owned());
                }
                let identity = body.push_record(&[crate::ir::Coercion::Identity as u32, NONE]);
                body.tags[i] = Tag::Coerce;
                body.data[i] = [*argument, identity];
                continue;
            }
            match target {
                Target::Place(named) if place.proj[0] == Proj::Deref => {
                    let mut proj = named.proj.clone();
                    proj.extend_from_slice(&place.proj[1..]);
                    place = crate::ir::Place {
                        root: named.root,
                        proj,
                    };
                }
                Target::Local(l) => place.root = PlaceRoot::Local(*l),
                Target::Place(_) | Target::Value => {
                    place.root = PlaceRoot::Value(crate::ir::Ref(*argument));
                }
            }
            body.data[i][x] = match (place.root, place.words()) {
                (_, Some(words)) => body.push_record(&words),
                (PlaceRoot::Local(l), None) => place::BARE_LOCAL | l.raw(),
                // ruled out: only a bare local lacks words.
                _ => return Err("a substituted place with no words".to_owned()),
            };
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_types::{Ty, TyList};

    use super::{
        Chosen, Site, copyable, inlinable, inline_calls, known_call, leaf, plain_call, rechoose,
        u32_of,
    };
    use crate::ir::{
        Body, BodyKind, Callee, ChoiceKind, Op, Place, PlaceRoot, Proj, Providers, ReadMode, Ref,
        Tag, TirBuilder, local_flags, map_body_types, verify, verify_owned,
    };
    use crate::own::OwnScratch;
    use crate::own::tests::{Cx, show};

    const N: NodeIdx = NodeIdx::from_raw(1);

    /// Copies one call, as [`inline_calls`] does for each of a body's.
    fn inline_call(b: &mut Body, call: usize, copy: Body) -> Result<(), String> {
        match inline_calls(
            b,
            vec![Site {
                call,
                copy,
                by_value: 0,
                by_ref: 0,
                places: 0,
                callee: false,
            }],
        )?[..]
        {
            [true] => Ok(()),
            _ => Err("skipped".into()),
        }
    }
    /// The callee's type parameter, which the call substitutes by `string`.
    const T: Ty = Ty(1_000_001);

    #[test]
    fn a_read_through_copy_uses_its_evaluated_reference_without_a_binding() {
        let pool = hd_types::InternPool::default();
        let reference = pool.intern_ty(&hd_types::TyData::Ref {
            inner: Ty::I32,
            mutable: false,
            counted: false,
        });
        let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
        let block = b.open_block();
        let parameter = b.local(reference, Symbol::from_raw(0), local_flags::PARAM, N);
        let place = b.place(&Place {
            root: PlaceRoot::Local(parameter),
            proj: vec![Proj::Deref],
        });
        let value = b.emit(Tag::Read, place, ReadMode::Use as u32, Ty::I32, N);
        let root = b.close_block(block, Some(value), Ty::I32, N);
        let copy = b.finish(root, &[]).expect("reader verifies");
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let block = b.open_block();
        let argument = b.call(&item(7), &[], Providers::None, reference, N);
        let call = b.call(&item(3), &[argument], Providers::None, Ty::I32, N);
        let root = b.close_block(block, Some(call), Ty::I32, N);
        let mut body = b.finish(root, &[]).expect("caller verifies");
        assert_eq!(
            inline_calls(
                &mut body,
                vec![Site {
                    call: call.0 as usize,
                    copy,
                    by_value: 0,
                    by_ref: 1,
                    places: 0,
                    callee: false,
                }]
            ),
            Ok(vec![true])
        );
        assert_eq!(body.tags.iter().filter(|&&t| t == Tag::Store).count(), 0);
        assert_eq!(
            (0..body.len())
                .filter(|&i| plain_call(&body, i) == Some(item(7)))
                .count(),
            1
        );
        let read = (0..body.len())
            .find(|&i| body.tags[i] == Tag::Read)
            .expect("the dereference");
        assert_eq!(
            body.decode_place(body.data[read][0]),
            Some(Place {
                root: PlaceRoot::Value(argument),
                proj: vec![Proj::Deref],
            })
        );
        body.anchors.clear();
        assert_eq!(verify(&body), []);
    }

    #[test]
    fn provider_keys_keep_their_type_when_the_copy_moves_its_records() -> Result<(), String> {
        let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
        let block = b.open_block();
        let record = b.words_record(&[T.0]);
        let value = b.emit(Tag::ProviderGet, record, crate::ir::NONE, Ty::I32, N);
        let root = b.close_block(block, Some(value), Ty::I32, N);
        let copy = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
        assert!(copyable(&copy));
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let block = b.open_block();
        // The caller already owns extra records with unrelated numeric words.
        b.words_record(&[0x8000_0000]);
        let call = b.call(&item(3), &[], Providers::None, Ty::I32, N);
        let root = b.close_block(block, Some(call), Ty::I32, N);
        let mut body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
        inline_call(&mut body, call.0 as usize, copy)?;
        let keys: Vec<_> = (0..body.len())
            .filter(|&i| body.tags[i] == Tag::ProviderGet)
            .map(|i| body.record(body.data[i][0]))
            .collect();
        assert_eq!(keys, [&[T.0][..]]);
        // The raw verifier precedes ownership and its source-anchor rows.
        body.anchors.clear();
        assert_eq!(verify(&body), []);
        Ok(())
    }

    /// `fn f(x: T) -> T { loop { if true { return x } break }; "s" }`:
    /// a loop, a `return` inside it, a constant and a string.
    fn callee() -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
        let blk = b.open_block();
        let x = b.local(T, Symbol::from_raw(0), local_flags::PARAM, N);
        let lp = b.open_loop();
        let body = b.open_block();
        let yes = b.const_value(Ty::BOOL, 1);
        let then = b.open_block();
        let v = b.get(x, crate::ir::ReadMode::Copy, T, N);
        let ret = b.emit(Tag::Return, v.0, crate::ir::NONE, Ty::NEVER, N);
        let then = b.close_block(then, Some(ret), Ty::NEVER, N);
        let other = b.open_block();
        let other = b.close_block(other, None, Ty::VOID, N);
        let arms = b.refs_record(&[then, other]);
        b.emit(Tag::If, yes.0, arms, Ty::VOID, N);
        b.emit(Tag::Break, lp.0.raw(), crate::ir::NONE, Ty::NEVER, N);
        let body = b.close_block(body, None, Ty::VOID, N);
        b.close_loop(lp, body, Ty::VOID, N);
        let s = b.const_str("s");
        let root = b.close_block(blk, Some(s), T, N);
        let mut c = b.finish(root, &[]).expect("callee verifies");
        map_body_types(&mut c, &|t| if t == T { Ty::STRING } else { t }, &|l| l);
        c
    }

    /// `g() { 9(3(7())) }`, with call 3 inlined.
    fn caller() -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let s = b.const_str("caller");
        let item = |d| Callee::Item {
            def: DefId::from_raw(d),
            targs: TyList::EMPTY,
        };
        let a = b.call(&item(7), &[s], Providers::None, Ty::STRING, N);
        let r = b.call(&item(3), &[a], Providers::None, Ty::STRING, N);
        b.call(&item(9), &[r], Providers::None, Ty::VOID, N);
        let root = b.close_block(blk, None, Ty::VOID, N);
        b.finish(root, &[]).expect("caller verifies")
    }

    /// The copy binds the parameter with a `Store` in the call's block,
    /// turns the `return` into a `Break` to its root block, which a `Scope`
    /// owns in the call's place, and keeps the caller's constants apart
    /// from its own. The ownership passes then move the argument into the
    /// parameter, move the parameter out at the `return`, and drop it after
    /// the `Scope` on the path that breaks the loop.
    #[test]
    fn a_call_becomes_its_callee_bound_and_breaking_to_its_block() {
        let mut b = caller();
        let c = callee();
        let rows = c.len();
        assert!(inlinable(&c, rows, &super::EachRow) && !inlinable(&c, rows - 1, &super::EachRow));
        assert!(leaf(&c) && !leaf(&b));
        let item = Callee::Item {
            def: DefId::from_raw(3),
            targs: TyList::EMPTY,
        };
        assert_eq!(plain_call(&b, 1), Some(item));
        inline_call(&mut b, 1, c).expect("inlines");
        // Anchors are the driver's, which the checker's TIR has none of.
        let mut v = b.clone();
        v.anchors.clear();
        assert_eq!(verify(&v), []);
        // The binding, the `Break` and the `Scope` stand for the call; the
        // callee's instructions for themselves, called at anchor 1.
        let i = |j| crate::ir::INLINED | j;
        assert_eq!(
            b.anchors,
            [
                0,
                1,
                i(0),
                i(1),
                i(2),
                i(3),
                i(4),
                i(5),
                i(6),
                i(7),
                1,
                i(8),
                1,
                2,
                3
            ]
        );
        assert_eq!(b.inlined_frame(i(4)), Some((DefId::from_raw(3), 4, 1)));
        assert_eq!(b.inlined_frame(1), None);
        let k = b.consts.len() - 1;
        let s = b.consts[k];
        assert_eq!((s.0, s.1, &*b.strings[1]), (Ty::STRING, 1, "s"));
        let root = b.label_inst[1];
        assert_eq!(
            (b.tags[12], root, b.data[root as usize][1]),
            (Tag::Scope, 11, crate::ir::NONE)
        );
        assert_eq!(
            (b.tags[10], b.data[10]),
            (Tag::Break, [1, Ref::konst(u32_of(k)).0])
        );
        crate::own::test_cx::run(&mut b, &Cx, &mut OwnScratch::default()).expect("passes");
        assert_eq!(verify_owned(&b, &Cx), []);
        assert_eq!(
            show(&b),
            "%0 Call\n%1 Store [$0] %0\n%2 Read move [$0]\n%3 Break %2\n\
             %4 Block [%2 %3] -> %3\n%5 Block []\n%6 If\n%7 Break\n\
             %8 Block [%4 %5 %6 %7]\n%9 Loop\n%10 Break\n%11 Block [%8 %9 %10]\n\
             %12 Scope\n%13 Drop [$0]\n%14 Call %12\n\
             %15 Block [%0 %1 %11 %12 %13 %14]\n"
        );
    }

    /// `fn m(x: string) -> string { 3(x) }`, as callee 5.
    fn middle() -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(5), BodyKind::Fn);
        let blk = b.open_block();
        let x = b.local(Ty::STRING, Symbol::from_raw(0), local_flags::PARAM, N);
        let v = b.get(x, crate::ir::ReadMode::Copy, Ty::STRING, N);
        let r = b.call(&item(3), &[v], Providers::None, Ty::STRING, N);
        let root = b.close_block(blk, Some(r), Ty::STRING, N);
        b.finish(root, &[]).expect("middle verifies")
    }

    /// A copy that holds a copy (a release build inlines bottom-up) brings
    /// its row after its own, called at an anchor inside it: a frame in the
    /// inner copy names callee 3, then callee 5, then the caller's call.
    #[test]
    fn a_copy_inside_a_copy_is_called_from_its_outer_copy() {
        let mut m = middle();
        let call = (0..m.len()).find(|&i| m.tags[i] == Tag::Call);
        inline_call(&mut m, call.expect("the call of 3"), callee()).expect("inlines 3");
        assert!(leaf(&m));
        let mut b = caller();
        inline_call(&mut b, 1, m).expect("inlines 5");
        let [outer, inner] = b.inlined.frames[..] else {
            panic!("two rows: {:?}", b.inlined.frames);
        };
        assert_eq!((outer[2], outer[3]), (5, 1));
        let i = crate::ir::INLINED;
        assert_eq!(inner[2], 3);
        assert!(inner[3] & i != 0 && (inner[3] & !i) < inner[0]);
        let deepest = (0..b.len())
            .map(|k| b.anchors[k])
            .find(|&a| a & i != 0 && (a & !i) >= inner[0])
            .expect("an instruction of the inner copy");
        let (callee, _, at) = b.inlined_frame(deepest).expect("inner frame");
        let (outer_callee, _, call) = b.inlined_frame(at).expect("outer frame");
        assert_eq!((callee.raw(), outer_callee.raw(), call), (3, 5, 1));
        crate::own::test_cx::run(&mut b, &Cx, &mut OwnScratch::default()).expect("passes");
        assert_eq!(verify_owned(&b, &Cx), []);
    }

    /// `g() { r = 3(7("caller")); if true { 9(3(r)) } }`: two calls of
    /// callee 3 in two blocks, the second taking the first's result.
    fn two_calls() -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let s = b.const_str("caller");
        let a = b.call(&item(7), &[s], Providers::None, Ty::STRING, N);
        let r = b.call(&item(3), &[a], Providers::None, Ty::STRING, N);
        let yes = b.const_value(Ty::BOOL, 1);
        let then = b.open_block();
        let r2 = b.call(&item(3), &[r], Providers::None, Ty::STRING, N);
        b.call(&item(9), &[r2], Providers::None, Ty::VOID, N);
        let then = b.close_block(then, None, Ty::VOID, N);
        let other = b.open_block();
        let other = b.close_block(other, None, Ty::VOID, N);
        let arms = b.refs_record(&[then, other]);
        b.emit(Tag::If, yes.0, arms, Ty::VOID, N);
        let root = b.close_block(blk, None, Ty::VOID, N);
        b.finish(root, &[]).expect("caller verifies")
    }

    /// One rebuild for all of `b`'s calls of callee 3 gives the body a
    /// rebuild per call gives, the latest call first.
    fn one_splice_equals_one_per_copy(b: Body, copy: &dyn Fn() -> Body) -> Body {
        let calls: Vec<usize> = (0..b.len())
            .rev()
            .filter(|&i| plain_call(&b, i) == Some(item(3)))
            .collect();
        let site = |call| Site {
            call,
            copy: copy(),
            by_value: 0,
            by_ref: 0,
            places: 0,
            callee: false,
        };
        let mut one = b.clone();
        let sites = calls.iter().map(|&c| site(c)).collect();
        assert_eq!(inline_calls(&mut one, sites), Ok(vec![true, true]));
        let mut each = b;
        for &c in &calls {
            assert_eq!(inline_calls(&mut each, vec![site(c)]), Ok(vec![true]));
        }
        // The records may lie in `extra` in another order, and one per copy
        // leaves the block records it replaced behind; every record in use
        // is the same. Each is compared at its place in use order.
        let live = |b: &Body| {
            let mut v = b.clone();
            v.extra.clear();
            for i in 0..b.len() {
                let (oa, ob) = b.tags[i].operands();
                for (k, (w, op)) in b.data[i].into_iter().zip([oa, ob]).enumerate() {
                    let rec = matches!(op, Op::Values | Op::Blocks | Op::Record)
                        || (op == Op::Place && w & crate::ir::place::BARE_LOCAL == 0);
                    if rec && w != crate::ir::NONE {
                        v.data[i][k] = u32_of(v.extra.len());
                        v.extra.extend_from_slice(b.record(w));
                    }
                }
            }
            v
        };
        assert_eq!(live(&one), live(&each));
        one
    }

    #[test]
    fn one_splice_for_all_copies_equals_one_per_copy() {
        let mut b = one_splice_equals_one_per_copy(two_calls(), &callee);
        crate::own::test_cx::run(&mut b, &Cx, &mut OwnScratch::default()).expect("passes");
        assert_eq!(verify_owned(&b, &Cx), []);
        // `x = 7(); 3(x.1, "q"); 3(x.1, "q")`: each copy binds `p` and `q`
        // and stores `p`; the later call's copy, appended first, has the
        // lower locals.
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let x = b.local(LIST, Symbol::from_raw(0), 0, N);
        let made = b.call(&item(7), &[], Providers::None, LIST, N);
        b.set(x, made, N);
        for _ in 0..2 {
            let w = b.place(&Place {
                root: PlaceRoot::Local(x),
                proj: vec![Proj::Field(1)],
            });
            let a = b.emit(Tag::Read, w, ReadMode::Use as u32, LIST, N);
            let q = b.const_str("q");
            b.call(&item(3), &[a, q], Providers::None, Ty::VOID, N);
        }
        let root = b.close_block(blk, None, Ty::VOID, N);
        let b = b.finish(root, &[]).expect("caller verifies");
        let b = one_splice_equals_one_per_copy(b, &|| changer(true));
        let stores = (0..b.len()).filter(|&i| b.tags[i] == Tag::Store);
        let places: Vec<_> = stores
            .filter_map(|i| b.decode_place(b.data[i][0]).map(|p| p.to_string()))
            .collect();
        assert_eq!(
            places,
            ["[$0]", "[$3]", "[$4]", "[$3]", "[$1]", "[$2]", "[$1]"]
        );
    }

    /// The test context's list type ([`crate::own::tests::Cx`]).
    const LIST: Ty = Ty(1_000_000);

    fn item(d: u32) -> Callee {
        Callee::Item {
            def: DefId::from_raw(d),
            targs: TyList::EMPTY,
        }
    }

    /// `f(p: LIST, q: string) { 8(p.0); p = 7() }`, as callee 3, without
    /// the store unless `store`.
    fn changer(store: bool) -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
        let blk = b.open_block();
        let p = b.local(LIST, Symbol::from_raw(0), local_flags::PARAM, N);
        b.local(Ty::STRING, Symbol::from_raw(1), local_flags::PARAM, N);
        let w = b.place(&Place {
            root: PlaceRoot::Local(p),
            proj: vec![Proj::Field(0)],
        });
        let v = b.emit(Tag::Read, w, ReadMode::Use as u32, LIST, N);
        b.call(&item(8), &[v], Providers::None, Ty::VOID, N);
        if store {
            let made = b.call(&item(7), &[], Providers::None, LIST, N);
            b.set(p, made, N);
        }
        let root = b.close_block(blk, None, Ty::VOID, N);
        b.finish(root, &[]).expect("callee verifies")
    }

    /// A `Bound` call at a receiver substitution made concrete is chosen
    /// again as the impl or builtin `pick` names; one `pick` refuses stays
    /// a `Bound`.
    #[test]
    fn a_concrete_bound_call_is_chosen_again_as_an_impl_or_a_builtin() {
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let at = |self_ty| Callee::TraitMethod {
            trait_: DefId::from_raw(5),
            method: DefId::from_raw(6),
            self_ty,
            targs: TyList::EMPTY,
            choice: (ChoiceKind::Bound, 0),
        };
        let s = b.const_str("s");
        b.call(&at(Ty::STRING), &[s], Providers::None, Ty::VOID, N);
        b.call(&at(T), &[s], Providers::None, Ty::VOID, N);
        b.call(&at(Ty::I32), &[s], Providers::None, Ty::VOID, N);
        let root = b.close_block(blk, None, Ty::VOID, N);
        let mut b = b.finish(root, &[]).expect("verifies");
        rechoose(&mut b, &|_, t, _| match t {
            Ty::STRING => Some(Chosen::Impl(DefId::from_raw(7))),
            Ty::I32 => Some(Chosen::Builtin(3)),
            _ => None,
        });
        let choice = |i| match plain_call(&b, i) {
            Some(Callee::TraitMethod { choice, .. }) => choice,
            c => panic!("{c:?}"),
        };
        assert_eq!(choice(0), (ChoiceKind::Impl, 7));
        assert_eq!(choice(1), (ChoiceKind::Bound, 0));
        assert_eq!(choice(2), (ChoiceKind::Builtin, 3));
        assert_eq!(verify(&b), []);
    }

    #[test]
    fn switches_are_copyable() {
        let make = |tag, data, extra| {
            let mut body = Body::new(DefId::from_raw(1), BodyKind::Fn);
            body.tags = vec![tag, Tag::Block];
            body.data = vec![data, [crate::ir::NONE, crate::ir::NONE]];
            body.ty = vec![Ty::VOID, Ty::VOID];
            body.syn = vec![N, N];
            body.extra = extra;
            body.sub_root = vec![1];
            body
        };
        let switch = make(Tag::SwitchInt, [0, 0], vec![1, 1]);
        assert!(copyable(&switch));
    }

    #[test]
    fn copies_switch_callees() {
        let copies = |copy: Body, tag| {
            let mut body = caller();
            inline_call(&mut body, 1, copy).expect("inlines");
            assert!(body.tags.contains(&tag));
            body.anchors.clear();
            assert_eq!(verify(&body), []);
        };

        let mut switch = callee();
        let at = switch
            .tags
            .iter()
            .position(|tag| *tag == Tag::If)
            .expect("callee has an if");
        let arms = switch.record(switch.data[at][1]);
        let (yes, no) = (arms[0], arms[1]);
        let cases = switch.push_record(&[1, yes, no]);
        switch.tags[at] = Tag::SwitchInt;
        switch.data[at][1] = cases;
        copies(switch, Tag::SwitchInt);
    }

    #[test]
    fn a_decorated_call_can_copy_an_omitted_default_argument() {
        let mut body = caller();
        body.tags[0] = Tag::DefaultCall;
        assert_eq!(known_call(&body, 1), Some(item(3)));
        assert_eq!(plain_call(&body, 1), None);
        inline_call(&mut body, 1, callee()).expect("decorated call inlines");
    }

    #[test]
    fn a_default_copy_keeps_argument_evaluation_and_binds_only_used_parameters() {
        for entries in [4u32, 65, 1000] {
            let mut default = TirBuilder::new(DefId::from_raw(3), BodyKind::Default);
            let block = default.open_block();
            let mut last = None;
            for k in 0..entries {
                last = Some(default.local(Ty::STRING, Symbol::from_raw(k), local_flags::PARAM, N));
            }
            let tail = default.get(
                last.expect("at least four parameters"),
                crate::ir::ReadMode::Copy,
                Ty::STRING,
                N,
            );
            let root = default.close_block(block, Some(tail), Ty::STRING, N);
            let copy = default.finish(root, &[]).expect("default verifies");
            assert!(copyable(&copy));

            let mut caller = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let block = caller.open_block();
            let text = caller.const_str("earlier");
            let effect = caller.call(&item(7), &[], Providers::None, Ty::STRING, N);
            let target = caller.refs_record(&[Ref(3), Ref(TyList::EMPTY.0)]);
            let mut args = vec![text; entries as usize];
            *args.last_mut().expect("at least four arguments") = effect;
            let earlier = caller.call_args_record(&args, Providers::None);
            let call = caller.emit(Tag::DefaultCall, target, earlier, Ty::STRING, N);
            let root = caller.close_block(block, Some(call), Ty::STRING, N);
            let mut body = caller.finish(root, &[]).expect("caller verifies");
            assert_eq!(known_call(&body, call.0 as usize), Some(item(3)));
            inline_call(&mut body, call.0 as usize, copy).expect("default inlines");
            assert!(!body.tags.contains(&Tag::DefaultCall));
            assert_eq!(
                body.tags.iter().filter(|&&tag| tag == Tag::Store).count(),
                1
            );
            assert_eq!(body.tags.iter().filter(|&&tag| tag == Tag::Call).count(), 1);
            body.anchors.clear();
            assert_eq!(verify(&body), []);
        }
    }

    /// How `put` reads its reference whole.
    #[derive(Clone, Copy)]
    enum Whole {
        No,
        /// Passed on to `item(9)`.
        Passed,
        /// Read for nothing, as a copied call's argument is.
        Unused,
    }

    /// `fn put(r: &mut i32, v: i32) -> void` storing `v` through `r` on
    /// `rows` rows, then reading `r` whole as `whole` says. `r` takes
    /// `flags` too.
    fn writer(reference: Ty, whole: Whole, flags: u16, rows: usize) -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
        let block = b.open_block();
        let r = b.local(
            reference,
            Symbol::from_raw(0),
            local_flags::PARAM | flags,
            N,
        );
        let v = b.local(Ty::I32, Symbol::from_raw(1), local_flags::PARAM, N);
        let through = b.place(&Place {
            root: PlaceRoot::Local(r),
            proj: vec![Proj::Deref],
        });
        for _ in 0..rows {
            let value = b.get(v, crate::ir::ReadMode::Copy, Ty::I32, N);
            b.emit(Tag::Store, through, value.0, Ty::VOID, N);
        }
        match whole {
            Whole::No => {}
            Whole::Passed => {
                let it = b.get(r, crate::ir::ReadMode::Copy, reference, N);
                b.call(&item(9), &[it], Providers::None, Ty::VOID, N);
            }
            Whole::Unused => {
                b.get(r, crate::ir::ReadMode::Copy, reference, N);
            }
        }
        let root = b.close_block(block, None, Ty::VOID, N);
        b.finish(root, &[]).expect("writer verifies")
    }

    /// What a caller passes `put` for its reference.
    enum Arg {
        /// Its own parameter of the argument's type, with these flags.
        Param(u16),
        /// A `Ref` of a local `i32` with these flags and steps, under a
        /// `LoanBegin` with `site`.
        Local(u16, Vec<Proj>, bool),
        /// A `Ref` through its own parameter of this type and these flags:
        /// a dereference, then these steps (`&mut self.items`).
        Through(Ty, u16, Vec<Proj>),
    }

    /// A caller of `put` passing `arg` and `1`, and the call.
    fn writer_caller(reference: Ty, arg: Arg) -> (Body, usize) {
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let block = b.open_block();
        let argument = match arg {
            Arg::Param(flags) => {
                let p = b.local(
                    reference,
                    Symbol::from_raw(2),
                    local_flags::PARAM | flags,
                    N,
                );
                b.get(p, crate::ir::ReadMode::Copy, reference, N)
            }
            Arg::Local(flags, proj, site) => {
                let x = b.local(Ty::I32, Symbol::from_raw(2), flags, N);
                let zero = b.const_value(Ty::I32, 0);
                b.set(x, zero, N);
                let place = b.place(&Place {
                    root: PlaceRoot::Local(x),
                    proj,
                });
                let word = crate::ir::ref_word::LOCAL | crate::ir::ref_word::MUT;
                let made = b.emit(Tag::Ref, place, word, reference, N);
                if site {
                    b.emit(Tag::LoanBegin, made.0, 0, Ty::VOID, N);
                }
                made
            }
            Arg::Through(outer, flags, rest) => {
                let p = b.local(outer, Symbol::from_raw(2), local_flags::PARAM | flags, N);
                // `%0`, the reference the place goes through.
                b.get(p, crate::ir::ReadMode::Copy, outer, N);
                let mut proj = vec![Proj::Deref];
                proj.extend(rest);
                let place = b.place(&Place {
                    root: PlaceRoot::Local(p),
                    proj,
                });
                let word = crate::ir::ref_word::LOCAL | crate::ir::ref_word::MUT;
                b.emit(Tag::Ref, place, word, reference, N)
            }
        };
        let one = b.const_value(Ty::I32, 1);
        let call = b.call(&item(3), &[argument, one], Providers::None, Ty::VOID, N);
        let root = b.close_block(block, None, Ty::VOID, N);
        (
            b.finish(root, &[]).expect("caller verifies"),
            call.0 as usize,
        )
    }

    fn local_ref(pool: &hd_types::InternPool) -> impl Fn(Ty) -> bool + '_ {
        |t| matches!(pool.get(t), hd_types::TyData::Ref { counted: false, .. })
    }

    fn mutable(pool: &hd_types::InternPool, counted: bool) -> Ty {
        pool.intern_ty(&hd_types::TyData::Ref {
            inner: Ty::I32,
            mutable: true,
            counted,
        })
    }

    /// The parameters `place_params` names in place for `put` with `arg`.
    fn named(pool: &hd_types::InternPool, copy: &Body, reference: Ty, arg: Arg) -> u64 {
        let (caller, call) = writer_caller(reference, arg);
        let sites = super::loan_sites(&caller);
        super::place_params(&caller, call, copy, &local_ref(pool), &sites)
    }

    /// The copy of `put` writes the caller's place itself when the
    /// argument names one that holds still: an unchanged parameter, or a
    /// local with fields. Each way the reference could stop naming that
    /// place keeps the binding.
    #[test]
    fn a_reference_parameter_names_its_arguments_place_only_while_it_holds() {
        let pool = hd_types::InternPool::default();
        let reference = mutable(&pool, false);
        let put = writer(reference, Whole::No, 0, 1);
        assert_eq!(named(&pool, &put, reference, Arg::Param(0)), 1);
        let local = Arg::Local(0, Vec::new(), false);
        assert_eq!(named(&pool, &put, reference, local), 1);
        // The caller reassigns its parameter: the reference may change.
        assert_eq!(
            named(&pool, &put, reference, Arg::Param(local_flags::ASSIGNED)),
            0
        );
        // A closure shares the local: its place is a cell.
        let captured = Arg::Local(local_flags::CAPTURED, Vec::new(), false);
        assert_eq!(named(&pool, &put, reference, captured), 0);
        // The checker made the `Ref` a run-time loan site.
        let site = Arg::Local(0, Vec::new(), true);
        assert_eq!(named(&pool, &put, reference, site), 0);
        // A dereference may cross a pointer.
        let deref = Arg::Local(0, vec![Proj::Deref], false);
        assert_eq!(named(&pool, &put, reference, deref), 0);
        // Through an unchanged reference parameter (`&mut self.items`):
        // its referent holds still while the parameter borrows it.
        let through = |flags, rest| Arg::Through(reference, flags, rest);
        assert_eq!(named(&pool, &put, reference, through(0, vec![])), 1);
        // Reassigned or shared, the parameter may name another referent;
        // past a second dereference the place may cross a pointer.
        for (flags, rest) in [
            (local_flags::ASSIGNED, vec![]),
            (local_flags::CAPTURED, vec![]),
            (0, vec![Proj::Deref]),
        ] {
            assert_eq!(named(&pool, &put, reference, through(flags, rest)), 0);
        }
        // Through a `*mut` parameter the `Ref` crosses its object.
        let pointer = Arg::Through(mutable(&pool, true), 0, vec![]);
        assert_eq!(named(&pool, &put, reference, pointer), 0);
        // A counted reference (`*mut T`) takes a run-time loan.
        let counted = mutable(&pool, true);
        let put_counted = writer(counted, Whole::No, 0, 1);
        assert_eq!(named(&pool, &put_counted, counted, Arg::Param(0)), 0);
        // The copy passes the reference on, reassigns it, or a closure
        // captures it.
        for (whole, flags) in [
            (Whole::Passed, 0),
            (Whole::No, local_flags::ASSIGNED),
            (Whole::No, local_flags::CAPTURED),
        ] {
            let put = writer(reference, whole, flags, 1);
            assert_eq!(named(&pool, &put, reference, Arg::Param(0)), 0);
        }
        // A whole read nothing uses passes it nowhere.
        let put = writer(reference, Whole::Unused, 0, 1);
        assert_eq!(named(&pool, &put, reference, Arg::Param(0)), 1);
    }

    /// Named in place, the copy's write goes to the caller's place, with
    /// no binding of the reference left, and the body verifies.
    #[test]
    fn a_reference_named_in_place_leaves_no_binding() {
        let pool = hd_types::InternPool::default();
        let reference = mutable(&pool, false);
        // The caller's one local, `p` or `x`; the copy's `r` and `v` follow.
        let (x, r, v) = (local(0), local(1), local(2));
        for (arg, write, writes) in [
            (Arg::Param(0), vec![Proj::Deref], 1),
            // `x`'s own initialization, then the copy's write.
            (Arg::Local(0, Vec::new(), false), vec![], 2),
            // The place through the parameter, then the copy's steps.
            (Arg::Through(reference, 0, Vec::new()), vec![Proj::Deref], 1),
        ] {
            let (mut body, call) = writer_caller(reference, arg);
            let put = writer(reference, Whole::No, 0, 1);
            let sites = super::loan_sites(&body);
            let places = super::place_params(&body, call, &put, &local_ref(&pool), &sites);
            assert_eq!(places, 1);
            let site = Site {
                call,
                copy: put,
                by_value: 0,
                by_ref: places,
                places,
                callee: false,
            };
            assert_eq!(inline_calls(&mut body, vec![site]), Ok(vec![true]));
            let stores: Vec<Place> = (0..body.len())
                .filter(|&i| body.tags[i] == Tag::Store)
                .filter_map(|i| body.decode_place(body.data[i][0]))
                .collect();
            let to = |root: hd_base::LocalId, proj: &[Proj]| {
                (stores.iter())
                    .filter(|p| p.root == PlaceRoot::Local(root) && p.proj == proj)
                    .count()
            };
            assert_eq!(to(x, &write), writes, "{stores:?}");
            assert_eq!(to(r, &[]), 0, "{stores:?}");
            assert_eq!(to(v, &[]), 1, "{stores:?}");
            body.anchors.clear();
            assert_eq!(verify(&body), []);
        }
    }

    fn local(l: usize) -> hd_base::LocalId {
        hd_base::LocalId::from_raw(u32_of(l))
    }

    /// The admission's work per copied row stays flat from 1,000 rows to
    /// 10,000: one look at each row and place, and at the argument's.
    #[test]
    fn place_params_cost_linear_work_at_width_10000() {
        let pool = hd_types::InternPool::default();
        let reference = mutable(&pool, false);
        // The argument a parameter, or a `Ref` through one.
        for through in [false, true] {
            let mut costs = Vec::new();
            for rows in [1000, 10_000] {
                let put = writer(reference, Whole::Unused, 0, rows);
                let arg = if through {
                    Arg::Through(reference, 0, Vec::new())
                } else {
                    Arg::Param(0)
                };
                let (caller, call) = writer_caller(reference, arg);
                crate::measurements::reset();
                let sites = super::loan_sites(&caller);
                let places = super::place_params(&caller, call, &put, &local_ref(&pool), &sites);
                let work = crate::measurements::total();
                assert_eq!(places, 1);
                assert!(
                    work <= 4 * (put.len() + caller.len() + put.local_ty.len()),
                    "work={work}"
                );
                costs.push(work);
            }
            assert!(costs[1] <= 11 * costs[0], "{costs:?}");
        }
    }
}
