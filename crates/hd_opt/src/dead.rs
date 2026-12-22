//! Dead code a fold leaves behind (#3007), on TIR before the ownership
//! passes: a value nothing uses whose computation has no effect, a store
//! into a local nothing reads, and a loan whose reference nothing else
//! uses. A decided tag test ([`crate::known_variant`]) leaves the place
//! read it tested, the loan that guarded the read, the `bool` its
//! `match` made and the locals that carried a reference to the place;
//! this pass deletes them, so a `&.Less` argument no longer keeps a
//! frame slot for `.Less`.
//!
//! The reference is LLVM's aggressive dead-code elimination over
//! `isInstructionTriviallyDead` (a worklist seeded with the values that
//! have no use, each deletion releasing its operands) together with its
//! dead-store elimination of a store to an alloca nothing loads
//! (`DSE`, `isRemovable`). hd differs in two ways:
//! - TIR locals are not SSA, so a local is dead when no place reads it,
//!   and its stores then go when the value each stores goes too: a store
//!   of a value that keeps living (a call's result) stays, so the value's
//!   end, and any `Drop` it runs, does not move earlier.
//! - Drops follow a value's last use, and the ownership passes place
//!   them after this pass. A read or loan whose root holds a `Drop` is
//!   such a use, as is a constructor or coercion of a type that holds
//!   one: deleting it would run the hook earlier, where a `Weak` the
//!   program still holds would already be gone. Those stay.
//! - A `Scope` is an expression whose block may hold statements. One
//!   whose block runs only reads, constructors, coercions, quiet calls,
//!   blocks and `Break`s to blocks inside it has no effect, and goes whole
//!   when its value is unused.
//! - An unused no-drop Scope/If/Match result is a dead PHI even when its
//!   computation has effects. Only its carried values go; the same worklist
//!   releases those operands while all control, suites and statements stay.
//!   Roots, live loan values and shared block results remain demanded.
//! - An allocation nothing reads goes with the stores that only carry it
//!   (#3022): a list literal, a struct update, and a closure, whose
//!   environment is an allocation too. This is LLVM `InstCombine`'s removal
//!   of an allocation whose only users are stores and frees
//!   (`isAllocSiteRemovable`), and Swift's `DeadObjectElimination`,
//!   which also asks that the object's destructor have no side effect
//!   (`doesDestructorHaveSideEffects`) and, in OSSA, destroys each stored
//!   value where the store was, shortening its life. hd runs before the
//!   ownership passes, so there are no counts or frees to delete: a
//!   closure's captured values are simply never moved into it, and the
//!   ownership passes drop them as any unmoved local. That shortens a
//!   captured value's life as Swift's does, so a closure that captures a
//!   local of a type that may hold a `Drop` stays, as Swift's object with
//!   a destructor that has an effect stays. As Swift keeps an object whose
//!   construction has an effect, a closure that shares a variable stays:
//!   sharing makes the variable an object whose accesses are checked
//!   (`ref.excl.alias.shared-variable`), and a copy of the closure's code
//!   inlined elsewhere still runs those checks. A closure's sub-body goes
//!   with the last `Closure` that makes it, nested closures with it. A
//!   local function's defining `Closure`, a statement that makes no
//!   value, and a generic local function and its instantiations, whose
//!   code collection emits on its own, stay.
//!
//! cost: one pass counting uses, local reads and stores, loans, and the
//! `Closure`s making each sub-body; one forward pass deciding which
//! blocks have no effect (blocks come after their members in TIR order);
//! a worklist in which each row is deleted once and each operand released
//! once, a closure's sub-body pushed once when its last maker goes; one
//! pass over the row tables. O(instructions + operand words + locals +
//! sub-bodies + capture rows).
//! Result demand adds one Break bucket and constant work per structural
//! block edge, with 9 bytes per row plus 4 per Break of scratch storage
//! where typed joins occur (5 bytes per row otherwise); no native recursion.

mod allocations;
pub use allocations::remove as allocations;
use hd_base::HashMap;
use hd_tir::ir::{Body, NONE, Op, PlaceRoot, Proj, ReadMode, Ref, Tag, Word, slots, u32_of};
use hd_types::Ty;

