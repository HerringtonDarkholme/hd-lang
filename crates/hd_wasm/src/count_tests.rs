//! The test before a count call. Most retains and releases at run time find
//! no count to change: a null, static data, a frame slot. A call that only
//! finds that out costs more than the test, so each count call first asks
//! what its call would answer:
//!
//! - a known payload start ([`Helper::RetainKnown`], [`Helper::ReleaseKnown`]):
//!   the address is not null and its header's count is not 0. A release also
//!   calls while the collector traces, where a gray object's count may have
//!   reached 0 and `visit` must still see the reference. An acyclic module
//!   has no collector;
//! - any other address: only an address at or above the initial heap
//!   floor can belong to a counted allocation. The runtime still checks
//!   the page table for those addresses.
//!
//! The runtime's own helpers keep their plain calls. A test pays only where it
//! skips, and a helper walks the fields of an object it holds, whose addresses
//! are real counts: `binary_trees` skips none of its 30M releases, and wrapping
//! the helpers made it 10% slower with nothing to skip. So the test goes where
//! a value's origin is unknown, in compiled bodies.
//!
//! A checked build runs the same test and tells its runtime when one skips a
//! call, so the skipped work stays on the count table (`hd.skipped`).
//!
//! A test changes the size of the body it stands in, and on V8 that alone can
//! move another body's speed by several percent (#1434). `progs/list-sort`
//! runs 15 count operations, and its `sort`, called once, runs its whole loop
//! in Liftoff code, since V8 has no on-stack replacement for Wasm. The test in
//! `main` makes `main`'s Liftoff code 56 bytes longer, which moves where
//! `sort`'s byte-identical code lands. The result's sign follows the layout,
//! not the test: with the test, 384 against 403 ms at the default tier, 388
//! against 355 with `--liftoff-only`, 454 against 456 with `--no-liftoff`.

use crate::module::{Func, Global, HEAP, Ins, Sym, Val, mem};
use crate::op::Op as I;
use crate::rt::Helper;
use hd_base::Hash128;
use wasm_encoder::BlockType;

/// What the link knows about a module's count calls.
#[derive(Clone, Copy)]
pub struct Counts {
    /// The runtime's `retain`, called directly.
    pub retain: Hash128,
    /// No object takes part in cycle collection (§23.28).
    pub acyclic: bool,
    /// `inline_counts` has already lowered the known forms.
    pub known_inlined: bool,
    /// A checked build's `skipped_test`.
    pub skipped: Option<Hash128>,
}

#[derive(Clone, Copy)]
enum Kind {
    KnownRetain,
    KnownRelease,
    Other,
}

fn kind(f: &Func, ins: &Ins, c: Counts) -> Option<Kind> {
    let Ins::Call(id, site) = ins else {
        return None;
    };
    match &*f.symbol(*id) {
        Sym::Helper(Helper::RetainKnown) if !c.known_inlined => Some(Kind::KnownRetain),
        // A locally allocated buffer can only join null or EMPTY below
        // HeapFloor. Keep its original cheap guard and let the known
        // helper read the count just once, including on the last release.
        Sym::Helper(Helper::ReleaseKnown) if site.fresh_release => Some(Kind::Other),
        Sym::Helper(Helper::ReleaseKnown) if !c.known_inlined => Some(Kind::KnownRelease),
        Sym::Helper(Helper::ReleaseRef) => Some(Kind::Other),
        Sym::Inst(i) if *i == c.retain => Some(Kind::Other),
        _ => None,
    }
}

/// Puts each count call of `f` behind its test. Gives whether any changed.
pub fn lower(f: &mut Func, c: Counts) -> bool {
    lower_with_work(f, c, &mut || {})
}

// At most two visits per input instruction; guards add a fixed number of
// instructions. State is one producer local, independent of control depth.
pub fn lower_with_work(f: &mut Func, c: Counts, visit: &mut impl FnMut()) -> bool {
    if !f.body.iter().any(|i| {
        visit();
        kind(f, i, c).is_some()
    }) {
        return false;
    }
    let outer_anchor = f.at;
    let close = |f: &mut Func| {
        if let Some(skipped) = c.skipped {
            f.op(I::Else);
            f.call(Sym::Inst(skipped));
        }
        f.op(I::End);
    };
    let mut operand_local = None;
    let mut loop_depth = 0usize;
    f.replay(|f, _, ins| {
        visit();
        f.at = ins.call_anchor();
        // Keep the cold caller's guard and layout. In a loop the fresh
        // allocation is the common path. Avoid repeating the heap-floor
        // test and let release_known handle null and EMPTY. Checked builds
        // keep reporting skipped calls at the original site.
        let direct = c.known_inlined
            && loop_depth != 0
            && matches!(ins, Ins::Call(_, site) if site.fresh_release);
        let Some(form) = kind(f, &ins, c).filter(|_| !direct) else {
            match &ins {
                Ins::Op(I::Loop(_)) => {
                    loop_depth += 1;
                    operand_local = None;
                }
                Ins::Op(I::Block(_) | I::If(_)) if loop_depth != 0 => {
                    loop_depth += 1;
                    operand_local = None;
                }
                Ins::Op(I::End) => {
                    loop_depth = loop_depth.saturating_sub(1);
                    operand_local = None;
                }
                Ins::Op(I::LocalGet(local) | I::LocalTee(local)) => operand_local = Some(*local),
                // This dependency emits no instruction and cannot change
                // a local or the top stack value.
                Ins::DrainGlue(_) => {}
                _ => operand_local = None,
            }
            f.push(ins);
            return;
        };
        // A Wasm local cannot be changed by the calls inside the guard.
        // A computed stack value instead gets its own single-definition
        // temporary, which forwarding/coalescing can reuse independently.
        let t = operand_local.take().unwrap_or_else(|| {
            let local = f.local(Val::I32);
            f.op(I::LocalTee(local));
            local
        });
        let known = !matches!(form, Kind::Other);
        if !known {
            // Below the linker's initial heap_base lie null, static data
            // and frame slots. None owns a count, even for an interior
            // address. HeapTop moves as objects are allocated. HeapFloor
            // stays fixed, so older heap objects still reach the helper.
            f.global_get(Global::HeapFloor);
            f.op(I::I32GeU);
        }
        f.op(I::If(BlockType::Empty));
        if known {
            f.get(t);
            f.sub(8);
            f.op(I::I32Load(mem(HEAP, 0, 2)));
            if matches!(form, Kind::KnownRelease) && !c.acyclic {
                f.global_get(Global::Tracing);
                f.op(I::I32Or);
            }
            f.op(I::If(BlockType::Empty));
        }
        f.get(t);
        f.push(ins);
        if known {
            close(f);
        }
        close(f);
    });
    f.at = outer_anchor;
    true
}
