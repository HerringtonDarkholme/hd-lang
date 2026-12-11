//! Byte-search loop idiom recognition (#2921): an innermost loop that only
//! advances an index over bytes until one is in a set, or equals an
//! invariant byte, skips ahead 16 bytes at a time in SIMD128.
//!
//! The loop is read by evaluating one iteration symbolically. Every exit
//! of the iteration must be one of:
//! - a limit: the index reaching an invariant bound, `i >= x` (a loop's
//!   test, or a bounds check's panic);
//! - a byte test: a function of the byte at `base + i`, every constant
//!   test gathering into one 256-bit set, or that byte equal to an
//!   invariant needle;
//!
//! and everything else on the path to the backedge must be pure: local
//! writes and arithmetic, and loads of invariant addresses (the path holds
//! no store, call or other effect, so memory is invariant too). Each local
//! the iteration carries into the next is an induction variable that steps
//! by a constant, the index by 1; any other local it writes is written
//! before it is read and is not read after the loop.
//!
//! So every iteration whose index is below every limit and whose byte is
//! outside the set does nothing but step the induction variables. Before
//! the backedge, after one ordinary iteration, a block computes the limits
//! in the order the iteration tests them, skips when the index already
//! reaches one, and else tests 16 bytes at a time while 16 remain below
//! every limit: the first byte in the set sets the index there. It steps
//! every other induction variable by the same count, and the original loop
//! runs on from that index: its next iteration takes the exit the original
//! would, with the same value and the same side effects, and fewer than 16
//! bytes before a limit are its own, so a limit's exit or panic is too.
//! The block reads only bytes below every limit, each of which the
//! original loop reads when it gets that far.
//!
//! When every byte test leaves by a plain branch to one label, before the
//! iteration writes a carried local, the block branches there itself on a
//! match: the iteration at the found index would leave there with the same
//! locals, since a match is below every limit.
//!
//! This is LLVM's `LoopIdiomVectorize` (`recognizeByteCompare`,
//! `recognizeFindFirstByte`), which also emits its vector loop in place
//! and keeps the original loop as the scalar fallback; in place, nothing
//! is live across a call and a leaf function stays a leaf. hd differs in
//! three places: the vector loop advances the loop rather than replacing
//! its exits, so no exit or value needs rewiring outside the direct case;
//! the byte tests are any function of the byte, evaluated for all 256
//! values, and lowered to the compares of [`crate::scan`]'s classifier
//! rather than fixed compare shapes; and no page check guards a load,
//! because none reads past the limit and Wasm memory has no pages to fault
//! on below its size.
//!
//! Cost: O(N) per function. The structure and read counts are one pass;
//! only innermost loops are read, so their bodies are disjoint; each
//! instruction of one is evaluated once, a byte table operation over 256
//! values. The block emits each invariant value once, and a constant set's
//! classifier costs at most 256 candidate compares per set.

use hd_base::{HashMap, HashSet, SliceSort as _};
use wasm_encoder::{BlockType::Empty, MemArg};

use super::bounds::Structure;
use super::{Func, I, Ins, Remap};
use crate::module::HEAP;
use crate::op::simd;
use crate::scan::{Atom, cover};

/// An invariant value the block recomputes: a local the loop never
/// writes, a sum, or a load of an invariant address.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Node {
    Local(u32),
    Add(u32, u32),
    /// A load of `width` (`Load::*`) from `addr + k`, at `offset`.
    Load {
        width: Load,
        addr: Option<u32>,
        k: i32,
        offset: u64,
        align: u32,
        memory: u32,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Load {
    Word,
    Half(bool),
    Byte(bool),
}

/// An invariant node plus a constant; no node is the constant alone.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Inv {
    node: Option<u32>,
    k: i32,
}

/// A value of the iteration, as a function of its start.
#[derive(Clone)]
enum Val {
    /// `inv`, plus induction variable `iv`'s value at the iteration start.
    Lin {
        inv: Inv,
        iv: Option<u32>,
    },
    /// A function of the byte read, by byte value; whether it is the
    /// unsigned byte itself.
    Tab(Box<[i32; 256]>, bool),
    /// The byte equals (`eq`) or differs from an invariant needle.
    Needle {
        needle: Inv,
        eq: bool,
    },
    /// Induction variable `iv` at or above (`ge`) or below invariant `x`.
    Limit {
        iv: u32,
        x: Inv,
        ge: bool,
    },
    Any,
}

