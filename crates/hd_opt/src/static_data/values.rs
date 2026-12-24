//! Evaluate the straight-line path of an immutable initializer after scalar
//! replacement. Like LLVM `GlobalOpt`, follow only decided control flow.
//! A local's address or capture ends the proof for that storage. An unknown
//! call cannot change storage whose address it never receives. We record
//! only scalar overrides at a whole move and retain every original effect.
//!
//! The explicit stack visits each selected row once. The projection budget
//! is shared with static loads. Field tables are consumed on move or replaced
//! on a whole store, so all table work is linear in the number of writes.

use hd_base::HashMap;
use hd_mono::scalar;
use hd_tir::ir::{Body, NONE, PlaceRoot, PrimOp, Proj, ReadMode, Ref, Tag};
use hd_types::Ty;

#[derive(Clone, Copy, Debug, Default)]
enum Fact {
    #[default]
    Unknown,
    Bits(u64),
    Record(u32),
    Fresh(u32),
    Address(u32, u64),
}

impl Fact {
    fn bits(self) -> Option<u64> {
        if let Self::Bits(n) = self {
            Some(n)
        } else {
            None
        }
    }
}

#[derive(Default)]
struct Slot {
    base: Fact,
    fields: HashMap<u32, (Ty, Fact)>,
    exposed: bool,
}

fn get(b: &Body, values: &[Fact], word: u32) -> Fact {
    if word == NONE {
        return Fact::Unknown;
    }
    if word & Ref::CONST_BIT != 0 {
        let (t, v) = b.consts[(word & !Ref::CONST_BIT) as usize];
        if scalar::primitive(t).is_some() {
            return Fact::Bits(v);
        }
        return Fact::Unknown;
    }
    values[word as usize]
}

fn prim(b: &Body, values: &[Fact], i: usize, t: hd_base::WasmTarget) -> Option<u64> {
    let [op, args] = b.data[i];
    let &[a, z] = b.record(args) else { return None };
    let p = scalar::primitive(b.value_ty(a)?)?;
    let x = get(b, values, a).bits()?;
    let y = get(b, values, z).bits()?;
    let op = PrimOp::from_u32(op)?;
    scalar::comparison(op, p, x, y, t).or_else(|| scalar::arithmetic(op, p, x, y, t))
}

type Output = HashMap<(u32, u32), (Ty, u64)>;

#[cfg(test)]
pub(super) fn index(b: &Body) -> Option<Output> {
    evaluate(
        b,
        &|_| super::Operation::Unknown,
        &mut Frozen::default(),
        hd_base::WasmTarget::Wasm32,
    )
}

/// Only the constructor that wraps a fresh address can name its cells.
/// A second wrapper for the same allocation cannot establish disjointness.
/// If any write or escape is unresolved discard the entire cell table.
#[derive(Default)]
pub(super) struct Frozen {
    pub bases: HashMap<u32, u32>,
    pub changed: hd_base::HashSet<(u32, u32)>,
    pub cells: HashMap<u32, Vec<u32>>,
}

