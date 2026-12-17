//! A counted address may be the start of a fresh allocation even when
//! its type admits interior views. Follow Swift SIL Ownership SSA's
//! forwarding uses (docs/SIL/Ownership.md), here over Wasm virtual locals.
//! Every write must agree. An offset, load or opaque call breaks the proof.
//! No identity is inferred from the length or the type of a view.

use crate::module::{EMPTY, Func, Ins, Sym};
use crate::op::Op as I;
use crate::rt::Helper;
use hd_base::Hash128;

// Three roots, then the function's locals, then one node per join.
// Unknown wins over fresh, which wins over the initial null/empty value.
const UNKNOWN: usize = 0;
const FRESH: usize = 1;
const EMPTY_VALUE: usize = 2;
const LOCALS: usize = 3;

fn allocation(s: &Sym) -> bool {
    matches!(
        s,
        Sym::Helper(Helper::Str | Helper::New | Helper::NewFixed { .. })
    )
}

fn count(s: &Sym, retain: Hash128) -> Option<bool> {
    match s {
        Sym::Inst(k) if *k == retain => Some(true),
        Sym::Helper(Helper::ReleaseRef) => Some(false),
        _ => None,
    }
}

/// Cost: O(instructions + locals) time and scratch. One edge per local
/// write, two per scalar join. Flood from unknown inputs first, then
/// from fresh buffers. A vertex leaves the worklist at most once, even
/// for a loop-carried cycle of copies.
pub fn specialize(f: &mut Func, retain: Hash128, visit: &mut impl FnMut()) {
    let mut allocates = false;
    let mut counts_refs = false;
    if !f.body.iter().any(|ins| {
        visit();
        if let Ins::Call(id, _) = ins {
            let s = f.symbol(*id);
            allocates |= allocation(&s);
            counts_refs |= count(&s, retain).is_some();
        }
        allocates && counts_refs
    }) {
        return;
    }
    let mut edges = vec![Vec::new(); LOCALS + f.params.len() + f.locals.len()];
    edges[UNKNOWN].extend(LOCALS..LOCALS + f.params.len());
    let joins = crate::opt::constant_joins(&f.body);
    let mut then = vec![UNKNOWN; joins.len()];
    let mut stack = Vec::new();
    let mut counts = Vec::new();
    for (at, ins) in f.body.iter().enumerate() {
        visit();
        match *ins {
            Ins::Op(I::LocalGet(x)) => stack.push(LOCALS + x as usize),
            Ins::Op(I::LocalSet(x) | I::LocalTee(x)) => {
                let src = stack.pop().unwrap_or(UNKNOWN);
                edges[src].push(LOCALS + x as usize);
                if matches!(ins, Ins::Op(I::LocalTee(_))) {
                    stack.push(src);
                }
            }
            // Only EMPTY has a reserved zero count word before it.
            // An ordinary literal's preceding bytes can be arbitrary.
            Ins::Op(I::I32Const(n)) if n == 0 || n.cast_unsigned() == EMPTY => {
                stack.push(EMPTY_VALUE);
            }
            Ins::Op(I::I32Const(_) | I::I64Const(_)) | Ins::Static(_) => stack.push(UNKNOWN),
            Ins::Op(I::Drop) => {
                stack.pop();
            }
            Ins::DrainGlue(_) => {}
            Ins::Op(I::Else) if !joins.is_empty() => {
                then[at] = stack.pop().unwrap_or(UNKNOWN);
                stack.clear();
            }
            Ins::Op(I::End) if let Some(&Some(otherwise)) = joins.get(at) => {
                let rhs = stack.pop().unwrap_or(UNKNOWN);
                stack.clear();
                let lhs = then[otherwise];
                let merged = edges.len();
                edges.push(Vec::new());
                edges[lhs].push(merged);
                edges[rhs].push(merged);
                stack.push(merged);
            }
            Ins::Call(id, _) => {
                let sym = f.symbol(id);
                if let Some(add) = count(&sym, retain) {
                    counts.push((at, stack.pop().unwrap_or(UNKNOWN), add));
                }
                stack.clear();
                if allocation(&sym) {
                    stack.push(FRESH);
                }
            }
            // Only a suffix of the operand stack is tracked. Forgetting
            // the whole suffix also covers control transfers and loads.
            _ => stack.clear(),
        }
    }
    let origin = propagate(&edges, visit);
    let mut changed = false;
    for (at, src, add) in counts {
        visit();
        if origin[src] == FRESH {
            let helper = if add {
                Helper::RetainKnown
            } else {
                Helper::ReleaseKnown
            };
            let id = f.intern(Sym::Helper(helper));
            if let Ins::Call(target, site) = &mut f.body[at] {
                site.fresh_release = !add;
                *target = id;
                changed = true;
            }
        }
    }
    if changed {
        f.rebuild_callees();
    }
}

fn propagate(edges: &[Vec<usize>], visit: &mut impl FnMut()) -> Vec<usize> {
    let mut origin = vec![EMPTY_VALUE; edges.len()];
    for root in [UNKNOWN, FRESH] {
        origin[root] = root;
        let mut work = vec![root];
        while let Some(node) = work.pop() {
            visit();
            for &dest in &edges[node] {
                visit();
                if origin[dest] == EMPTY_VALUE {
                    origin[dest] = root;
                    work.push(dest);
                }
            }
        }
    }
    origin
}