impl Val {
    const fn constant(k: i32) -> Self {
        Self::Lin {
            inv: Inv { node: None, k },
            iv: None,
        }
    }
    fn as_const(&self) -> Option<i32> {
        match self {
            Self::Lin {
                inv: Inv { node: None, k },
                iv: None,
            } => Some(*k),
            _ => None,
        }
    }
    /// The 256 values, a constant's alike.
    fn table(&self) -> Option<[i32; 256]> {
        match self {
            Self::Tab(t, _) => Some(**t),
            _ => self.as_const().map(|k| [k; 256]),
        }
    }
}

/// What one loop becomes: the block before its backedge.
struct Plan {
    backedge: usize,
    index: u32,
    /// The other induction variables and their steps.
    steps: Vec<(u32, i32)>,
    limits: Vec<Inv>,
    base: Inv,
    needle: Option<Inv>,
    set: [u64; 4],
    nodes: Vec<Node>,
    /// The label a match leaves to, counted from just outside the loop;
    /// `None` when the loop must run on to its exit.
    direct: Option<u32>,
}

/// How one exit of the iteration leaves: `Some(label)` for a plain branch
/// with nothing on the stack, counted from just outside the loop.
type Leave = Option<u32>;

pub fn run(f: &mut Func) -> bool {
    rewrite(f, &mut || {})
}

/// Rewrites every byte-search loop of `f`; `visit` counts the
/// instructions examined.
pub fn rewrite(f: &mut Func, visit: &mut impl FnMut()) -> bool {
    if !f.body.iter().any(|ins| {
        visit();
        matches!(ins, Ins::Op(I::I32Load8U(_) | I::I32Load8S(_)))
    }) {
        return false;
    }
    let Some(s) = Structure::new(&f.body, visit) else {
        return false;
    };
    let mut reads = vec![0usize; f.params.len() + f.locals.len()];
    for ins in &f.body {
        visit();
        if let Ins::Op(I::LocalGet(l)) = ins
            && let Some(n) = reads.get_mut(*l as usize)
        {
            *n += 1;
        }
    }
    let mut plans = Vec::new();
    for at in 0..f.body.len() {
        visit();
        if matches!(f.body[at], Ins::Op(I::Loop(Empty)))
            && s.loops[s.end[at]] == s.loops[at + 1]
            && let Some(p) = plan(f, &s, at, &reads, visit)
        {
            plans.push(p);
        }
    }
    if plans.is_empty() {
        return false;
    }
    crate::work::byte_searches(plans.len());
    let mut origins = Remap::new(f.origins.as_deref());
    let source = std::mem::take(&mut f.body);
    let mut out = Vec::with_capacity(source.len() + 40 * plans.len());
    let mut at = 0;
    for p in &plans {
        out.extend_from_slice(&source[at..p.backedge]);
        origins.copy(at..p.backedge);
        let before = out.len();
        skip_block(f, p, &mut out);
        origins.merged(p.backedge..p.backedge + 1, out.len() - before);
        at = p.backedge;
    }
    out.extend_from_slice(&source[at..]);
    origins.copy(at..source.len());
    f.body = out;
    origins.finish(f);
    f.rebuild_callees();
    true
}

/// The symbolic iteration of one innermost loop.
struct Walk<'a> {
    nodes: Vec<Node>,
    ids: HashMap<Node, u32>,
    /// Locals the iteration writes outside its exits.
    written: HashSet<u32>,
    /// Their values so far in this iteration.
    now: HashMap<u32, Val>,
    /// Those read before this iteration writes them.
    carried: HashSet<u32>,
    index: Option<u32>,
    limits: Vec<Inv>,
    /// How the byte tests leave: `Some(Some(label))` while all leave plainly
    /// to one label.
    byte_leave: Option<Leave>,
    /// The last byte test's place on the path.
    last_test: usize,
    /// Each local's first write on the path.
    first_write: HashMap<u32, usize>,
    seen: HashSet<Inv>,
    /// The byte's address, without the index.
    byte: Option<Inv>,
    set: [u64; 4],
    needle: Option<Inv>,
    tested: bool,
    reads: HashMap<u32, usize>,
    visit: &'a mut dyn FnMut(),
}

