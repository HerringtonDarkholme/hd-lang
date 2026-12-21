//! How long a closure's shared capture lasts (`ref.move.capture.live`):
//! a binding that closures share through a cell (`fn.capture.cell`) may
//! move once no closure that captures it can run again, as a Rust
//! closure's borrow of a captured variable ends at the closure's last
//! use. A closure runs only through its value, so the capture lives while
//! a value that may hold the closure is used: the closure itself, a
//! binding it is stored in, a struct or call result built from it, or
//! another closure that captures such a binding. [`Ck::capture_life`]
//! finds, for each instruction, the shared bindings whose closures it
//! uses; the move walk reads each such use as a use of the binding, so
//! a use after the binding moved is `use-of-moved-value`.
//!
//! Only a scoped closure, written for a scoped parameter
//! (`ref.generic.outlives.argument`), has a value the body can follow:
//! its callee keeps it only in its result or behind a `&mut` argument
//! (`ref.generic.outlives.argument-origins`,
//! `ref.generic.outlives.argument-result.param`). Any other closure is a
//! `fn` value that may be kept anywhere (`fn.capture.fn-static`). So is a
//! scoped one whose holder is stored behind a reference or in a top-level
//! binding, handed to an intrinsic or a provider, or passed to a call
//! beside a `&mut` that names no binding of the body. Such a closure
//! escapes: it may run at any later time, so a binding it captures never
//! moves out of its cell (`ref.move.out-of-place.cell`).
//!
//! Cost: one pass over the instructions per round, each operand's set
//! merged once, with one machine word per 64 shared bindings. A round
//! only grows sets, and only a store into a binding that an earlier
//! instruction read feeds a later round, so the rounds are at most one
//! more than the longest chain of bindings a closure passes through.
//! A body whose closures share no binding that moves costs one scan.

use hd_base::LocalId;
use hd_tir::ir::{Body, PlaceRoot, Proj, Ref, Tag, Word, slots};
use hd_types::{Ty, TyData, Types};

use super::{CopyQuery, w};
use crate::body::Ck;

/// The closures' shared bindings that may move, and the instructions
/// that use a closure capturing them.
#[derive(Default)]
pub(crate) struct CaptureLife {
    /// Per instruction, the shared bindings whose closures it uses,
    /// sorted; empty for most.
    uses: Vec<Vec<LocalId>>,
    /// Per local: whether a closure that captures it escapes, so it never
    /// moves out of its cell.
    pinned: Vec<bool>,
}

impl CaptureLife {
    /// The shared bindings whose closures instruction `i` uses.
    pub(crate) fn uses(&self, i: u32) -> &[LocalId] {
        self.uses.get(i as usize).map_or(&[], Vec::as_slice)
    }

    /// Whether a closure that captures local `l` escapes.
    pub(crate) fn pinned(&self, l: LocalId) -> bool {
        self.pinned.get(l.idx()).copied().unwrap_or(false)
    }
}

/// One dense bit set per value and per local, `words` machine words each.
struct Sets {
    words: usize,
    bits: Vec<u64>,
}

impl Sets {
    fn new(rows: usize, words: usize) -> Self {
        Self {
            words,
            bits: vec![0; rows * words],
        }
    }

    fn row(&self, r: usize) -> &[u64] {
        &self.bits[r * self.words..(r + 1) * self.words]
    }

    /// Adds `from` to row `to`; whether `to` grew.
    fn merge(&mut self, to: usize, from: &[u64]) -> bool {
        let mut grew = false;
        for (k, &x) in from.iter().enumerate() {
            let slot = &mut self.bits[to * self.words + k];
            grew |= x & !*slot != 0;
            *slot |= x;
        }
        grew
    }
}

/// Whether a value of type `t` may hold a closure's value. A closure is
/// typed by its signature in a body, so a `fn` value may be one; only a
/// type made of scalars, strings and their compositions holds none.
fn may_hold(pool: Types<'_>, t: Ty) -> bool {
    match pool.get(t) {
        TyData::Prim(_)
        | TyData::Never
        | TyData::Const(_)
        | TyData::Row(_)
        | TyData::Context(_) => false,
        TyData::Ref { inner, .. } => may_hold(pool, inner),
        TyData::Adt(_, args) => pool.list_items(args).iter().any(|&a| may_hold(pool, a)),
        TyData::Closure { .. }
        | TyData::Fn { .. }
        | TyData::TraitValue { .. }
        | TyData::Opaque { .. }
        | TyData::Param(_)
        | TyData::Assoc { .. }
        | TyData::Infer(_)
        | TyData::Canon(_)
        | TyData::Poison => true,
    }
}