pub(super) fn evaluate(
    b: &Body,
    op: &dyn Fn(hd_base::DefId) -> super::Operation,
    frozen: &mut Frozen,
    t: hd_base::WasmTarget,
) -> Option<Output> {
    use super::Operation;
    let mut sealed = b.kind == hd_tir::ir::BodyKind::Handle && b.cap_local.is_empty();
    // As in hd_tir's AllocationOrigins::copied_allocator, the outer
    // scope keeps the original call anchor. Charge each frame once,
    // even when the inlined implementation contains many other scopes.
    let mut fresh = hd_base::HashSet::default();
    for frame in &b.inlined.frames {
        super::charge();
        if frame[3] != NONE && op(hd_base::DefId::from_raw(frame[2])) == Operation::Allocate {
            fresh.insert(frame[3]);
        }
    }
    let mut wrappers = HashMap::default();
    let mut locals: Vec<_> = (0..b.local_ty.len()).map(|_| Slot::default()).collect();
    for l in &b.cap_local {
        locals[l.idx()].exposed = true;
    }
    let mut values = vec![Fact::Unknown; b.len()];
    let mut output = Output::default();
    let mut stack = vec![(*b.sub_root.first()?, 0usize, NONE)];
    let mut seen = vec![false; b.len()];
    while let Some((block, pos, owner)) = stack.pop() {
        super::charge();
        let [first, tail] = b.data[block as usize];
        let Some(&row) = b.record(first).get(pos) else {
            if owner != NONE {
                values[owner as usize] = get(b, &values, tail);
            }
            continue;
        };
        let i = row as usize;
        if std::mem::replace(&mut seen[i], true) {
            return None;
        }
        let [a, z] = b.data[i];
        if b.tags[i] == Tag::Ref
            && a & hd_tir::ir::place::BARE_LOCAL == 0
            && b.record(a).len() > usize::from(super::MAX_LINKS) + 2
        {
            return None;
        }
        if b.tags[i] == Tag::Break {
            if owner == NONE || b.label_inst[a as usize] != block {
                return None;
            }
            values[owner as usize] = get(b, &values, z);
            continue;
        }
        stack.push((block, pos + 1, owner));
        let val = |word| get(b, &values, word);
        values[i] = match b.tags[i] {
            Tag::Block
            | Tag::Closure
            | Tag::NewVariant
            | Tag::ItemRef
            | Tag::LoanBegin
            | Tag::LoanClose => Fact::Unknown,
            Tag::Call | Tag::CallValue => {
                let effect = if b.tags[i] == Tag::Call
                    && let hd_tir::ir::Callee::Item { def, .. } = b.callee(i)?
                {
                    op(def)
                } else {
                    Operation::Unknown
                };
                match effect {
                    Operation::Allocate => Fact::Fresh(row),
                    Operation::Layout => Fact::Unknown,
                    Operation::Offset => {
                        let &[ptr, count] = b.call_args(i) else {
                            return None;
                        };
                        let Fact::Record(base) = val(ptr) else {
                            continue;
                        };
                        let &[addr] = b.record(b.data[base as usize][1]) else {
                            continue;
                        };
                        let Fact::Fresh(id) = val(addr) else { continue };
                        sealed &= *wrappers.entry(id).or_insert(base) == base;
                        Fact::Address(base, val(count).bits()?)
                    }
                    _ => {
                        sealed = false;
                        Fact::Unknown
                    }
                }
            }
            Tag::Scope if b.anchors.get(i).is_some_and(|at| fresh.contains(at)) => Fact::Fresh(row),
            Tag::Scope if b.record(z).is_empty() => {
                stack.push((a, 0, row));
                continue;
            }
            Tag::If => {
                let cond = val(a).bits()?;
                let arm = b.record(z)[usize::from(cond == 0)];
                if arm != NONE {
                    stack.push((arm, 0, row));
                }
                continue;
            }
            Tag::NewStruct | Tag::NewTuple => Fact::Record(row),
            Tag::Prim => prim(b, &values, i, t).map_or(Fact::Unknown, Fact::Bits),
            Tag::Coerce => {
                if b.same_value_coercion(i) {
                    val(a)
                } else {
                    Fact::Unknown
                }
            }
            Tag::Ref => {
                if let Some(l) = b.local_in_place(a) {
                    locals[l.idx()].exposed = true;
                }
                Fact::Unknown
            }
            Tag::Read | Tag::Store => {
                if a & hd_tir::ir::place::BARE_LOCAL == 0
                    && b.record(a).len() > usize::from(super::MAX_LINKS) + 2
                {
                    return None;
                }
                let p = b.decode_place(a)?;
                let PlaceRoot::Local(l) = p.root else {
                    if let PlaceRoot::Ptr(Ref(pointer)) = p.root
                        && b.tags[i] == Tag::Store
                        && p.proj.is_empty()
                        && let Fact::Address(base, index) = val(pointer)
                    {
                        let cells = frozen.cells.entry(base).or_default();
                        sealed &= usize::try_from(index).ok() == Some(cells.len());
                        cells.push(z);
                    } else {
                        sealed = false;
                    }
                    continue;
                };
                let slot = &mut locals[l.idx()];
                if b.tags[i] == Tag::Store && p.proj.contains(&Proj::Deref) {
                    sealed = false;
                }
                if slot.exposed {
                    continue;
                }
                if b.tags[i] == Tag::Store {
                    match &p.proj[..] {
                        [] => {
                            slot.base = val(z);
                            slot.fields = HashMap::default();
                        }
                        [Proj::Field(k)] => {
                            slot.fields.insert(*k, (b.value_ty(z)?, val(z)));
                        }
                        _ => slot.exposed = true,
                    }
                    continue;
                }
                if p.proj.is_empty() && !slot.fields.is_empty() {
                    if z == ReadMode::Move as u32 {
                        if let Fact::Record(base) = slot.base {
                            frozen.bases.insert(row, base);
                        }
                        for (k, (ty, v)) in std::mem::take(&mut slot.fields) {
                            super::charge();
                            frozen.changed.insert((row, k));
                            if let Some(bits) = v.bits() {
                                output.insert((row, k), (ty, bits));
                            }
                        }
                        slot.base = Fact::Unknown;
                    }
                    continue;
                }
                let mut x = slot.base;
                for (j, part) in p.proj.iter().enumerate() {
                    let Proj::Field(k) = part else {
                        x = Fact::Unknown;
                        break;
                    };
                    if j == 0
                        && let Some(&(_, f)) = slot.fields.get(k)
                    {
                        x = f;
                        continue;
                    }
                    let Fact::Record(r) = x else {
                        x = Fact::Unknown;
                        break;
                    };
                    x = val(*b.record(b.data[r as usize][1]).get(*k as usize)?);
                }
                x
            }
            _ => return None,
        };
    }
    if !sealed {
        frozen.cells.clear();
    }
    Some(output)
}