fn plan(
    f: &Func,
    s: &Structure,
    loop_at: usize,
    reads: &[usize],
    visit: &mut impl FnMut(),
) -> Option<Plan> {
    let body = &f.body;
    let end = s.end[loop_at];
    let backedge = end.checked_sub(1)?;
    if !matches!(body[backedge], Ins::Op(I::Br(0))) || backedge <= loop_at {
        return None;
    }
    let mut w = Walk {
        nodes: Vec::new(),
        ids: HashMap::default(),
        written: HashSet::default(),
        now: HashMap::default(),
        carried: HashSet::default(),
        index: None,
        limits: Vec::new(),
        byte_leave: None,
        last_test: 0,
        first_write: HashMap::default(),
        seen: HashSet::default(),
        byte: None,
        set: [0; 4],
        needle: None,
        tested: false,
        reads: HashMap::default(),
        visit,
    };
    // The locals written outside the exits; the exits are skipped whole.
    let mut at = loop_at + 1;
    while at < backedge {
        (w.visit)();
        if let Ins::Op(I::If(_)) = body[at] {
            at = s.end[at];
        } else if let Ins::Op(I::LocalSet(l) | I::LocalTee(l)) = body[at] {
            w.written.insert(l);
        }
        at += 1;
    }
    let mut stack: Vec<Val> = Vec::new();
    // The `end`s of the blocks open on the path.
    let mut blocks: Vec<usize> = Vec::new();
    let mut at = loop_at + 1;
    while at < backedge {
        (w.visit)();
        let Ins::Op(op) = body[at] else {
            return None;
        };
        match op {
            I::I32Const(k) => stack.push(Val::constant(k)),
            I::LocalGet(l) => {
                *w.reads.entry(l).or_default() += 1;
                let v = w.get(l);
                stack.push(v);
            }
            I::LocalSet(l) => {
                let v = stack.pop()?;
                w.now.insert(l, v);
                w.first_write.entry(l).or_insert(at);
            }
            I::LocalTee(l) => {
                let v = stack.last()?.clone();
                w.now.insert(l, v);
                w.first_write.entry(l).or_insert(at);
            }
            I::Drop => {
                stack.pop()?;
            }
            I::I32Eqz => {
                let v = stack.pop()?;
                stack.push(eqz(v));
            }
            I::I32Add
            | I::I32Sub
            | I::I32Mul
            | I::I32And
            | I::I32Or
            | I::I32Xor
            | I::I32Shl
            | I::I32ShrU
            | I::I32ShrS
            | I::I32Eq
            | I::I32Ne
            | I::I32LtU
            | I::I32LtS
            | I::I32GtU
            | I::I32GtS
            | I::I32LeU
            | I::I32LeS
            | I::I32GeU
            | I::I32GeS => {
                let b = stack.pop()?;
                let a = stack.pop()?;
                stack.push(w.binary(op, &a, &b));
            }
            I::I32Load(m) => w.load(&mut stack, Load::Word, m)?,
            I::I32Load16U(m) => w.load(&mut stack, Load::Half(false), m)?,
            I::I32Load16S(m) => w.load(&mut stack, Load::Half(true), m)?,
            I::I32Load8U(m) => w.load(&mut stack, Load::Byte(false), m)?,
            I::I32Load8S(m) => w.load(&mut stack, Load::Byte(true), m)?,
            // A block on the path: its `br`s jump forward to an `end`, and
            // what follows one up to its target is off the path.
            I::Block(Empty) => blocks.push(s.end[at]),
            I::End if blocks.last() == Some(&at) => {
                blocks.pop();
            }
            I::Br(k) if (k as usize) < blocks.len() => {
                let target = blocks.len() - 1 - k as usize;
                at = blocks[target];
                blocks.truncate(target + 1);
                continue;
            }
            // A branch past the loop's own label leaves it.
            I::BrIf(k) if k as usize > blocks.len() => {
                let cond = stack.pop()?;
                // ruled out: k > blocks.len(), so the label is below k.
                let label = u32::try_from(k as usize - blocks.len() - 1).unwrap_or(k);
                w.exit(cond, stack.is_empty().then_some(label), at)?;
            }
            I::If(Empty) if !s.has_else[at] => {
                let cond = stack.pop()?;
                w.exit_body(f, at + 1, s.end[at], blocks.len())?;
                w.exit(cond, None, at)?;
                at = s.end[at];
            }
            _ => return None,
        }
        at += 1;
    }
    if !blocks.is_empty() {
        return None;
    }
    // ruled out: the walk names the index whenever it records a limit or a
    // byte, and a search has both.
    let index = w.index?;
    if w.limits.is_empty() || !w.tested || (w.needle.is_some() && w.set != [0; 4]) {
        return None;
    }
    let mut steps = Vec::new();
    for &l in &w.carried {
        let Some(Val::Lin {
            inv: Inv { node: None, k },
            iv: Some(iv),
        }) = w.now.get(&l)
        else {
            return None;
        };
        if *iv != l {
            return None;
        }
        if l == index {
            if *k != 1 {
                return None;
            }
        } else if *k != 0 {
            steps.push((l, *k));
        }
    }
    if !w.carried.contains(&index) {
        return None;
    }
    // Any other local the iteration writes is its own: no read outside the
    // loop can see how many iterations wrote it.
    for &l in &w.written {
        if !w.carried.contains(&l)
            && w.reads.get(&l).copied().unwrap_or(0) != reads.get(l as usize).copied().unwrap_or(0)
        {
            return None;
        }
    }
    steps.sort_stable();
    let base = w.byte?;
    // A match leaves by the byte tests' label when they all leave there
    // before any carried local is written.
    let written = w
        .carried
        .iter()
        .filter_map(|l| w.first_write.get(l))
        .min()
        .copied()
        .unwrap_or(usize::MAX);
    let direct = w.byte_leave.flatten().filter(|_| w.last_test < written);
    Some(Plan {
        backedge,
        index,
        steps,
        limits: w.limits,
        base,
        needle: w.needle,
        set: w.set,
        nodes: w.nodes,
        direct,
    })
}

