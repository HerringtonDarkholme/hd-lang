//! Dense choices of scalar constants become immutable lookup tables.
//! The final row preserves the original else for every out-of-range input.
use crate::module::{DataAddr, Func, HEAP, Ins, Val, Word, mem};
use crate::op::Op as I;
use wasm_encoder::{BlockType, ValType};

/// A table entry's type, the local it sets (`None` for the choice's
/// result) and its words, low then high, either a static address.
type Value = (Val, Option<u32>, [Word; 2]);

#[derive(Clone)]
struct Row {
    values: Vec<Value>,
}

fn scalar(ins: Ins) -> Option<(Val, [Word; 2])> {
    let (ty, bits) = match ins {
        Ins::Op(I::I32Const(v)) => (Val::I32, u64::from(v.cast_unsigned())),
        Ins::Op(I::I64Const(v)) => (Val::I64, v.cast_unsigned()),
        Ins::Op(I::F32Const(v)) => (Val::F32, u64::from(v.bits())),
        Ins::Op(I::F64Const(v)) => (Val::F64, v.bits()),
        Ins::Static(at) => return Some((Val::I32, [Word::Static(at), Word::Number(0)])),
        Ins::Static64(words) => return Some((Val::I64, words.map(Word::from))),
        _ => return None,
    };
    let [a, b, c, d, e, f, g, h] = bits.to_le_bytes();
    let words = [[a, b, c, d], [e, f, g, h]].map(|w| Word::Number(i32::from_le_bytes(w)));
    Some((ty, words))
}

fn row(body: &[Ins], suffix: &[Ins], result: Option<Val>) -> Option<Row> {
    let mut stack = Vec::new();
    let mut values = Vec::new();
    for &ins in body.iter().chain(suffix) {
        if let Some(value) = scalar(ins) {
            stack.push(value);
        } else {
            match ins {
                Ins::Op(I::LocalSet(local)) => {
                    let (ty, bits) = stack.pop()?;
                    values.push((ty, Some(local), bits));
                }
                Ins::Op(I::Drop) => {
                    stack.pop()?;
                }
                _ => return None,
            }
        }
    }
    match (result, stack.as_slice()) {
        (Some(want), &[(ty, bits)]) if want == ty => values.push((ty, None, bits)),
        (None, []) => {}
        _ => return None,
    }
    (!values.is_empty()).then_some(Row { values })
}

fn condition(body: &[Ins], start: usize, case: u32) -> Option<(u32, usize)> {
    let Ins::Op(I::LocalGet(local)) = *body.get(start)? else {
        return None;
    };
    if case == 0 && matches!(body.get(start + 1), Some(Ins::Op(I::I32Eqz))) {
        Some((local, start + 2))
    } else if matches!(body.get(start + 1), Some(Ins::Op(I::I32Const(value))) if value.cast_unsigned() == case)
        && matches!(body.get(start + 2), Some(Ins::Op(I::I32Eq)))
    {
        Some((local, start + 3))
    } else {
        None
    }
}

fn links(body: &[Ins]) -> Vec<Option<(usize, usize)>> {
    let mut result = vec![None; body.len()];
    let mut stack = Vec::new();
    for (at, ins) in body.iter().enumerate() {
        match ins {
            Ins::Op(I::If(_)) => stack.push((at, None)),
            Ins::Op(I::Block(_) | I::Loop(_)) => stack.push((usize::MAX, None)),
            Ins::Op(I::Else) => {
                if let Some((_, otherwise)) = stack.last_mut() {
                    *otherwise = Some(at);
                }
            }
            Ins::Op(I::End) => {
                if let Some((open, Some(otherwise))) = stack.pop()
                    && open != usize::MAX
                {
                    result[open] = Some((otherwise, at));
                }
            }
            _ => {}
        }
    }
    result
}

/// Wasm32 layout facts validated before the original branch body is changed.
/// As in `rustc_abi`'s `Size::checked_add`, arithmetic failure leaves the optional
/// rewrite unapplied; the original scalar choice remains executable.
struct Layout {
    columns: Vec<(Val, Option<u32>, u32)>,
    stride: u32,
    align: u32,
    bytes: usize,
}

impl Layout {
    fn new(values: &[Value], rows: usize) -> Option<Self> {
        let (mut stride, mut align) = (0u32, 4u32);
        let mut columns = Vec::with_capacity(values.len());
        // cost: the existing single column-layout walk; one stored offset per
        // column, with no additional row traversal, retry or recursion.
        for &(ty, local, _) in values {
            let width = if matches!(ty, Val::I64 | Val::F64) {
                8
            } else {
                4
            };
            align = align.max(width);
            stride = stride.checked_next_multiple_of(width)?;
            let offset = stride;
            stride = stride.checked_add(width)?;
            columns.push((ty, local, offset));
        }
        stride = stride.checked_next_multiple_of(align)?;
        // A table is static data, which a 32-bit memory holds.
        let bytes = usize::try_from(stride)
            .ok()?
            .checked_mul(rows)
            .filter(|&b| u32::try_from(b).is_ok())?;
        Some(Self {
            columns,
            stride,
            align,
            bytes,
        })
    }
}

struct Choice {
    end: usize,
    local: u32,
    rows: Vec<Row>,
    last: u32,
    layout: Layout,
}

