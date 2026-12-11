//! Retain and release pairs that cancel (#2932). A retain of a value
//! followed, on the same straight-line path, by a release of the same
//! value, with nothing between that can change or observe a count, leaves
//! every count as it found it: the retain holds the object's count above
//! zero, so the release never frees. Both calls become `drop`s of their
//! operand, which the local rules then delete.
//!
//! This follows LLVM's `ObjCARCOpt` top-down pairing
//! (`TopDownPtrState`, `llvm/lib/Transforms/ObjCARC/PtrState.cpp`): a
//! retain starts a sequence in `S_Retain`, and a release that meets it
//! there, before any instruction that `CanDecrementRefCount`, removes
//! both. hd differs in three ways:
//! - the walk stays in one basic block, so the retain dominates the
//!   release and no merge of states is needed; LLVM and Swift's
//!   `ARCSequenceOpts` run a dataflow over the whole CFG;
//! - it has no alias analysis: every call, count call, store, load and
//!   control instruction ends the sequence, where LLVM asks
//!   `CanDecrementRefCount` and `CanUse` of each one;
//! - two operands are one value by local value numbering over the
//!   block's stack and locals (a `local.get` of a local that a
//!   `local.tee` or `local.set` copied, across calls, which write no
//!   local), which stands in for LLVM's RC identity root
//!   (`GetRCIdentityRoot`).
//!
//! Nothing between the pair can trap (a load, a division and
//! `unreachable` end the sequence), so no panic unwinds between them with
//! one count done and not the other. A checked build's count audit sees
//! neither call, so it still balances.
//!
//! Cost: one walk of the body with one value stack, and one stamp per
//! local: O(body + locals), independent of nesting depth. A control
//! instruction starts a new block by bumping one epoch, not by clearing
//! the table.

use crate::module::{Func, Ins, Sym};
use crate::op::Op as I;
use crate::opt::Arity;
use crate::rt::Helper;
use hd_base::Hash128;

/// What an instruction is to an open retain.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A retain of the value its one operand is.
    Retain,
    /// A release of the value its one operand is.
    Release,
    /// Moves values between the stack and locals, or computes one
    /// without trapping, loading or any other effect.
    Pure,
    /// Anything else: an open retain ends here.
    Barrier,
}

fn kind(f: &Func, ins: &Ins, retain: Hash128, arity: &Arity) -> Kind {
    match ins {
        Ins::Call(id, _) => {
            let one = arity.get(id.idx()).copied().flatten() == Some((1, 0));
            match &*f.symbol(*id) {
                Sym::Inst(k) if *k == retain && one => Kind::Retain,
                Sym::Helper(Helper::RetainKnown) if one => Kind::Retain,
                Sym::Helper(Helper::ReleaseRef | Helper::ReleaseKnown) if one => Kind::Release,
                _ => Kind::Barrier,
            }
        }
        Ins::Op(I::LocalGet(_) | I::LocalSet(_) | I::LocalTee(_) | I::Drop) => Kind::Pure,
        Ins::Op(op) if super::pure_operands(op).is_some() && !super::is_load(op) => Kind::Pure,
        Ins::Static(_)
        | Ins::Static64(_)
        | Ins::GlobalGet(_)
        | Ins::TableSlot(_)
        | Ins::Glue(_)
        | Ins::VTable(_) => Kind::Pure,
        _ => Kind::Barrier,
    }
}

/// Value numbers of one block's locals and stack. A local whose stamp is
/// not this block's holds the value it entered with, numbered on first
/// read.
struct Numbers {
    value: Vec<usize>,
    stamp: Vec<usize>,
    epoch: usize,
    next: usize,
    stack: Vec<Option<usize>>,
}

impl Numbers {
    fn fresh(&mut self) -> usize {
        self.next += 1;
        self.next
    }

    /// The value local `x` holds; `None` for a local past the table.
    fn local(&mut self, x: u32) -> Option<usize> {
        let x = x as usize;
        if *self.stamp.get(x)? != self.epoch {
            let v = self.fresh();
            self.value[x] = v;
            self.stamp[x] = self.epoch;
        }
        Some(self.value[x])
    }

    fn write(&mut self, x: u32, v: Option<usize>) {
        let x = x as usize;
        let v = v.unwrap_or_else(|| self.fresh());
        if x < self.value.len() {
            self.value[x] = v;
            self.stamp[x] = self.epoch;
        }
    }

    /// The top value; `None` for one pushed before the block began.
    fn pop(&mut self) -> Option<usize> {
        self.stack.pop().flatten()
    }

    /// A new block: every local holds its entry value, the stack is
    /// unknown.
    fn enter(&mut self) {
        self.epoch += 1;
        self.stack.clear();
    }
}

/// Turns each cancelling pair of `f` into two `drop`s. Gives whether any
/// changed; the caller runs the local rules after.
pub fn run(f: &mut Func, retain: Hash128, arity: &Arity) -> bool {
    run_with(f, retain, arity, &mut || {})
}

/// [`run`], calling `visit` once for each instruction it reads.
pub fn run_with(f: &mut Func, retain: Hash128, arity: &Arity, visit: &mut impl FnMut()) -> bool {
    let locals = f.params.len() + f.locals.len();
    let mut n = Numbers {
        value: vec![0; locals],
        stamp: vec![0; locals],
        epoch: 1,
        next: 0,
        stack: Vec::new(),
    };
    let symbols = f.symbols.clone();
    // The open retain: its index and the value it counted.
    let mut open: Option<(usize, usize)> = None;
    let mut pairs = Vec::new();
    for k in 0..f.body.len() {
        visit();
        let ins = f.body[k];
        let what = kind(f, &ins, retain, arity);
        match ins {
            Ins::Op(I::LocalGet(x)) => {
                let v = n.local(x);
                n.stack.push(v);
            }
            Ins::Op(I::LocalSet(x)) => {
                let v = n.pop();
                n.write(x, v);
            }
            Ins::Op(I::LocalTee(x)) => {
                let v = n.pop().unwrap_or_else(|| n.fresh());
                n.write(x, Some(v));
                n.stack.push(Some(v));
            }
            _ => match (what, super::effect(&ins, arity, &symbols)) {
                (Kind::Retain, _) => open = n.pop().map(|v| (k, v)),
                (Kind::Release, _) => {
                    let v = n.pop();
                    if let (Some((r, counted)), Some(v)) = (open, v)
                        && counted == v
                    {
                        pairs.push((r, k));
                    }
                    open = None;
                }
                (_, Some((pops, pushes))) => {
                    for _ in 0..pops {
                        n.pop();
                    }
                    for _ in 0..pushes {
                        let v = n.fresh();
                        n.stack.push(Some(v));
                    }
                }
                // Control, or an instruction of unknown effect: a new block.
                (_, None) => {
                    n.enter();
                    open = None;
                }
            },
        }
        if what == Kind::Barrier {
            open = None;
        }
    }
    for &(r, k) in &pairs {
        f.body[r] = Ins::Op(I::Drop);
        f.body[k] = Ins::Op(I::Drop);
    }
    !pairs.is_empty()
}