impl Walk<'_> {
    fn node(&mut self, n: Node) -> u32 {
        if let Some(&id) = self.ids.get(&n) {
            return id;
        }
        // ruled out: one node per instruction of a body under 2^32.
        let id = u32::try_from(self.nodes.len()).unwrap_or(u32::MAX);
        self.nodes.push(n);
        self.ids.insert(n, id);
        id
    }

    fn get(&mut self, l: u32) -> Val {
        if let Some(v) = self.now.get(&l) {
            return v.clone();
        }
        if self.written.contains(&l) {
            self.carried.insert(l);
            return Val::Lin {
                inv: Inv { node: None, k: 0 },
                iv: Some(l),
            };
        }
        let node = self.node(Node::Local(l));
        Val::Lin {
            inv: Inv {
                node: Some(node),
                k: 0,
            },
            iv: None,
        }
    }

    /// The induction variable of the index: the first one a limit or the
    /// byte's address names, and every later one must agree.
    fn index(&mut self, iv: u32) -> Option<()> {
        match self.index {
            Some(i) if i != iv => None,
            _ => {
                self.index = Some(iv);
                Some(())
            }
        }
    }

    fn load(&mut self, stack: &mut Vec<Val>, width: Load, m: MemArg) -> Option<()> {
        let addr = stack.pop()?;
        let Val::Lin { inv, iv } = addr else {
            stack.push(Val::Any);
            return Some(());
        };
        match (iv, width) {
            (None, _) => {
                let node = self.node(Node::Load {
                    width,
                    addr: inv.node,
                    k: inv.k,
                    offset: m.offset,
                    align: m.align,
                    memory: m.memory_index,
                });
                stack.push(Val::Lin {
                    inv: Inv {
                        node: Some(node),
                        k: 0,
                    },
                    iv: None,
                });
            }
            (Some(iv), Load::Byte(signed)) if m.memory_index == HEAP && inv.node.is_some() => {
                let k = i64::from(inv.k) + i64::try_from(m.offset).ok()?;
                // The scan's base must not wrap below the address.
                let base = Inv {
                    node: inv.node,
                    k: i32::try_from(k).ok().filter(|k| *k >= 0)?,
                };
                self.index(iv)?;
                if self.byte.is_some_and(|b| b != base) {
                    return None;
                }
                self.byte = Some(base);
                let table: [i32; 256] = std::array::from_fn(|b| {
                    // ruled out: b < 256.
                    let b = u8::try_from(b).unwrap_or(0);
                    if signed {
                        i32::from(b.cast_signed())
                    } else {
                        i32::from(b)
                    }
                });
                stack.push(Val::Tab(Box::new(table), !signed));
            }
            _ => stack.push(Val::Any),
        }
        Some(())
    }

    fn binary(&mut self, op: I, a: &Val, b: &Val) -> Val {
        if let (Some(x), Some(y)) = (a.as_const(), b.as_const()) {
            return apply(op, x, y).map_or(Val::Any, Val::constant);
        }
        if matches!(a, Val::Tab(..)) || matches!(b, Val::Tab(..)) {
            if let (Some(x), Some(y)) = (a.table(), b.table()) {
                let mut out = [0; 256];
                for k in 0..256 {
                    let Some(v) = apply(op, x[k], y[k]) else {
                        return Val::Any;
                    };
                    out[k] = v;
                }
                return Val::Tab(Box::new(out), false);
            }
            // The byte against an invariant needle.
            let (byte, other) = if matches!(a, Val::Tab(..)) {
                (a, b)
            } else {
                (b, a)
            };
            if let (
                Val::Tab(_, true),
                Val::Lin {
                    inv: needle @ Inv { node: Some(_), .. },
                    iv: None,
                },
            ) = (byte, other)
                && matches!(op, I::I32Eq | I::I32Ne)
            {
                return Val::Needle {
                    needle: *needle,
                    eq: matches!(op, I::I32Eq),
                };
            }
            return Val::Any;
        }
        let (Val::Lin { inv: x, iv: xi }, Val::Lin { inv: y, iv: yi }) = (&a, &b) else {
            return Val::Any;
        };
        let (x, y, xi, yi) = (*x, *y, *xi, *yi);
        match op {
            I::I32Add => {
                if xi.is_some() && yi.is_some() {
                    return Val::Any;
                }
                let node = match (x.node, y.node) {
                    (Some(p), Some(q)) => Some(self.node(Node::Add(p, q))),
                    (p, q) => p.or(q),
                };
                Val::Lin {
                    inv: Inv {
                        node,
                        k: x.k.wrapping_add(y.k),
                    },
                    iv: xi.or(yi),
                }
            }
            I::I32Sub => match b.as_const() {
                Some(c) => Val::Lin {
                    inv: Inv {
                        node: x.node,
                        k: x.k.wrapping_sub(c),
                    },
                    iv: xi,
                },
                None => Val::Any,
            },
            // The index against an invariant bound.
            I::I32LtU | I::I32GeU | I::I32GtU | I::I32LeU => {
                let zero = Inv { node: None, k: 0 };
                // `i < x` and `x > i` keep looping; `i >= x` and `x <= i`
                // reach the bound.
                let (iv, bound, ge) = match (xi, yi, op) {
                    (Some(iv), None, I::I32LtU | I::I32GeU) if x == zero => {
                        (iv, y, matches!(op, I::I32GeU))
                    }
                    (None, Some(iv), I::I32GtU | I::I32LeU) if y == zero => {
                        (iv, x, matches!(op, I::I32LeU))
                    }
                    _ => return Val::Any,
                };
                Val::Limit { iv, x: bound, ge }
            }
            _ => Val::Any,
        }
    }

    /// An exit taken when `cond` is nonzero, at `at` on the path, which
    /// leaves as `leave` says (it matters for byte tests only).
    fn exit(&mut self, cond: Val, leave: Leave, at: usize) -> Option<()> {
        match cond {
            // Every limit comes before the first byte test, so the block
            // evaluates the limits only where the iteration would.
            Val::Limit { iv, x, ge: true } if !self.tested => {
                self.index(iv)?;
                if self.seen.insert(x) {
                    self.limits.push(x);
                }
            }
            Val::Tab(t, _) => {
                for (b, v) in t.iter().enumerate() {
                    if *v != 0 {
                        self.set[b / 64] |= 1 << (b % 64);
                    }
                }
                self.test(leave, at);
            }
            Val::Needle { needle, eq: true } if self.needle.is_none() => {
                self.needle = Some(needle);
                self.test(leave, at);
            }
            _ => return None,
        }
        Some(())
    }

    fn test(&mut self, leave: Leave, at: usize) {
        self.last_test = at;
        self.tested = true;
        self.byte_leave = match self.byte_leave {
            None => Some(leave),
            Some(before) => Some(before.filter(|_| before == leave)),
        };
    }

    /// Checks that `body[start..end]`, an `if`'s arm inside `open` blocks
    /// of the loop's body, leaves the loop on every path: it ends in a
    /// `return`, an `unreachable` or a branch out of the loop, and no
    /// branch in it reaches the `if`'s end, those blocks' or the loop.
    fn exit_body(&mut self, f: &Func, start: usize, end: usize, open: usize) -> Option<()> {
        let body = &f.body;
        let open = u32::try_from(open).ok()?;
        let leaves = |k: u32, nest: u32| k > nest + open + 1;
        let mut nest = 0u32;
        for at in start..end {
            (self.visit)();
            let Ins::Op(op) = &body[at] else { continue };
            if let I::Block(_) | I::Loop(_) | I::If(_) = *op {
                nest += 1;
            } else if let I::End = *op {
                nest = nest.checked_sub(1)?;
            } else if let I::Br(k) | I::BrIf(k) = *op {
                if k >= nest && !leaves(k, nest) {
                    return None;
                }
            } else if let I::BrTable(id, default) = *op {
                let ok = |k: u32| k < nest || leaves(k, nest);
                if !ok(default) || !f.label_list(id).iter().all(|&k| ok(k)) {
                    return None;
                }
            } else if let I::LocalGet(l) = *op {
                // A carried value the exit reads is the iteration's start.
                *self.reads.entry(l).or_default() += 1;
                if self.written.contains(&l) && !self.now.contains_key(&l) {
                    self.carried.insert(l);
                }
            }
        }
        match body.get(end.checked_sub(1)?)? {
            Ins::Op(I::Return | I::Unreachable) if end > start => Some(()),
            Ins::Op(I::Br(k)) if end > start && leaves(*k, 0) => Some(()),
            _ => None,
        }
    }
}

