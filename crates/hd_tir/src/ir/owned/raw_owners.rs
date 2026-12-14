//! Rule 7's check, on its own analysis (`own::frame`, "Raw uses"): a raw
//! access through an address made from a value's memory runs before that
//! value's `Drop`. The ownership passes place drops from `own::frame`'s
//! origins; this walk derives the owners again, more simply, so a gap in
//! those origins (#3138: `string_bytes` of a local carried none, and the
//! string was released before an interpolation's writes into it) shows
//! here as a refused body instead of a write into a freed block.
//!
//! An address's owner: the counted local or value whose memory a call views
//! (`CallMemory::Derive`, `string_bytes(text)`, `Ptr.offset(p)`) or whose
//! place a call takes the address of (`CallMemory::Address`,
//! `address_of(&x)`); an address made from an owned one (a part read of
//! it, `[%p .address]`, arithmetic, a block's or a `Break`'s value, a
//! same-value coercion) has its owner, and so does a read of a local only
//! owned addresses are stored into. A raw access is an argument the
//! intrinsic table marks (`load_u32`, `copy`'s two, `store_u8`) or a
//! `[ptr %p]` place. A `Drop` of the whole owner, on any path, before
//! such an access with no `Store` refilling a local owner between, is
//! refused. A move hands the memory over, so it ends nothing here.
//!
//! Cost: one pass per round over the body until the owners settle (each
//! value's owner is set once, or falls to none once), then one forward
//! walk per sub-body over a bit per owner.

use super::{Body, Op, Topology, VerifyError, err};
use crate::ir::{NONE, PlaceRoot, Ref, Root, Tag, u32_of};
use crate::own::flow::{BitArena, Flow, Forward, Suites, forward, get_bit, set_bit};
use crate::own::{CallMemory, OwnCx};
use hd_base::SliceSort as _;

/// An owner: a local, or a value (`VALUE | v`).
const VALUE: u32 = 1 << 31;
/// More than one owner meets here: the address is no one's to check.
const MANY: u32 = NONE - 1;

/// Refuses each raw access through an address whose owner a `Drop`
/// ended before it ([the module](self)).
pub(super) fn verify(b: &Body, topo: &Topology, own: &dyn OwnCx, errs: &mut Vec<VerifyError>) {
    let owner = owners(b, own);
    // (access, owner) for each raw access through an owned address.
    let mut accesses: Vec<(u32, u32)> = Vec::new();
    let mut ops = Vec::new();
    for i in 0..b.len() {
        ops.clear();
        raw_operands(b, own, i, &mut ops);
        for &a in &ops {
            if let Some(&o) = owner.get(a as usize)
                && o != NONE
                && o != MANY
            {
                accesses.push((u32_of(i), o));
            }
        }
    }
    if accesses.is_empty() {
        return;
    }
    accesses.sort_stable();
    accesses.dedup();
    let mut owners: Vec<u32> = accesses.iter().map(|&(_, o)| o).collect();
    owners.sort_stable();
    owners.dedup();
    let mut walk = Walk {
        accesses,
        owners,
        at: Vec::new(),
        errs: Vec::new(),
    };
    walk.at = vec![NONE; walk.owners.len()];
    let mut s = Flow::default();
    s.arena.words = walk.owners.len().div_ceil(64);
    for &root in &b.sub_root {
        let st = s.arena.alloc(None);
        forward(b, topo, &mut s, &mut walk, root, st);
        s.arena.free(st);
    }
    errs.append(&mut walk.errs);
}