fn choice(body: &[Ins], spans: &[Option<(usize, usize)>], start: usize) -> Option<Choice> {
    let (local, first) = condition(body, start, 0)?;
    let result = match *body.get(first)? {
        Ins::Op(I::If(BlockType::Empty)) => None,
        Ins::Op(I::If(BlockType::Result(ty))) => Some(match ty {
            ValType::I32 => Val::I32,
            ValType::I64 => Val::I64,
            ValType::F32 => Val::F32,
            ValType::F64 => Val::F64,
            _ => return None,
        }),
        _ => return None,
    };
    let end = spans.get(first)?.as_ref()?.1;
    let mut rows = Vec::new();
    let mut current = first;
    let mut suffix = Vec::new();
    let last = loop {
        let (otherwise, close) = spans.get(current)?.as_ref().copied()?;
        rows.push(row(&body[current + 1..otherwise], &suffix, result)?);
        let next = otherwise + 1;
        let case = u32::try_from(rows.len()).ok()?;
        if let Some((same, inner)) = condition(body, next, case)
            && same == local
            && let Some((_, inner_end)) = spans.get(inner).copied().flatten()
            && inner_end < close
        {
            let mut tail = body[inner_end + 1..close].to_vec();
            tail.extend(suffix);
            suffix = tail;
            current = inner;
        } else {
            rows.push(row(&body[next..close], &suffix, result)?);
            // `case` is the checked index of this default row. Carry it
            // through emission rather than converting the row count again.
            break case;
        }
    };
    // One binary choice is already a cheap native select. Tables represent
    // multiway selections, with at least two explicit cases and the else.
    if rows.len() < 3 {
        return None;
    }
    // A result the next instruction drops needs no column.
    let mut end = end;
    if result.is_some()
        && matches!(body.get(end + 1), Some(Ins::Op(I::Drop)))
        && rows[0].values.len() > 1
    {
        for r in &mut rows {
            r.values.retain(|v| v.1.is_some());
        }
        end += 1;
    }
    let columns = &rows[0].values;
    if rows.iter().any(|r| {
        r.values.len() != columns.len()
            || r.values
                .iter()
                .zip(columns)
                .any(|(a, b)| (a.0, a.1) != (b.0, b.1))
    }) {
        return None;
    }
    let layout = Layout::new(columns, rows.len())?;
    Some(Choice {
        end,
        local,
        rows,
        last,
        layout,
    })
}

/// Rewrites pure constant decisions only. Calls, stores, arbitrary branches,
/// and reads of other locals cannot become table entries.
/// A table's entries are a static record ([`crate::module::Module::static_record`]),
/// whose address words hold the entries that are static addresses.
pub(crate) fn lower(
    f: &mut Func,
    mut allocate: impl FnMut(&[u8], u32, &[(u32, DataAddr)]) -> DataAddr,
) -> bool {
    if f.raw.is_some() || !f.body.iter().any(|i| matches!(i, Ins::Op(I::If(_)))) {
        return false;
    }
    let body = &f.body;
    let spans = links(body);
    let mut plans = Vec::new();
    let mut at = 0;
    while at < body.len() {
        if let Some(found) = choice(body, &spans, at) {
            let end = found.end;
            plans.push((at, end + 1, found));
            at = end + 1;
        } else {
            at += 1;
        }
    }
    if plans.is_empty() {
        return false;
    }
    let original = std::mem::take(&mut f.body);
    let origins = f.origins.as_mut().map(std::mem::take);
    let outer = f.origin_at;
    let mut consumed = 0;
    for (start, end, plan) in plans {
        for at in consumed..start {
            f.origin_at = origins.as_ref().and_then(|o| o[at]);
            f.push(original[at]);
        }
        f.origin_at = origins.as_ref().and_then(|o| o[start]);
        let Layout {
            columns,
            stride,
            align,
            bytes,
        } = plan.layout;
        let mut bytes = vec![0; bytes];
        let mut pointers = Vec::new();
        // The layout checked the host allocation size before body mutation.
        let row_stride = stride as usize;
        for (row, values) in plan.rows.iter().enumerate() {
            for ((_, _, word), (ty, _, offset)) in values.values.iter().zip(&columns) {
                let width = if matches!(ty, Val::I64 | Val::F64) {
                    8
                } else {
                    4
                };
                let at = row * row_stride + *offset as usize;
                for (k, w) in word.iter().take(width / 4).enumerate() {
                    let at = at + 4 * k;
                    let bits = match *w {
                        Word::Number(n) => n,
                        Word::Static(target) => {
                            // ruled out: the table's size fits a `u32`
                            // (`Layout::new`), so each entry's offset does.
                            let at = crate::emit::required(u32::try_from(at).ok(), "a table entry");
                            pointers.push((at, target));
                            0
                        }
                    };
                    bytes[at..at + 4].copy_from_slice(&bits.to_le_bytes());
                }
            }
        }
        let address = allocate(&bytes, align, &pointers);
        let last = plan.last;
        let slot = f.local(Val::I32);
        f.get(plan.local);
        f.u32(last);
        f.get(plan.local);
        f.u32(last);
        f.op(I::I32LtU);
        f.op(I::Select);
        f.u32(stride);
        f.op(I::I32Mul);
        f.static_addr(address);
        f.op(I::I32Add);
        f.set(slot);
        for (ty, local, offset) in columns {
            f.get(slot);
            let load = mem(
                HEAP,
                u64::from(offset),
                if matches!(ty, Val::I64 | Val::F64) {
                    3
                } else {
                    2
                },
            );
            f.op(I::load(ty, load));
            if let Some(local) = local {
                f.set(local);
            }
        }
        consumed = end;
    }
    for at in consumed..original.len() {
        f.origin_at = origins.as_ref().and_then(|o| o[at]);
        f.push(original[at]);
    }
    f.origin_at = outer;
    f.rebuild_callees();
    true
}