/// `i32.eqz` of `v`.
fn eqz(v: Val) -> Val {
    match v {
        Val::Limit { iv, x, ge } => Val::Limit { iv, x, ge: !ge },
        Val::Needle { needle, eq } => Val::Needle { needle, eq: !eq },
        Val::Tab(t, _) => Val::Tab(Box::new(t.map(|x| i32::from(x == 0))), false),
        v => v
            .as_const()
            .map_or(Val::Any, |k| Val::constant(i32::from(k == 0))),
    }
}

/// `op` on two i32 values, as Wasm defines it.
fn apply(op: I, x: i32, y: i32) -> Option<i32> {
    let (ux, uy) = (x.cast_unsigned(), y.cast_unsigned());
    Some(match op {
        I::I32Add => x.wrapping_add(y),
        I::I32Sub => x.wrapping_sub(y),
        I::I32Mul => x.wrapping_mul(y),
        I::I32And => x & y,
        I::I32Or => x | y,
        I::I32Xor => x ^ y,
        I::I32Shl => x.wrapping_shl(uy),
        I::I32ShrU => ux.wrapping_shr(uy).cast_signed(),
        I::I32ShrS => x.wrapping_shr(uy),
        I::I32Eq => i32::from(x == y),
        I::I32Ne => i32::from(x != y),
        I::I32LtU => i32::from(ux < uy),
        I::I32LtS => i32::from(x < y),
        I::I32GtU => i32::from(ux > uy),
        I::I32GtS => i32::from(x > y),
        I::I32LeU => i32::from(ux <= uy),
        I::I32LeS => i32::from(x <= y),
        I::I32GeU => i32::from(ux >= uy),
        I::I32GeS => i32::from(x >= y),
        _ => return None,
    })
}