/// Each value's owner ([the module](self)): `NONE` for none, [`MANY`]
/// where owners meet.
fn owners(b: &Body, own: &dyn OwnCx) -> Vec<u32> {
    let n = b.len();
    let mut owner = vec![NONE; n];
    let mut local = vec![NONE; b.local_ty.len()];
    let meet = |slot: &mut u32, o: u32| -> bool {
        let next = match *slot {
            NONE => o,
            x if x == o => return false,
            _ => MANY,
        };
        let changed = *slot != next;
        *slot = next;
        changed
    };
    let of = |owner: &[u32], v: u32| -> u32 {
        Ref(v)
            .as_inst()
            .and_then(|x| owner.get(x.0 as usize).copied())
            .unwrap_or(NONE)
    };
    let mut changed = true;
    while changed {
        changed = false;
        for i in 0..n {
            let [a, w] = b.data[i];
            let found = match b.tags[i] {
                Tag::Call => viewed(b, own, i, &owner),
                Tag::Read | Tag::Ref => {
                    let view = b.view(a);
                    match view.root {
                        Root::Value(v) if view.in_place(b) => of(&owner, v),
                        Root::Local(l) if view.in_place(b) => {
                            local.get(l as usize).copied().unwrap_or(NONE)
                        }
                        _ => NONE,
                    }
                }
                Tag::Prim => {
                    let mut o = NONE;
                    super::super::slots(b, i, |_, v, word| {
                        if matches!(word, super::super::Word::Value(_)) && o == NONE {
                            o = of(&owner, v);
                        }
                    });
                    o
                }
                Tag::Coerce if b.same_value_coercion(i) => of(&owner, a),
                Tag::Scope => of(&owner, a),
                Tag::Block if w != NONE => of(&owner, w),
                Tag::Break => {
                    let o = of(&owner, w);
                    if o != NONE
                        && let Some(&x) = b.label_inst.get(a as usize)
                        && let Some(slot) = owner.get_mut(x as usize)
                    {
                        changed |= meet(slot, o);
                    }
                    NONE
                }
                Tag::Store => {
                    let view = b.view(a);
                    let o = of(&owner, w);
                    if o != NONE
                        && view.whole()
                        && let Some(l) = view.local()
                        && let Some(slot) = local.get_mut(l as usize)
                    {
                        changed |= meet(slot, o);
                    }
                    NONE
                }
                _ => NONE,
            };
            if found != NONE {
                changed |= meet(&mut owner[i], found);
            }
        }
    }
    owner
}

/// The owner of call `i`'s result: what it views (`Derive`) or takes the
/// address of (`Address`), else none.
fn viewed(b: &Body, own: &dyn OwnCx, i: usize, owner: &[u32]) -> u32 {
    let Some(callee) = b.callee(i) else {
        return NONE;
    };
    let k = match own.call_memory(&callee) {
        CallMemory::Derive(k) | CallMemory::Address(k) => usize::from(k),
        _ => return NONE,
    };
    let Some(x) = b.call_args(i).get(k).and_then(|&v| Ref(v).as_inst()) else {
        return NONE;
    };
    let x = x.0 as usize;
    // An address viewed again (`Ptr.offset(p)`) keeps its owner.
    if owner[x] != NONE {
        return owner[x];
    }
    // Only a counted object's `Drop` frees memory: a reference's ends a
    // loan, and a scalar's frame slot stays. A coercion views its
    // operand's object, which owns it.
    let frees = |ty| own.counted(ty);
    let source = |mut v: usize| {
        while b.tags[v] == Tag::Coerce
            && let Some(a) = Ref(b.data[v][0]).as_inst()
        {
            v = a.0 as usize;
        }
        v
    };
    let x = source(x);
    if !matches!(b.tags[x], Tag::Read | Tag::Ref) {
        return if frees(b.ty[x]) {
            VALUE | u32_of(x)
        } else {
            NONE
        };
    }
    let view = b.view(b.data[x][0]);
    if !view.in_place(b) {
        return NONE;
    }
    match view.root {
        Root::Local(l) if b.local_ty.get(l as usize).is_some_and(|&t| frees(t)) => l,
        Root::Value(v) if (v as usize) < b.len() => match owner[v as usize] {
            NONE if frees(b.ty[source(v as usize)]) => VALUE | u32_of(source(v as usize)),
            NONE => NONE,
            o => o,
        },
        _ => NONE,
    }
}