mod results;
#[cfg(test)]
mod tests;

#[cfg(test)]
thread_local! {
    /// Work units of [`run`] on this thread, for the counted tests.
    static WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn charge() {
    charge_n(1);
}

/// `k` work units.
fn charge_n(k: usize) {
    #[cfg(test)]
    WORK.with(|w| w.set(w.get() + k));
    #[cfg(not(test))]
    let _ = k;
}

/// Whether row `i` computes a value with no effect, whatever uses it, and
/// ends no `Drop` value's life by going (`drops` says whether a type may
/// hold one): a read or reference through fields, dereferences and
/// variant payloads (an element's index may fail its bounds check), a
/// same-value coercion, a constructor, a closure whose captured locals
/// hold no `Drop` value, or an item's function value. A map literal
/// hashes its keys, which may run any code, so it is no such value.
fn inert_value(
    b: &Body,
    i: usize,
    drops: &dyn Fn(Ty) -> bool,
    access: &dyn Fn(&Body, usize) -> bool,
) -> bool {
    match b.tags[i] {
        Tag::Read | Tag::Ref => {
            !access(b, i)
                && (b.tags[i] == Tag::Ref || b.data[i][1] != ReadMode::Move as u32)
                && b.decode_place(b.data[i][0]).is_some_and(|p| {
                    let root = match p.root {
                        PlaceRoot::Local(l) => b.local_ty.get(l.idx()).copied(),
                        PlaceRoot::Value(v) => b.ty.get(v.0 as usize).copied(),
                        _ => None,
                    };
                    root.is_some_and(|t| !drops(t))
                })
        }
        Tag::Coerce => b.same_value_coercion(i) && !drops(b.ty[i]),
        Tag::NewStruct | Tag::NewVariant | Tag::NewTuple | Tag::CopyStruct => !drops(b.ty[i]),
        // A generic local function's code is its own instance's, which
        // collection reaches through each `Closure` instantiating it. A
        // closure that shares a variable makes it an object whose every
        // access is checked (`ref.excl.alias.shared-variable`), a check a
        // copy of the closure's code still runs: making it is no inert
        // value.
        Tag::Closure => {
            !b.is_instantiation(i)
                && !b.sub_is_generic(b.data[i][0] as usize)
                && captures(b, i).all(|c| {
                    b.cap_mode.get(c).is_some_and(|m| !m.shares())
                        && b.cap_local
                            .get(c)
                            .and_then(|l| b.local_ty.get(l.idx()))
                            .is_some_and(|&t| !drops(t))
                })
        }
        Tag::ItemRef => true,
        _ => false,
    }
}

/// The rows of `cap_local` and `cap_mode` that `Closure` row `i` holds.
fn captures(b: &Body, i: usize) -> std::ops::Range<usize> {
    let cap = b.record(b.data[i][1]);
    let start = cap.first().copied().unwrap_or(0) as usize;
    let len = cap.get(1).copied().unwrap_or(0) as usize;
    start..start + len
}

/// What [`delete`] updates as rows go.
struct Sweep {
    gone: Vec<bool>,
    uses: Vec<u32>,
    /// Structural consumers are distinct from value uses. A discarded join
    /// never changes a block another control operation also runs.
    block_users: Vec<u32>,
    continued: Vec<bool>,
    reads: Vec<u32>,
    /// Per sub-body, the `Closure` rows that make it and remain.
    makers: Vec<u32>,
    /// Per value: the loans begun on it; per loan: its closes.
    loans: HashMap<u32, Vec<u32>>,
    closes: HashMap<u32, Vec<u32>>,
    work: Vec<u32>,
    unread: Vec<u32>,
}

/// Deletes the dead code of `b` ([`self`]); `quiet` says whether a call
/// has no effect a caller sees, so it goes when its result is unused, and
/// `drops` whether a value of a type may hold a `Drop` value. `access`
/// marks a `Read`/`Ref` whose runtime check is observable even if its scalar
/// result is unused, and a join whose counted value must stay materialized.
/// Both effects are independent of user `Drop`.
/// Returns whether it deleted anything.
pub fn run(
    b: &mut Body,
    quiet: &dyn Fn(&Body, usize) -> bool,
    drops: &dyn Fn(Ty) -> bool,
    access: &dyn Fn(&Body, usize) -> bool,
) -> bool {
    let n = b.len();
    let locals = b.local_ty.len();
    let mut d = Sweep {
        gone: vec![false; n],
        uses: vec![0u32; n],
        block_users: vec![0u32; n],
        continued: vec![false; n],
        // Per local: the places that read it (any but a store into it).
        reads: vec![0u32; locals],
        makers: vec![0u32; b.sub_root.len()],
        loans: HashMap::default(),
        closes: HashMap::default(),
        work: Vec::new(),
        unread: Vec::new(),
    };
    // Per local: its stores.
    let mut stores: HashMap<u32, Vec<u32>> = HashMap::default();
    let mut has_results = false;
    for &l in &b.cap_local {
        d.reads[l.idx()] = u32::MAX;
    }
    for i in 0..n {
        charge();
        has_results |= results::join(b, i);
        if b.tags[i] == Tag::Continue {
            let block = b.label_inst[b.data[i][0] as usize];
            if let Some(continued) = d.continued.get_mut(block as usize) {
                *continued = true;
            }
        }
        // A loan's operands are no uses: it goes with its value.
        if b.tags[i] == Tag::LoanBegin
            && let Some(v) = Ref(b.data[i][0]).as_inst()
        {
            d.loans.entry(v.0).or_default().push(u32_of(i));
            continue;
        }
        if b.tags[i] == Tag::LoanClose {
            d.closes.entry(b.data[i][0]).or_default().push(u32_of(i));
            continue;
        }
        if b.tags[i] == Tag::Closure
            && let Some(m) = d.makers.get_mut(b.data[i][0] as usize)
        {
            *m += 1;
        }
        slots(b, i, |_, v, w| {
            if w == Word::Block
                && let Some(users) = d.block_users.get_mut(v as usize)
            {
                *users += 1;
            }
            if w.uses_value()
                && let Some(v) = Ref(v).as_inst()
                && let Some(u) = d.uses.get_mut(v.0 as usize)
            {
                *u += 1;
            }
        });
        let (a, _) = b.tags[i].operands();
        if a != Op::Place {
            continue;
        }
        let Some(p) = b.decode_place(b.data[i][0]) else {
            continue;
        };
        let PlaceRoot::Local(l) = p.root else {
            continue;
        };
        if b.tags[i] == Tag::Store && !p.proj.contains(&Proj::Deref) {
            stores.entry(l.raw()).or_default().push(u32_of(i));
        } else if let Some(r) = d.reads.get_mut(l.idx()) {
            *r = r.saturating_add(1);
        }
    }
    // Per block row: whether it runs nothing with an effect, and the
    // outermost block (the highest row) a `Break` in it leaves to.
    let mut inert = vec![false; n];
    let mut reach = vec![0u32; n];
    for i in 0..n {
        charge();
        match b.tags[i] {
            Tag::Block => {
                let mut ok = true;
                let mut far = 0;
                for &m in b.record(b.data[i][0]) {
                    charge();
                    let m = m as usize;
                    ok &= inert.get(m).copied().unwrap_or(false);
                    far = far.max(reach.get(m).copied().unwrap_or(u32::MAX));
                }
                inert[i] = ok;
                reach[i] = far;
            }
            Tag::Scope => {
                let blk = b.data[i][0] as usize;
                inert[i] = b.record(b.data[i][1]).is_empty() && inert.get(blk) == Some(&true);
                reach[i] = reach.get(blk).copied().unwrap_or(u32::MAX);
            }
            Tag::Break => {
                inert[i] = true;
                reach[i] = b
                    .label_inst
                    .get(b.data[i][0] as usize)
                    .copied()
                    .unwrap_or(u32::MAX);
            }
            // A `Closure` no row uses is a statement: a local function's
            // defining `Closure`, which makes no value and from which the
            // backend reads the type and captures of the function it emits
            // on its own. It stays; a closure value goes when the last row
            // using it does.
            Tag::Closure => {
                charge_n(captures(b, i).len());
                inert[i] = d.uses[i] > 0 && inert_value(b, i, drops, access);
            }
            // A quiet call (a fact lookup) writes nothing, so a block
            // that runs one has no effect for it; its result must hold
            // nothing to drop, as any inert value's.
            Tag::Call => inert[i] = quiet(b, i) && !drops(b.ty[i]),
            _ => inert[i] = inert_value(b, i, drops, access),
        }
    }
    // A `Scope` whose block leaves only to blocks inside it.
    let sealed = |b: &Body, i: usize| {
        let blk = b.data[i][0] as usize;
        b.tags[i] == Tag::Scope && inert[i] && reach.get(blk).is_some_and(|&r| r as usize <= blk)
    };
    let mut root = vec![false; n];
    for &r in &b.sub_root {
        if let Some(x) = root.get_mut(r as usize) {
            *x = true;
        }
    }
    // A loan is a runtime check of the accesses its span makes to its
    // place (`ref.excl.alias.call-loan`); it goes with its value only when
    // no other name reaches the place: a local no closure captures, with
    // no dereference on its path.
    let mut shared = vec![false; locals];
    for l in &b.cap_local {
        if let Some(c) = shared.get_mut(l.idx()) {
            *c = true;
        }
    }
    let unshared = |b: &Body, i: usize| {
        b.decode_place(b.data[i][0]).is_some_and(|p| {
            matches!(p.root, PlaceRoot::Local(l) if !shared.get(l.idx()).copied().unwrap_or(true))
                && !p.proj.contains(&Proj::Deref)
        })
    };
    let checked = |b: &Body, d: &Sweep, i: usize| {
        d.loans.contains_key(&u32_of(i)) && !(b.tags[i] == Tag::Ref && unshared(b, i))
    };
    // `inert` holds `inert_value` for every row but a block, a `Scope`
    // and a `Break`.
    let deletable = |b: &Body, d: &Sweep, i: usize| {
        !root[i]
            && !checked(b, d, i)
            && ((!matches!(b.tags[i], Tag::Block | Tag::Scope | Tag::Break) && inert[i])
                || sealed(b, i)
                || (b.tags[i] == Tag::Call && quiet(b, i)))
    };
    let values = has_results.then(|| results::Index::new(b)).flatten();
    let discardable = |b: &Body, d: &Sweep, i: usize| {
        !root[i]
            && !checked(b, d, i)
            && values.as_ref().is_some_and(|_| {
                results::join(b, i)
                    && !access(b, i)
                    && results::Index::can_discard(b, d, i, &root, drops)
            })
    };
    d.work = (0..n)
        .filter(|&i| {
            d.uses[i] == 0
                && b.tags[i] != Tag::Block
                && (deletable(b, &d, i) || discardable(b, &d, i))
        })
        .map(u32_of)
        .collect();
    // Locals no place reads: each store goes with its value.
    d.unread = (0..locals)
        .filter(|&l| d.reads[l] == 0 && stores.contains_key(&u32_of(l)))
        .map(u32_of)
        .collect();
    let mut changed = false;
    loop {
        charge();
        if let Some(l) = d.unread.pop() {
            for &s in stores.get(&l).map_or(&[][..], Vec::as_slice) {
                let s = s as usize;
                let v = b.data[s][1];
                let goes = match Ref(v).as_inst() {
                    None => true,
                    Some(v) => {
                        let v = v.0 as usize;
                        d.uses[v] == 1 && !d.gone[v] && deletable(b, &d, v)
                    }
                };
                if goes && !d.gone[s] {
                    delete(b, s, &mut d);
                    changed = true;
                }
            }
        } else if let Some(i) = d.work.pop() {
            let i = i as usize;
            if d.gone[i] || d.uses[i] != 0 {
                continue;
            }
            if deletable(b, &d, i) {
                delete(b, i, &mut d);
                changed = true;
            } else if discardable(b, &d, i)
                && let Some(values) = &values
            {
                changed |= values.discard(b, &mut d, i);
            }
        } else {
            break;
        }
    }
    if !changed {
        return false;
    }
    let gone = d.gone;
    let empty = b.push_record(&[]);
    for i in (0..n).filter(|&i| gone[i]) {
        b.tags[i] = Tag::Block;
        b.data[i] = [empty, NONE];
        b.ty[i] = Ty::VOID;
    }
    // A deleted closure's sub-body keeps its id as an empty block with no
    // parameters, as a renumbering leaves one (`hd_tir::ir::copy`), so no
    // pass places the dead closure's parameters, and a body whose only
    // closures went copies as one with none (`hd_tir::inline::copyable`).
    for s in 1..b.sub_root.len() {
        if gone.get(b.sub_root[s] as usize) == Some(&true) {
            b.clear_sub_params(s);
        }
    }
    // The row tables keep only rows that stay, as the folder's sweep
    // keeps only reached ones (`hd_mono::defaults::fold`).
    let live = |r: u32| !gone.get(r as usize).copied().unwrap_or(false);
    b.fallback.retain(|f| live(f[0]));
    b.held_args.retain(|r| live(r.0) && live(r.1));
    b.loan_slots.retain(|r| live(r.call));
    true
}

/// Deletes row `i`, with a `Scope` every row its block runs, and with the
/// last `Closure` making a sub-body every row of that sub-body, releasing
/// each operand and each local place it read. A deleted value's loans
/// guard nothing, and go with it. An explicit stack: no native recursion.
fn delete(b: &Body, i: usize, d: &mut Sweep) {
    let mut stack = vec![i];
    while let Some(i) = stack.pop() {
        charge();
        if std::mem::replace(&mut d.gone[i], true) {
            continue;
        }
        for &loan in d.loans.get(&u32_of(i)).map_or(&[][..], Vec::as_slice) {
            d.gone[loan as usize] = true;
            for &c in d.closes.get(&loan).map_or(&[][..], Vec::as_slice) {
                d.gone[c as usize] = true;
            }
        }
        // What a closure runs goes with the last `Closure` that makes it.
        if b.tags[i] == Tag::Closure
            && let Some(m) = d.makers.get_mut(b.data[i][0] as usize)
        {
            *m -= 1;
            if *m == 0
                && let Some(&r) = b.sub_root.get(b.data[i][0] as usize)
                && (r as usize) < d.gone.len()
            {
                stack.push(r as usize);
            }
        }
        slots(b, i, |_, v, w| match w {
            Word::Value(_) | Word::Provider | Word::ProviderRef => {
                release_value(v, d);
            }
            // What a deleted `Scope` or block runs goes with it.
            Word::Block | Word::Inst => {
                if (v as usize) < d.gone.len() {
                    stack.push(v as usize);
                }
            }
        });
        let (a, _) = b.tags[i].operands();
        if a == Op::Place
            && b.tags[i] != Tag::Store
            && let Some(p) = b.decode_place(b.data[i][0])
            && let PlaceRoot::Local(l) = p.root
            && let Some(r) = d.reads.get_mut(l.idx())
            && *r != u32::MAX
        {
            *r -= 1;
            if *r == 0 {
                d.unread.push(l.raw());
            }
        }
    }
}

/// Release exactly one counted value operand, whether its instruction goes
/// or only a join's unused result goes. Each edge is released once.
fn release_value(word: u32, d: &mut Sweep) {
    if let Some(value) = Ref(word).as_inst()
        && let Some(uses) = d.uses.get_mut(value.0 as usize)
    {
        *uses -= 1;
        if *uses == 0 {
            d.work.push(value.0);
        }
    }
}

/// Internal fixtures without runtime-checked access types.
#[cfg(test)]
fn run_plain(
    b: &mut Body,
    quiet: &dyn Fn(&Body, usize) -> bool,
    drops: &dyn Fn(Ty) -> bool,
) -> bool {
    run(b, quiet, drops, &|_, _| false)
}