/// Emits the block before `p`'s backedge.
fn skip_block(f: &mut Func, p: &Plan, out: &mut Vec<Ins>) {
    let op = |out: &mut Vec<Ins>, i: I| out.push(Ins::Op(i));
    let mut held: HashMap<u32, u32> = HashMap::default();
    op(out, I::Block(Empty));
    let limit = f.local(hd_layout::Val::I32);
    for (k, x) in p.limits.iter().enumerate() {
        value(f, p, &mut held, *x, out);
        let bound = if k == 0 {
            limit
        } else {
            f.local(hd_layout::Val::I32)
        };
        op(out, I::LocalSet(bound));
        for i in [
            I::LocalGet(p.index),
            I::LocalGet(bound),
            I::I32GeU,
            I::BrIf(0),
        ] {
            op(out, i);
        }
        if k > 0 {
            for i in [
                I::LocalGet(bound),
                I::LocalGet(limit),
                I::LocalGet(bound),
                I::LocalGet(limit),
                I::I32LtU,
                I::Select,
                I::LocalSet(limit),
            ] {
                op(out, i);
            }
        }
    }
    // A needle above 255 equals no byte.
    let needle = p.needle.map(|n| {
        let local = f.local(hd_layout::Val::I32);
        value(f, p, &mut held, n, out);
        for i in [I::LocalTee(local), I::I32Const(255), I::I32GtU, I::BrIf(0)] {
            op(out, i);
        }
        let lanes = f.local(hd_layout::Val::V128);
        for i in [
            I::LocalGet(local),
            I::Simd(simd::SPLAT, 0),
            I::LocalSet(lanes),
        ] {
            op(out, i);
        }
        lanes
    });
    let at = f.local(hd_layout::Val::I32);
    value(f, p, &mut held, p.base, out);
    op(out, I::LocalSet(at));
    let start = (!p.steps.is_empty()).then(|| {
        let start = f.local(hd_layout::Val::I32);
        op(out, I::LocalGet(p.index));
        op(out, I::LocalSet(start));
        start
    });
    let v = f.local(hd_layout::Val::V128);
    let mask = f.local(hd_layout::Val::I32);
    // Every other induction variable steps as the index did.
    let steps = |out: &mut Vec<Ins>| {
        let Some(start) = start else {
            return;
        };
        for &(iv, step) in &p.steps {
            for i in [
                I::LocalGet(iv),
                I::LocalGet(p.index),
                I::LocalGet(start),
                I::I32Sub,
            ] {
                op(out, i);
            }
            if step != 1 {
                op(out, I::I32Const(step));
                op(out, I::I32Mul);
            }
            op(out, I::I32Add);
            op(out, I::LocalSet(iv));
        }
    };
    // 16 bytes at a time while 16 remain below the limit.
    op(out, I::Block(Empty));
    op(out, I::Loop(Empty));
    for i in [
        I::LocalGet(limit),
        I::LocalGet(p.index),
        I::I32Sub,
        I::I32Const(16),
        I::I32LtU,
        I::BrIf(1),
        I::LocalGet(at),
        I::LocalGet(p.index),
        I::I32Add,
        I::SimdMem(simd::LOAD, BYTES),
        I::LocalSet(v),
    ] {
        op(out, i);
    }
    lanes(p, v, needle, out);
    for i in [
        I::Simd(simd::BITMASK[0], 0),
        I::LocalTee(mask),
        I::If(Empty),
        I::LocalGet(p.index),
        I::LocalGet(mask),
        I::I32Ctz,
        I::I32Add,
        I::LocalSet(p.index),
    ] {
        op(out, i);
    }
    match p.direct {
        // Out of the `if`, the vector loop, its block, this block and the
        // loop, to the label the match leaves to.
        Some(label) => {
            steps(out);
            op(out, I::Br(label + 5));
        }
        None => op(out, I::Br(2)),
    }
    for i in [
        I::End,
        I::LocalGet(p.index),
        I::I32Const(16),
        I::I32Add,
        I::LocalSet(p.index),
        I::Br(0),
        I::End,
        I::End,
    ] {
        op(out, i);
    }
    steps(out);
    op(out, I::End);
}