/// The local whose own storage the place at `word` lies in, following
/// values that read a place (`[%r .f]` of `%r = Read [$s]`), or `None`
/// for a place behind a dereference, a pointer or a top-level binding.
fn storage_local(b: &Body, word: u32) -> Option<LocalId> {
    let mut p = b.decode_place(word)?;
    loop {
        if p.proj.iter().any(|x| matches!(x, Proj::Deref)) {
            return None;
        }
        match p.root {
            PlaceRoot::Local(l) => return Some(l),
            PlaceRoot::Value(r) => {
                let r = r.as_inst()?.0 as usize;
                if !matches!(b.tags[r], Tag::Read | Tag::Ref) {
                    return None;
                }
                p = b.decode_place(b.data[r][0])?;
            }
            PlaceRoot::Global(..) | PlaceRoot::Ptr(_) => return None,
        }
    }
}

/// The local a `&mut` argument `v` refers to in its own storage, through
/// coercions: `&mut x`, or `&mut x.f`; `None` for any other reference.
fn lent_local(b: &Body, mut v: u32) -> Option<LocalId> {
    loop {
        let i = Ref(v).as_inst()?.0 as usize;
        match b.tags[i] {
            Tag::Coerce => v = b.data[i][0],
            Tag::Ref => return storage_local(b, b.data[i][0]),
            _ => return None,
        }
    }
}