/// The address values instruction `i` reads or writes memory through:
/// the pointer of a `[ptr %p]` place, and each call argument the
/// intrinsic table marks ([`OwnCx::raw_addresses`]).
fn raw_operands(b: &Body, own: &dyn OwnCx, i: usize, out: &mut Vec<u32>) {
    if b.tags[i].operands().0 == Op::Place
        && let Some(p) = b.decode_place(b.data[i][0])
        && let PlaceRoot::Ptr(v) = p.root
    {
        out.push(v.0);
    }
    if b.tags[i] != Tag::Call {
        return;
    }
    let Some(callee) = b.callee(i) else {
        return;
    };
    let mut mask = own.raw_addresses(&callee);
    let args = b.call_args(i);
    while mask != 0 {
        let k = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        if let Some(&v) = args.get(k) {
            out.push(v);
        }
    }
}

/// The forward walk: a bit per owner, set by its `Drop`.
struct Walk {
    /// (access, owner), sorted.
    accesses: Vec<(u32, u32)>,
    /// The owners, sorted: an owner's bit is its index.
    owners: Vec<u32>,
    /// Per owner, the `Drop` the diagnostic names.
    at: Vec<u32>,
    errs: Vec<VerifyError>,
}

impl Walk {
    fn bit(&self, o: u32) -> Option<usize> {
        self.owners.binary_search(&o).ok()
    }

    /// The owner a whole `Drop` or `Store` at `x` names, if any.
    fn whole_owner(b: &Body, x: usize) -> Option<u32> {
        let p = b.decode_place(b.data[x][0])?;
        if !p.proj.is_empty() {
            return None;
        }
        match p.root {
            PlaceRoot::Local(l) => Some(l.raw()),
            PlaceRoot::Value(v) => v.as_inst().map(|v| VALUE | v.0),
            _ => None,
        }
    }
}

impl Forward for Walk {
    const SUITES: Suites = Suites::FromExits;

    fn stmt(&mut self, b: &Body, x: u32, s: &mut BitArena, st: usize) {
        self.enter(b, x, s, st);
        let row = s.row_mut(st);
        let i = x as usize;
        let from = self.accesses.partition_point(|&(a, _)| a < x);
        let mut k = from;
        while let Some(&(a, o)) = self.accesses.get(k) {
            if a != x {
                break;
            }
            k += 1;
            if let Some(bit) = self.bit(o)
                && get_bit(row, bit)
            {
                let what = if o & VALUE != 0 && o != MANY {
                    format!("%{}", o & !VALUE)
                } else {
                    format!("${o}")
                };
                let at = self.at[bit];
                err(
                    &mut self.errs,
                    x,
                    format!(
                        "a raw access through an address into {what} after its `Drop` at %{at}"
                    ),
                );
            }
        }
        match b.tags[i] {
            Tag::Drop => {
                if let Some(o) = Self::whole_owner(b, i)
                    && let Some(bit) = self.bit(o)
                {
                    set_bit(row, bit, true);
                    if self.at[bit] == NONE {
                        self.at[bit] = x;
                    }
                }
            }
            Tag::Store => {
                if let Some(o) = Self::whole_owner(b, i)
                    && o & VALUE == 0
                    && let Some(bit) = self.bit(o)
                {
                    set_bit(row, bit, false);
                }
            }
            _ => {}
        }
    }

    /// A new value of `x` (a loop's next round) is no longer dropped.
    fn enter(&mut self, _: &Body, x: u32, s: &mut BitArena, st: usize) {
        if let Some(bit) = self.bit(VALUE | x) {
            s.set(st, u32_of(bit), false);
        }
    }
}

#[cfg(test)]
#[path = "raw_owners_tests.rs"]
mod tests;