/// A 16-byte load from the heap at any alignment.
const BYTES: MemArg = MemArg {
    offset: 0,
    align: 0,
    memory_index: HEAP,
};

/// Pushes, for the 16 bytes in `v`, the lanes in `p`'s set or equal to the
/// splatted `needle`: [`crate::scan`]'s classifier, a few compares or the
/// set's bit table.
fn lanes(p: &Plan, v: u32, needle: Option<u32>, out: &mut Vec<Ins>) {
    let op = |out: &mut Vec<Ins>, i: I| out.push(Ins::Op(i));
    let splat = |b: u8| I::V128Const(u64::from_le_bytes([b; 8]), u64::from_le_bytes([b; 8]));
    let lt_u = simd::I8_EQ + 3;
    if let Some(n) = needle {
        for i in [I::LocalGet(v), I::LocalGet(n), I::Simd(simd::I8_EQ, 0)] {
            op(out, i);
        }
        return;
    }
    let Some(atoms) = cover(&p.set) else {
        // The table byte `b >> 3`: below 16 from the low half, else from
        // the high (a swizzle index of 16 or more gives 0); then its bit
        // `1 << (b & 7)`.
        let bits = u64::from_le_bytes(std::array::from_fn(|k| 1 << (k & 7)));
        for i in [
            I::V128Const(p.set[0], p.set[1]),
            I::LocalGet(v),
            I::I32Const(3),
            I::Simd(simd::SHR_U[0], 0),
            I::Simd(simd::SWIZZLE, 0),
            I::V128Const(p.set[2], p.set[3]),
            I::LocalGet(v),
            I::I32Const(3),
            I::Simd(simd::SHR_U[0], 0),
            splat(16),
            I::Simd(simd::XOR, 0),
            I::Simd(simd::SWIZZLE, 0),
            I::Simd(simd::OR, 0),
            I::V128Const(bits, bits),
            I::LocalGet(v),
            splat(7),
            I::Simd(simd::AND, 0),
            I::Simd(simd::SWIZZLE, 0),
            I::LocalTee(v),
            I::Simd(simd::AND, 0),
            I::LocalGet(v),
            I::Simd(simd::I8_EQ, 0),
        ] {
            op(out, i);
        }
        return;
    };
    if atoms.is_empty() {
        op(out, I::V128Const(0, 0));
    }
    for (n, atom) in atoms.iter().enumerate() {
        op(out, I::LocalGet(v));
        match *atom {
            Atom::Eq(value) => {
                op(out, splat(value));
                op(out, I::Simd(simd::I8_EQ, 0));
            }
            Atom::Below { flip, bound } => {
                if flip != 0 {
                    op(out, splat(flip));
                    op(out, I::Simd(simd::XOR, 0));
                }
                op(out, splat(bound));
                op(out, I::Simd(lt_u, 0));
            }
            Atom::Span { low, len } => {
                op(out, splat(low));
                op(out, I::Simd(simd::SUB[0], 0));
                op(out, splat(len));
                op(out, I::Simd(lt_u, 0));
            }
        }
        if n > 0 {
            op(out, I::Simd(simd::OR, 0));
        }
    }
}

