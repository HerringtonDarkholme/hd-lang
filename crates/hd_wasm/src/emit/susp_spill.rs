//! Resident scalar slots for suspension frames. Follow rustc coroutine
//! lowering's saved-local -> field remapping, without hd's old per-state
//! serialization. Addresses of source cells never point into this area.
//! <https://github.com/rust-lang/rust/blob/main/compiler/rustc_mir_transform/src/coroutine/mod.rs>

use std::collections::BTreeMap;

use crate::module::{Func, HEAP, Ins, Val};
use crate::op::Op as I;
use wasm_encoder::BlockType;

use super::susp::FRAME;

/// A body with no suspension point has no persistent scalar accesses. Its
/// one cold-entry marker restores constructor slots, never a per-state row.
pub(super) fn initial(f: &mut Func, area: &[(u32, u32, Val)], selected: &[bool]) {
    crate::suspension_work::add(f.body.len(), 0, 0, 0, 0);
    f.rewrite(Vec::new(), |_, _, ins, out| {
        if matches!(ins, Ins::LoadAll) {
            for &(l, offset, value) in area {
                if selected[l as usize] {
                    out.extend([
                        Ins::Op(I::LocalGet(FRAME)),
                        Ins::Op(I::heap_load(value, offset)),
                        Ins::Op(I::LocalSet(l)),
                    ]);
                }
            }
        } else {
            out.push(ins);
        }
    });
}

/// Rewrite original virtual-local accesses once. The immutable reservation
/// base belongs to `wide::locals_frame`; `base` may switch to heap storage.
/// Layout offsets are task-relative, whereas `base` addresses the scalar
/// region itself (so provisional memory needs no fake task prefix).
#[derive(Clone, Copy)]
pub struct Plan<'a> {
    pub area: &'a [(u32, u32, Val)],
    pub selected: &'a [bool],
    pub start: u32,
    pub size: u32,
}

pub fn resident(f: &mut Func, plan: Plan<'_>, base: u32, stack: u32, stack_offset: u32) {
    let Plan {
        area,
        selected,
        start,
        size,
    } = plan;
    let mut positions = vec![None; selected.len()];
    for &(l, at, v) in area {
        if selected[l as usize] {
            positions[l as usize] = Some((at - start, v));
        }
    }
    // One test of the frame: a frame's area, or a fresh one on the local
    // stack, zeroed and given the arguments.
    // Addresses and sizes in the target's address class.
    let t = f.target;
    let addr = |k: u32| Ins::Op(crate::module::addr_op(t, I::I32Const(k.cast_signed())));
    let add = Ins::Op(crate::module::addr_op(t, I::I32Add));
    let mut out = vec![Ins::Op(I::LocalGet(FRAME))];
    if t == hd_base::WasmTarget::Wasm64 {
        out.extend([Ins::Op(I::I64Const(0)), Ins::Op(I::I64Ne)]);
    }
    out.extend([
        Ins::Op(I::If(BlockType::Empty)),
        Ins::Op(I::LocalGet(FRAME)),
        addr(start),
        add,
        Ins::Op(I::LocalSet(base)),
        Ins::Op(I::Else),
        Ins::Op(I::LocalGet(stack)),
        addr(stack_offset),
        add,
        Ins::Op(I::LocalSet(base)),
        Ins::Op(I::LocalGet(base)),
        Ins::Op(I::I32Const(0)),
        addr(size - start),
        crate::bulk::fill(HEAP),
    ]);
    // Fresh direct calls arrive through the original signature. A cold or
    // resumed call already owns its argument slots; its zero poll arguments
    // must never overwrite them.
    for &(l, at, v) in area {
        if (l as usize) < f.params.len() && selected[l as usize] {
            out.extend([
                Ins::Op(I::LocalGet(base)),
                Ins::Op(I::LocalGet(l)),
                Ins::Op(I::heap_store(v, at - start)),
            ]);
        }
    }
    out.push(Ins::Op(I::End));
    let mut temps = BTreeMap::new();
    let mut accesses = 0;
    let slots = positions.iter().flatten().count();
    crate::suspension_work::add(f.body.len(), 0, slots, 0, 0);
    f.rewrite(out, |f, _, ins, out| match ins {
        Ins::Op(I::LocalGet(l)) if positions.get(l as usize).is_some_and(Option::is_some) => {
            if let Some((offset, value)) = positions[l as usize] {
                accesses += 1;
                out.push(Ins::Op(I::LocalGet(base)));
                out.push(Ins::Op(I::heap_load(value, offset)));
            }
        }
        Ins::Op(I::LocalSet(l) | I::LocalTee(l))
            if positions.get(l as usize).is_some_and(Option::is_some) =>
        {
            if let Some((offset, value)) = positions[l as usize] {
                accesses += 1;
                let temp = *temps.entry(value).or_insert_with(|| f.local(value));
                let tee = matches!(ins, Ins::Op(I::LocalTee(_)));
                out.extend([
                    Ins::Op(if tee {
                        I::LocalTee(temp)
                    } else {
                        I::LocalSet(temp)
                    }),
                    Ins::Op(I::LocalGet(base)),
                    Ins::Op(I::LocalGet(temp)),
                    Ins::Op(I::heap_store(value, offset)),
                ]);
            }
        }
        Ins::SpillBase => {
            out.push(addr(start));
            out.push(add);
        }
        Ins::LoadAll => {}
        other => out.push(other),
    });
    crate::suspension_work::add(0, accesses, 0, 0, 0);
}
