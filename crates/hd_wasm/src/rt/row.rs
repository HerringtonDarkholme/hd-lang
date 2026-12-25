//! Checked evidence abstraction/application, following GHC's WpEvLam/WpEvApp
//! and superclass selectors (GHC/Tc/Types/Evidence.hs). Unlike GHC's direct
//! dictionary arguments, hd packs dictionaries in a counted flat context.

use super::{CTX_DATA, Helper, LIST_ELEMS, LIST_LEN, ctx_elem, ctx_entry, ctx_vtable};
use crate::module::{Func, HEAP, Module, Sym, Val, mem};
use crate::op::Op as I;
use std::collections::BTreeMap;
use wasm_encoder::BlockType;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RowEntry {
    pub required: i64,
    pub supplier: i64,
    pub projection: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RowAdapter {
    /// Environment first, context last, exactly the function-value ABI.
    pub params: Vec<Val>,
    pub results: Vec<Val>,
    pub entries: Vec<RowEntry>,
    pub open: bool,
    /// Constant-code specialization keeps the original environment directly.
    pub code: Option<hd_base::Hash128>,
}

/// One allocation, O(n log(u+1) + q + sum(projection lengths)) invocation
/// work, where n is incoming length, u unique suppliers, q output entries.
/// Open rows additionally copy and retain n tail entries. Scratch flags live
/// beyond LEN, inside capacity: ordinary context drop/trace never visits them.
/// Code size O(q + sum(paths)); constant scratch locals, not q locals.
#[must_use]
pub fn build(m: &Module, row: &RowAdapter) -> Func {
    enum Task {
        Range(usize, usize),
        Else,
        End,
    }
    let mut f = m.func("rt:row_adapter", row.params.clone(), row.results.clone());
    let incoming = hd_tir::ir::u32_of(row.params.len() - 1);
    let q = hd_tir::ir::u32_of(row.entries.len());
    let mut groups: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (at, entry) in row.entries.iter().enumerate() {
        groups.entry(entry.supplier).or_default().push(at);
    }
    let groups: Vec<_> = groups.into_iter().collect();
    let u = hd_tir::ir::u32_of(groups.len());
    let (t, p) = (m.target(), m.ptr());
    let (entry_size, vtable) = (ctx_entry(t), ctx_vtable(t));
    let [tail, out, flags, at, end, id, remaining] =
        f.locals([Val::I32, p, p, p, p, Val::I64, Val::I32]);
    if row.open {
        f.get(incoming);
        f.addr_nonzero();
        f.op(I::If(BlockType::Empty));
        f.get(incoming);
        f.op(I::I32Load(mem(HEAP, u64::from(LIST_LEN), 2)));
        f.set(tail);
        f.op(I::End);
    }
    f.u32(q + u.div_ceil(entry_size));
    f.get(tail);
    f.op(I::I32Add);
    f.helper(Helper::ListBuf { elem: ctx_elem(t) });
    f.set(out);
    f.get(out);
    f.u32(q);
    f.get(tail);
    f.op(I::I32Add);
    f.op(I::I32Store(mem(HEAP, u64::from(LIST_LEN), 2)));
    f.get(out);
    f.u32(q);
    f.get(tail);
    f.op(I::I32Add);
    f.u32(entry_size);
    f.op(I::I32Mul);
    f.widen_addr();
    f.addr(I::I32Add);
    f.addr_add(LIST_ELEMS);
    f.set(flags);
    f.get(flags);
    f.i32(0);
    f.addr_const(u64::from(u));
    f.push(crate::bulk::fill(HEAP));
    if row.open {
        f.get(tail);
        f.op(I::If(BlockType::Empty));
        f.get(out);
        f.addr_add(LIST_ELEMS + q * entry_size);
        f.set(at);
        f.get(at);
        f.get(incoming);
        f.addr_add(LIST_ELEMS);
        f.get(tail);
        f.u32(entry_size);
        f.op(I::I32Mul);
        f.widen_addr();
        f.push(crate::bulk::copy(HEAP, HEAP));
        f.get(at);
        f.get(tail);
        f.helper(Helper::CopyElems { elem: ctx_elem(t) });
        f.op(I::End);
    }
    f.u32(u);
    f.set(remaining);
    f.get(incoming);
    f.addr_nonzero();
    f.op(I::If(BlockType::Empty));
    f.get(incoming);
    f.set(at);
    f.get(incoming);
    f.get(incoming);
    f.op(I::I32Load(mem(HEAP, u64::from(LIST_LEN), 2)));
    f.u32(entry_size);
    f.op(I::I32Mul);
    f.widen_addr();
    f.addr(I::I32Add);
    f.set(end);
    f.op(I::Block(BlockType::Empty));
    f.op(I::Loop(BlockType::Empty));
    f.get(at);
    f.get(end);
    f.addr(I::I32GeU);
    f.get(remaining);
    f.op(I::I32Eqz);
    f.op(I::I32Or);
    f.op(I::BrIf(1));
    f.get(at);
    f.op(I::I64Load(mem(HEAP, u64::from(LIST_ELEMS), 3)));
    f.set(id);
    // Iterative generation of a balanced decision tree: no native recursion
    // whose depth is controlled by input, no runtime global hash-map calls.
    let mut tasks = vec![Task::Range(0, groups.len())];
    while let Some(task) = tasks.pop() {
        match task {
            Task::Else => f.op(I::Else),
            Task::End => f.op(I::End),
            Task::Range(lo, hi) if lo < hi => {
                let mid = lo + (hi - lo) / 2;
                f.get(id);
                f.op(I::I64Const(groups[mid].0));
                f.op(I::I64Eq);
                f.op(I::If(BlockType::Empty));
                f.get(flags);
                f.op(I::I32Load8U(mem(HEAP, mid as u64, 0)));
                f.op(I::I32Eqz);
                f.op(I::If(BlockType::Empty));
                f.get(flags);
                f.i32(1);
                f.op(I::I32Store8(mem(HEAP, mid as u64, 0)));
                f.get(remaining);
                f.sub(1);
                f.set(remaining);
                for &j in &groups[mid].1 {
                    let entry = &row.entries[j];
                    let off = j as u64 * u64::from(entry_size);
                    f.get(out);
                    f.op(I::I64Const(entry.required));
                    f.op(I::I64Store(mem(HEAP, u64::from(LIST_ELEMS) + off, 3)));
                    f.get(out);
                    f.get(at);
                    f.addr_load(CTX_DATA);
                    f.addr_store(CTX_DATA + off);
                    f.get(out);
                    f.get(at);
                    f.addr_load(vtable);
                    for &step in &entry.projection {
                        f.vtable_step(step);
                    }
                    f.addr_store(vtable + off);
                    f.get(at);
                    f.addr_load(CTX_DATA);
                    f.retain(Sym::Inst(m.runtime.retain));
                }
                f.op(I::End);
                f.op(I::Else);
                f.get(id);
                f.op(I::I64Const(groups[mid].0));
                f.op(I::I64LtS);
                f.op(I::If(BlockType::Empty));
                tasks.extend([
                    Task::End,
                    Task::End,
                    Task::Range(mid + 1, hi),
                    Task::Else,
                    Task::Range(lo, mid),
                ]);
            }
            Task::Range(..) => {}
        }
    }
    f.get(at);
    f.addr_add(entry_size);
    f.set(at);
    f.op(I::Br(0));
    f.op(I::End);
    f.op(I::End);
    f.op(I::End);
    // ruled out: the checked wrapper's expected row supplies every H.
    f.get(remaining);
    f.op(I::If(BlockType::Empty));
    f.op(I::Unreachable);
    f.op(I::End);
    // The original closure object, after the adapter's 4-byte code slot,
    // at its address's alignment (`hd_layout::env_mem`): offset 4 on
    // Wasm32, 8 on Wasm64.
    let original = u64::from(m.ptr().bytes());
    f.get(0);
    f.addr_load(original);
    for p in 1..incoming {
        f.get(p);
    }
    f.get(out);
    if let Some(code) = &row.code {
        f.call(Sym::Inst(*code));
    } else {
        f.get(0);
        f.addr_load(original);
        f.op(I::I32Load(mem(HEAP, 0, 2)));
        f.call_indirect(row.params.clone(), row.results.clone());
    }
    let results: Vec<_> = row.results.iter().map(|&v| f.local(v)).collect();
    for &r in results.iter().rev() {
        f.set(r);
    }
    f.get(out);
    f.helper(Helper::ReleaseRef);
    for r in results {
        f.get(r);
    }
    f
}