/// Pushes invariant `x`, computing each node it needs once into a local
/// (`held`), in an explicit post-order: no recursion on the input's depth.
fn value(f: &mut Func, p: &Plan, held: &mut HashMap<u32, u32>, x: Inv, out: &mut Vec<Ins>) {
    let push = |out: &mut Vec<Ins>, held: &HashMap<u32, u32>, n: u32| match p.nodes[n as usize] {
        Node::Local(l) => out.push(Ins::Op(I::LocalGet(l))),
        // ruled out: every other node was held before its use.
        _ => out.push(Ins::Op(I::LocalGet(held.get(&n).copied().unwrap_or(0)))),
    };
    let Some(root) = x.node else {
        out.push(Ins::Op(I::I32Const(x.k)));
        return;
    };
    let mut work = vec![(root, false)];
    while let Some((n, ready)) = work.pop() {
        let node = p.nodes[n as usize];
        if matches!(node, Node::Local(_)) || held.contains_key(&n) {
            continue;
        }
        if !ready {
            work.push((n, true));
            if let Node::Add(a, b) = node {
                work.extend([(b, false), (a, false)]);
            } else if let Node::Load { addr: Some(a), .. } = node {
                work.push((a, false));
            }
            continue;
        }
        match node {
            Node::Add(a, b) => {
                push(out, held, a);
                push(out, held, b);
                out.push(Ins::Op(I::I32Add));
            }
            Node::Load {
                width,
                addr,
                k,
                offset,
                align,
                memory,
            } => {
                match addr {
                    Some(a) => {
                        push(out, held, a);
                        if k != 0 {
                            out.push(Ins::Op(I::I32Const(k)));
                            out.push(Ins::Op(I::I32Add));
                        }
                    }
                    None => out.push(Ins::Op(I::I32Const(k))),
                }
                let m = MemArg {
                    offset,
                    align,
                    memory_index: memory,
                };
                out.push(Ins::Op(match width {
                    Load::Word => I::I32Load(m),
                    Load::Half(false) => I::I32Load16U(m),
                    Load::Half(true) => I::I32Load16S(m),
                    Load::Byte(false) => I::I32Load8U(m),
                    Load::Byte(true) => I::I32Load8S(m),
                }));
            }
            Node::Local(_) => {}
        }
        let local = f.local(hd_layout::Val::I32);
        out.push(Ins::Op(I::LocalSet(local)));
        held.insert(n, local);
    }
    push(out, held, root);
    if x.k != 0 {
        out.push(Ins::Op(I::I32Const(x.k)));
        out.push(Ins::Op(I::I32Add));
    }
}
