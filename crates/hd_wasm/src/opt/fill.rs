//! Like LLVM's `LoopIdiomRecognize` (`processLoopStridedStore`), combine
//! adjacent stores of a repeated byte. Instead of alias analysis, require
//! that the entire passing path contains just two inductions and one
//! store. Version the capacity check so the other arm can do anything.
//! Run on final blocks, when locals and the store address are explicit.
//! <https://github.com/llvm/llvm-project/blob/main/llvm/lib/Transforms/Scalar/LoopIdiomRecognize.cpp>

use super::{Func, I, Ins, Remap, Structure};
use crate::module::HEAP;
use wasm_encoder::BlockType::Empty;

struct Fill {
    index: u32,
    limit: I,
    len: u32,
    cap: u32,
    base: u32,
    width: i32,
    byte: i32,
}

fn splat(value: I, store: I) -> Option<(i32, i32)> {
    let (bits, width, mem) = match (value, store) {
        (I::I32Const(v), I::I32Store8(m)) => (i64::from(v), 1, m),
        (I::I32Const(v), I::I32Store16(m)) => (i64::from(v), 2, m),
        (I::I32Const(v), I::I32Store(m)) => (i64::from(v), 4, m),
        (I::I64Const(v), I::I64Store(m)) => (v, 8, m),
        (I::F32Const(v), I::F32Store(m)) => (i64::from(v.bits()), 4, m),
        (I::F64Const(v), I::F64Store(m)) => (v.bits().cast_signed(), 8, m),
        _ => return None,
    };
    let bytes = bits.to_le_bytes();
    (mem.memory_index == HEAP && mem.offset == 0 && bytes[..width].iter().all(|&b| b == bytes[0]))
        .then_some((i32::try_from(width).ok()?, i32::from(bytes[0])))
}

fn plan(
    body: &[Ins],
    at: usize,
    structure: &std::cell::OnceCell<Option<Structure>>,
    visit: &mut impl FnMut(),
) -> Option<Fill> {
    use I::{
        Block, Br, BrIf, End, I32Add, I32Const, I32GeU, I32LeU, I32Mul, If, LocalGet, LocalSet,
        Loop,
    };
    use Ins::Op;
    let [
        Op(Block(Empty)),
        Op(Loop(Empty)),
        Op(LocalGet(index)),
        Op(limit),
        Op(I32GeU),
        Op(BrIf(1)),
        Op(LocalGet(read)),
        Op(I32Const(1)),
        Op(I32Add),
        Op(LocalSet(write)),
        Op(LocalGet(cap)),
        Op(LocalGet(len)),
        Op(I32LeU),
        Op(If(Empty)),
        rest @ ..,
    ] = body.get(at..)?
    else {
        return None;
    };
    let invariant = |x: &u32| x != index && x != len;
    if index != read
        || index != write
        || len == index
        || !invariant(cap)
        || !(matches!(limit, I32Const(_)) || matches!(limit, LocalGet(l) if invariant(l)))
    {
        return None;
    }
    // Only pay for the block index on seeing a candidate header.
    let s = structure
        .get_or_init(|| Structure::new(body, visit))
        .as_ref()?;
    let guard = body.len() - rest.len() - 1;
    if s.otherwise(guard).is_some() {
        return None;
    }
    let [Op(LocalGet(base)), Op(LocalGet(slot)), tail @ ..] = &body[s.end[guard] + 1..] else {
        return None;
    };
    let (stride, tail) = match tail {
        [Op(I32Const(n)), Op(I32Mul), rest @ ..] => (*n, rest),
        _ => (1, tail),
    };
    let [
        Op(I32Add),
        Op(value),
        Op(store),
        Op(LocalGet(old)),
        Op(I32Const(1)),
        Op(I32Add),
        Op(LocalSet(new)),
        Op(Br(0)),
        Op(End),
        Op(End),
        ..,
    ] = tail
    else {
        return None;
    };
    let (width, byte) = splat(*value, *store)?;
    (stride == width && slot == len && old == len && new == len && invariant(base)).then_some(
        Fill {
            index: *index,
            limit: *limit,
            len: *len,
            cap: *cap,
            base: *base,
            width,
            byte,
        },
    )
}

impl Fill {
    fn emit(&self, out: &mut Vec<Ins>) {
        use I::{
            Br, End, I32Add, I32And, I32Const, I32LtU, I32Mul, I32Sub, I64Add, I64Const,
            I64ExtendI32U, I64LeU, I64LtU, I64Mul, I64Shl, If, LocalGet, LocalSet, MemoryFill,
            MemorySize,
        };
        let trips = [self.limit, LocalGet(self.index), I32Sub];
        let end = || {
            [LocalGet(self.len), I64ExtendI32U]
                .into_iter()
                .chain(trips)
                .chain([I64ExtendI32U, I64Add])
        };
        // index < limit makes the subtraction exact. Widen before adding
        // len and scaling. A strict end bound also excludes a 4 GiB fill
        // whose byte count would wrap. Otherwise fall through unchanged,
        // preserving even the stores before a trap.
        out.extend(
            [LocalGet(self.index), self.limit, I32LtU]
                .into_iter()
                .chain(end())
                .chain([LocalGet(self.cap), I64ExtendI32U, I64LeU, I32And])
                .chain(end())
                .chain([
                    I64Const(i64::from(self.width)),
                    I64Mul,
                    LocalGet(self.base),
                    I64ExtendI32U,
                    I64Add,
                    MemorySize(HEAP),
                    I64ExtendI32U,
                    I64Const(16),
                    I64Shl,
                    I64LtU,
                    I32And,
                    If(Empty),
                    LocalGet(self.base),
                    LocalGet(self.len),
                    I32Const(self.width),
                    I32Mul,
                    I32Add,
                    I32Const(self.byte),
                ])
                .chain(trips)
                .chain([
                    I32Const(self.width),
                    I32Mul,
                    MemoryFill(HEAP),
                    LocalGet(self.len),
                ])
                .chain(trips)
                .chain([
                    I32Add,
                    LocalSet(self.len),
                    self.limit,
                    LocalSet(self.index),
                    Br(1),
                    End,
                ])
                .map(Ins::Op),
        );
    }
}

/// Cost: one fixed window per instruction, one shared block index and
/// one forward copy. Even nested growth arms are never rescanned.
pub fn run(f: &mut Func, visit: &mut impl FnMut()) -> bool {
    let structure = std::cell::OnceCell::new();
    let mut plans = Vec::new();
    for (at, ins) in f.body.iter().enumerate() {
        visit();
        if matches!(ins, Ins::Op(I::Block(Empty)))
            && let Some(fill) = plan(&f.body, at, &structure, visit)
        {
            plans.push((at + 1, fill));
        }
    }
    if plans.is_empty() {
        return false;
    }
    let mut origins = Remap::new(f.origins.as_deref());
    let mut out = Vec::with_capacity(f.body.len());
    let mut start = 0;
    for (at, fill) in plans {
        out.extend_from_slice(&f.body[start..at]);
        origins.copy(start..at);
        let before = out.len();
        fill.emit(&mut out);
        origins.merged(at..at + 1, out.len() - before);
        start = at;
    }
    out.extend_from_slice(&f.body[start..]);
    origins.copy(start..f.body.len());
    f.body = out;
    origins.finish(f);
    true
}