impl Ck<'_, '_> {
    /// [`CaptureLife`] of the body: `shared` marks the locals that
    /// closures share through a cell (`fn.capture.cell`); those whose
    /// type is not copied are tracked.
    pub(super) fn capture_life(&mut self, q: &mut CopyQuery, shared: &[bool]) -> CaptureLife {
        let b = self.b.body();
        let (n, locals) = (b.len(), b.local_ty.len());
        // Number the tracked bindings.
        let mut bit = vec![u32::MAX; locals];
        let mut tracked: Vec<LocalId> = Vec::new();
        for l in 0..locals {
            if shared[l] && !self.copies_in(q, self.b.body().local_ty[l]) {
                bit[l] = w(tracked.len());
                tracked.push(LocalId::from_raw(w(l)));
            }
        }
        if tracked.is_empty() {
            return CaptureLife::default();
        }
        let b = self.b.body();
        let pool = self.pool();
        let words = tracked.len().div_ceil(64);
        // Rows: the values, then the locals.
        let mut sets = Sets::new(n + locals, words);
        let local_row = |l: LocalId| n + l.idx();
        let holds: Vec<bool> = (0..n).map(|i| may_hold(pool, b.ty[i])).collect();
        let mut escaped = vec![0u64; words];
        let mut scratch = vec![0u64; words];
        let mut operands: Vec<u32> = Vec::new();
        loop {
            let mut grew = false;
            for i in 0..n {
                scratch.fill(0);
                operands.clear();
                let mut providers = false;
                slots(b, i, |_, v, word| match word {
                    Word::Value(_) | Word::Block => operands.push(v),
                    Word::Provider | Word::ProviderRef => {
                        operands.push(v);
                        providers = true;
                    }
                    Word::Inst => {}
                });
                for &v in &operands {
                    if let Some(r) = Ref(v).as_inst() {
                        for (k, &x) in sets.row(r.0 as usize).iter().enumerate() {
                            scratch[k] |= x;
                        }
                    }
                }
                let tag = b.tags[i];
                // What the instruction reads out of a binding.
                if matches!(tag, Tag::Read | Tag::Ref)
                    && let Some(p) = b.decode_place(b.data[i][0])
                    && let PlaceRoot::Local(l) = p.root
                {
                    for (k, &x) in sets.row(local_row(l)).iter().enumerate() {
                        scratch[k] |= x;
                    }
                }
                // A closure holds what its captures hold, and the
                // tracked bindings it shares.
                if tag == Tag::Closure
                    && let [start, len, ..] = *b.record(b.data[i][1])
                {
                    for c in start..start.saturating_add(len) {
                        let Some(&l) = b.cap_local.get(c as usize) else {
                            continue;
                        };
                        for (k, &x) in sets.row(local_row(l)).iter().enumerate() {
                            scratch[k] |= x;
                        }
                        if bit[l.idx()] != u32::MAX {
                            let at = bit[l.idx()] as usize;
                            scratch[at / 64] |= 1 << (at % 64);
                        }
                    }
                }
                if scratch.iter().all(|&x| x == 0) {
                    continue;
                }
                let escape = |escaped: &mut Vec<u64>, s: &[u64]| {
                    for (k, &x) in s.iter().enumerate() {
                        escaped[k] |= x;
                    }
                };
                if tag == Tag::Store {
                    match storage_local(b, b.data[i][0]) {
                        Some(l) => grew |= sets.merge(local_row(l), &scratch),
                        None => escape(&mut escaped, &scratch),
                    }
                    continue;
                }
                // A `break` value is its labelled block's.
                if tag == Tag::Break {
                    if let Some(&t) = b.label_inst.get(b.data[i][0] as usize) {
                        grew |= sets.merge(t as usize, &scratch);
                    }
                    continue;
                }
                // A closure that is no scoped argument is a `fn` value; an
                // intrinsic or a provider may keep what it is given.
                let kept = providers
                    || matches!(tag, Tag::Intrinsic | Tag::With | Tag::ContextNew)
                    || (tag == Tag::Closure && !self.spec.scoped_closures.contains(&b.syn[i]));
                if kept {
                    escape(&mut escaped, &scratch);
                }
                // A callee keeps an argument only in its result or behind a
                // `&mut` argument (`ref.generic.outlives.argument-origins`).
                if matches!(
                    tag,
                    Tag::Call | Tag::CallValue | Tag::Await | Tag::AwaitValue
                ) {
                    for &v in &operands {
                        let mutable = b.value_ty(v).is_some_and(|t| {
                            matches!(pool.get(t), TyData::Ref { mutable: true, .. })
                        });
                        if !mutable {
                            continue;
                        }
                        match lent_local(b, v) {
                            Some(l) => grew |= sets.merge(local_row(l), &scratch),
                            None => escape(&mut escaped, &scratch),
                        }
                    }
                }
                if holds[i] {
                    grew |= sets.merge(i, &scratch);
                }
            }
            if !grew {
                break;
            }
        }
        let mut life = CaptureLife {
            uses: vec![Vec::new(); n],
            pinned: vec![false; locals],
        };
        for (at, &l) in tracked.iter().enumerate() {
            if escaped[at / 64] >> (at % 64) & 1 != 0 {
                life.pinned[l.idx()] = true;
            }
        }
        // Each instruction's uses: its operands' sets and what it reads
        // out of a binding, a closure's own captures aside (its creation
        // is already a use of each, `ref.move.use.forms`).
        for i in 0..n {
            scratch.fill(0);
            slots(b, i, |_, v, word| {
                if !matches!(word, Word::Inst)
                    && let Some(r) = Ref(v).as_inst()
                {
                    for (k, &x) in sets.row(r.0 as usize).iter().enumerate() {
                        scratch[k] |= x;
                    }
                }
            });
            if matches!(b.tags[i], Tag::Read | Tag::Ref | Tag::Closure) {
                let mut add = |l: LocalId| {
                    for (k, &x) in sets.row(local_row(l)).iter().enumerate() {
                        scratch[k] |= x;
                    }
                };
                if b.tags[i] == Tag::Closure {
                    if let [start, len, ..] = *b.record(b.data[i][1]) {
                        for c in start..start.saturating_add(len) {
                            if let Some(&l) = b.cap_local.get(c as usize) {
                                add(l);
                            }
                        }
                    }
                } else if let Some(p) = b.decode_place(b.data[i][0])
                    && let PlaceRoot::Local(l) = p.root
                {
                    add(l);
                }
            }
            // A pinned binding's move is the error; its closures' uses
            // are not reported again.
            for (k, &x) in scratch.iter().enumerate() {
                let mut x = x & !escaped[k];
                while x != 0 {
                    let at = k * 64 + x.trailing_zeros() as usize;
                    life.uses[i].push(tracked[at]);
                    x &= x - 1;
                }
            }
        }
        life
    }
}
