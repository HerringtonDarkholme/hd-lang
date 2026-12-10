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
//!   whose block runs only reads, constructors, coercions, blocks and
//!   `Break`s to blocks inside it has no effect, and goes whole when its
//!   value is unused.
//!
//! cost: one pass counting uses, local reads and stores, and loans; one
//! forward pass deciding which blocks have no effect (blocks come after
//! their members in TIR order); a worklist in which each row is deleted
//! once and each operand released once. O(instructions + operand words +
//! locals).

use hd_base::HashMap;
use hd_tir::ir::{Body, NONE, Op, PlaceRoot, Proj, ReadMode, Ref, Tag, Word, slots, u32_of};
use hd_types::Ty;

#[cfg(test)]
mod tests;

#[cfg(test)]
thread_local! {
    /// Work units of [`run`] on this thread, for the counted tests.
    static WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn charge() {
    #[cfg(test)]
    WORK.with(|w| w.set(w.get() + 1));
}

/// Whether row `i` computes a value with no effect, whatever uses it, and
/// ends no `Drop` value's life by going (`drops` says whether a type may
/// hold one): a read or reference through fields, dereferences and
/// variant payloads (an element's index may fail its bounds check), a
/// same-value coercion, a constructor or an item's function value.
fn inert_value(b: &Body, i: usize, drops: &dyn Fn(Ty) -> bool) -> bool {
    match b.tags[i] {
        Tag::Read | Tag::Ref => {
            (b.tags[i] == Tag::Ref || b.data[i][1] != ReadMode::Move as u32)
                && b.decode_place(b.data[i][0]).is_some_and(|p| {
                    let root = match p.root {
                        PlaceRoot::Local(l) => b.local_ty.get(l.idx()).copied(),
                        PlaceRoot::Value(v) => b.ty.get(v.0 as usize).copied(),
                        _ => None,
                    };
                    root.is_some_and(|t| !drops(t))
                        && !p.proj.iter().any(|s| matches!(s, Proj::Elem(_)))
                })
        }
        Tag::Coerce => b.same_value_coercion(i) && !drops(b.ty[i]),
        Tag::NewStruct | Tag::NewVariant | Tag::NewTuple => !drops(b.ty[i]),
        Tag::ItemRef => true,
        _ => false,
    }
}

/// Deletes the dead code of `b` ([`self`]); `quiet` says whether a call
/// has no effect a caller sees, so it goes when its result is unused, and
/// `drops` whether a value of a type may hold a `Drop` value. Returns
/// whether it deleted anything.
pub fn run(b: &mut Body, quiet: &dyn Fn(&Body, usize) -> bool, drops: &dyn Fn(Ty) -> bool) -> bool {
    let n = b.len();
    let locals = b.local_ty.len();
    let mut uses = vec![0u32; n];
    // Per local: the places that read it (any but a store into it), and
    // its stores.
    let mut reads = vec![0u32; locals];
    let mut stores: HashMap<u32, Vec<u32>> = HashMap::default();
    // Per value: the loans begun on it; per loan: its closes.
    let mut loans: HashMap<u32, Vec<u32>> = HashMap::default();
    let mut closes: HashMap<u32, Vec<u32>> = HashMap::default();
    for &l in &b.cap_local {
        reads[l.idx()] = u32::MAX;
    }
    for i in 0..n {
        charge();
        // A loan's operands are no uses: it goes with its value.
        if b.tags[i] == Tag::LoanBegin
            && let Some(v) = Ref(b.data[i][0]).as_inst()
        {
            loans.entry(v.0).or_default().push(u32_of(i));
            continue;
        }
        if b.tags[i] == Tag::LoanClose {
            closes.entry(b.data[i][0]).or_default().push(u32_of(i));
            continue;
        }
        slots(b, i, |_, v, w| {
            if matches!(w, Word::Value(_) | Word::Provider | Word::ProviderRef)
                && let Some(v) = Ref(v).as_inst()
                && let Some(u) = uses.get_mut(v.0 as usize)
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
        } else if let Some(r) = reads.get_mut(l.idx()) {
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
            _ => inert[i] = inert_value(b, i, drops),
        }
    }
    // A `Scope` whose block leaves only to blocks inside it.
    let sealed = |i: usize| {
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
    let mut captured = vec![false; locals];
    for l in &b.cap_local {
        if let Some(c) = captured.get_mut(l.idx()) {
            *c = true;
        }
    }
    let unshared = |b: &Body, i: usize| {
        b.decode_place(b.data[i][0]).is_some_and(|p| {
            matches!(p.root, PlaceRoot::Local(l) if !captured.get(l.idx()).copied().unwrap_or(true))
                && !p.proj.contains(&Proj::Deref)
        })
    };
    let checked = |b: &Body, i: usize| {
        loans.contains_key(&u32_of(i)) && !(b.tags[i] == Tag::Ref && unshared(b, i))
    };
    let deletable = |b: &Body, i: usize| {
        !root[i]
            && !checked(b, i)
            && (inert_value(b, i, drops) || sealed(i) || (b.tags[i] == Tag::Call && quiet(b, i)))
    };
    let mut gone = vec![false; n];
    let mut work: Vec<u32> = (0..n)
        .filter(|&i| uses[i] == 0 && b.tags[i] != Tag::Block && deletable(b, i))
        .map(u32_of)
        .collect();
    // Locals no place reads: each store goes with its value.
    let mut dead_locals: Vec<u32> = (0..locals)
        .filter(|&l| reads[l] == 0 && stores.contains_key(&u32_of(l)))
        .map(u32_of)
        .collect();
    let mut changed = false;
    loop {
        charge();
        if let Some(l) = dead_locals.pop() {
            for &s in stores.get(&l).map_or(&[][..], Vec::as_slice) {
                let s = s as usize;
                let v = b.data[s][1];
                let goes = match Ref(v).as_inst() {
                    None => true,
                    Some(v) => {
                        let v = v.0 as usize;
                        uses[v] == 1 && !gone[v] && deletable(b, v)
                    }
                };
                if goes && !gone[s] {
                    delete(
                        b,
                        s,
                        &mut gone,
                        &mut uses,
                        &mut reads,
                        &mut work,
                        &mut dead_locals,
                    );
                    changed = true;
                }
            }
        } else if let Some(i) = work.pop() {
            let i = i as usize;
            if gone[i] || uses[i] != 0 || !deletable(b, i) {
                continue;
            }
            // A loan of the value guards nothing once it goes.
            for &loan in loans.get(&u32_of(i)).map_or(&[][..], Vec::as_slice) {
                gone[loan as usize] = true;
                for &c in closes.get(&loan).map_or(&[][..], Vec::as_slice) {
                    gone[c as usize] = true;
                }
            }
            delete(
                b,
                i,
                &mut gone,
                &mut uses,
                &mut reads,
                &mut work,
                &mut dead_locals,
            );
            changed = true;
        } else {
            break;
        }
    }
    if !changed {
        return false;
    }
    let empty = b.push_record(&[]);
    for i in (0..n).filter(|&i| gone[i]) {
        b.tags[i] = Tag::Block;
        b.data[i] = [empty, NONE];
        b.ty[i] = Ty::VOID;
    }
    true
}

/// Deletes row `i`, and with a `Scope` every row its block runs,
/// releasing each operand and each local place it read. An explicit
/// stack: no native recursion.
fn delete(
    b: &Body,
    i: usize,
    gone: &mut [bool],
    uses: &mut [u32],
    reads: &mut [u32],
    work: &mut Vec<u32>,
    dead_locals: &mut Vec<u32>,
) {
    let mut stack = vec![i];
    while let Some(i) = stack.pop() {
        charge();
        if std::mem::replace(&mut gone[i], true) {
            continue;
        }
        slots(b, i, |_, v, w| match w {
            Word::Value(_) | Word::Provider | Word::ProviderRef => {
                if let Some(v) = Ref(v).as_inst()
                    && let Some(u) = uses.get_mut(v.0 as usize)
                {
                    *u -= 1;
                    if *u == 0 {
                        work.push(v.0);
                    }
                }
            }
            // What a deleted `Scope` or block runs goes with it.
            Word::Block | Word::Inst => {
                if (v as usize) < gone.len() {
                    stack.push(v as usize);
                }
            }
        });
        let (a, _) = b.tags[i].operands();
        if a == Op::Place
            && b.tags[i] != Tag::Store
            && let Some(p) = b.decode_place(b.data[i][0])
            && let PlaceRoot::Local(l) = p.root
            && let Some(r) = reads.get_mut(l.idx())
            && *r != u32::MAX
        {
            *r -= 1;
            if *r == 0 {
                dead_locals.push(l.raw());
            }
        }
    }
}
