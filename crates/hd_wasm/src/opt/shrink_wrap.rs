//! Shrink-wrapping the local-stack frame (rule 26).
//!
//! A function's frame on the local stack (§23.38) is reserved at entry,
//! its address in one local, the frame base, and given back at every way
//! out ([`crate::wide::locals_frame`]). When every use of the base stands
//! in one part of the body that some path from the entry skips, as an
//! inlined callee's closure environment under an `if`, that reservation
//! and the stack-limit check before it run on every call for nothing.
//!
//! Here the frame is reserved instead at the start of the smallest region
//! that holds every use of the base and given back at its end; the
//! restores outside it go. This is LLVM's shrink-wrapping
//! (`ShrinkWrap.cpp`): the save point is the nearest common dominator of
//! the frame's uses and the restore point their nearest common
//! post-dominator, both moved out of every loop. In structured code that
//! is a run of whole instructions of one construct's arm, or of the body:
//!
//! - the arm is the innermost one holding every use; when that arm is in
//!   a loop, the run is the outermost such loop, so the region runs at
//!   most once per call;
//! - the run starts and ends where the arm's operand stack is empty, so
//!   no value crosses either end, widening to the arm's whole construct
//!   when the arm ends with a value;
//! - a `br` in the run that leaves it gives the frame back first; a
//!   return, or a branch to the function's label, has its restore already;
//!   no other branch leaves it;
//! - no frame address outlives the run: what the base flows to, through
//!   locals, arithmetic, loads from frame addresses and call results, is
//!   not read after the run, stored outside the frame, written to a
//!   global or returned. A callee may not keep a frame address it is
//!   lent (`ref.local`), so an argument flows only to the call's result,
//!   and only to an `i32` one: a dependent reference result (`ref.dep`);
//! - the run is skipped on some path: it lies in an arm of an `if`, or a
//!   branch before it leaves past its end. Otherwise moving it gains
//!   nothing, and the body stays as it is.
//!
//! Every path then runs one reservation and one restore at most, as
//! before, and those that skip the region run neither.
//!
//! Cost: O(N) time and space over a body of N instructions with L locals
//! and T branch-table labels, O(N + L + T): one pass each to find the
//! frame, to match constructs and to find the uses; the arms the region
//! widens through are nested, so their items are read once in all; one
//! pass over the prefix for skipping branches; one flow pass over the
//! region with a reachability walk of its edges; one rebuild.

use super::{Arity, Func, I, Ins, Remap, effect, is_load, with_offset};
use crate::module::{Global, GlobalId, Val};
use wasm_encoder::BlockType;

/// No construct: the function body's own level.
const TOP: u32 = u32::MAX;

pub fn run(f: &mut Func, arity: &Arity) -> bool {
    rewrite(f, arity, &mut || {})
}

/// Shrink-wraps `f`'s frame; `visit` counts the instructions examined.
pub fn rewrite(f: &mut Func, arity: &Arity, visit: &mut impl FnMut()) -> bool {
    let Some(frame) = Frame::find(f, visit) else {
        return false;
    };
    let Some(shape) = Shape::new(&f.body, visit) else {
        return false;
    };
    let Some((s, e)) = region(f, arity, &frame, &shape, visit) else {
        return false;
    };
    if !skipped(f, &frame, &shape, s, e, visit) {
        return false;
    }
    let Some(exits) = flows(f, arity, &frame, &shape, s, e, visit) else {
        return false;
    };
    rebuild(f, &frame, s, e, &exits, visit);
    crate::work::shrink_wraps(1);
    true
}

/// The frame: its base local, size, prologue and restores.
struct Frame {
    base: u32,
    size: i32,
    top: GlobalId,
    /// The prologue's instructions, at the body's level.
    enter: std::ops::Range<usize>,
    /// Where each `local.get base; i32.const size; i32.add; global.set
    /// top` starts.
    restores: Vec<bool>,
    first_use: usize,
    last_use: usize,
}

impl Frame {
    fn find(f: &Func, visit: &mut impl FnMut()) -> Option<Self> {
        let body = &f.body;
        let stack = |g: GlobalId| f.symbols.global(g) == Global::Stack;
        // The prologue's last two instructions, at the body's level.
        let mut depth = 0usize;
        let mut tee = None;
        for (k, ins) in body.iter().enumerate() {
            visit();
            if let Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) = ins {
                depth += 1;
            } else if let Ins::Op(I::End) = ins {
                depth = depth.checked_sub(1)?;
            } else if let Ins::Op(I::LocalTee(b)) = ins
                && depth == 0
                && matches!(body.get(k + 1), Some(Ins::GlobalSet(g)) if stack(*g))
            {
                tee = Some((k, *b));
                break;
            }
        }
        let (k, base) = tee?;
        if (base as usize) < f.params.len() {
            return None;
        }
        // `wide::enter`'s fourteen instructions, with a constant size.
        let start = k.checked_sub(12)?;
        let (Ins::GlobalGet(top), Ins::Op(I::I32Const(size))) = (body[start], body[start + 3])
        else {
            return None;
        };
        let at = |k: usize| &body[start + k];
        let prologue = stack(top)
            && matches!(at(1), Ins::GlobalGet(g) if f.symbols.global(*g) == Global::StackLimit)
            && matches!(at(2), Ins::Op(I::I32Sub))
            && matches!(at(4), Ins::Op(I::I32LtU))
            && matches!(at(5), Ins::Op(I::If(BlockType::Empty)))
            && matches!(at(6), Ins::Call(..))
            && matches!(at(7), Ins::Op(I::Unreachable))
            && matches!(at(8), Ins::Op(I::End))
            && matches!(at(9), Ins::GlobalGet(g) if *g == top)
            && matches!(at(10), Ins::Op(I::I32Const(c)) if *c == size)
            && matches!(at(11), Ins::Op(I::I32Sub));
        if !prologue {
            return None;
        }
        let enter = start..k + 2;
        let restore = |at: usize| {
            body.get(at..at + 4).is_some_and(|r| {
                matches!(r[0], Ins::Op(I::LocalGet(l)) if l == base)
                    && matches!(r[1], Ins::Op(I::I32Const(c)) if c == size)
                    && matches!(r[2], Ins::Op(I::I32Add))
                    && matches!(r[3], Ins::GlobalSet(g) if g == top)
            })
        };
        let mut restores = vec![false; body.len()];
        let mut uses = None;
        let mut at = enter.end;
        for ins in &body[..enter.start] {
            visit();
            if matches!(ins, Ins::Op(I::LocalGet(l)) if *l == base) {
                return None;
            }
        }
        while at < body.len() {
            visit();
            let ins = &body[at];
            if let Ins::Op(I::LocalGet(l)) = ins
                && *l == base
            {
                if restore(at) {
                    restores[at] = true;
                    at += 4;
                    continue;
                }
                let (first, _) = uses.unwrap_or((at, at));
                uses = Some((first, at));
            } else if matches!(ins, Ins::Op(I::LocalSet(l) | I::LocalTee(l)) if *l == base)
                || matches!(ins, Ins::GlobalGet(g) | Ins::GlobalSet(g) if stack(*g))
                || matches!(ins, Ins::LoadAll | Ins::SpillBase)
            {
                return None;
            }
            at += 1;
        }
        let (first_use, last_use) = uses?;
        Some(Self {
            base,
            size,
            top,
            enter,
            restores,
            first_use,
            last_use,
        })
    }

    fn restore(&self) -> [Ins; 4] {
        [
            Ins::Op(I::LocalGet(self.base)),
            Ins::Op(I::I32Const(self.size)),
            Ins::Op(I::I32Add),
            Ins::GlobalSet(self.top),
        ]
    }
}

/// The constructs of a body. An arm is named by the instruction that
/// opens it: a `block`, `loop` or `if`, or an `else`.
struct Shape {
    /// The arm each instruction stands in; a construct's own `else` and
    /// `end` stand in the arm around it.
    arm: Vec<u32>,
    /// Per arm: the construct's opening instruction.
    opener: Vec<u32>,
    /// Per arm: the `else` or `end` that closes it.
    close: Vec<u32>,
    /// Per opening instruction: its construct's `end`.
    end: Vec<u32>,
    /// Per instruction: the constructs open around it.
    depth: Vec<u32>,
}

impl Shape {
    fn new(body: &[Ins], visit: &mut impl FnMut()) -> Option<Self> {
        let n = body.len();
        let mut s = Self {
            arm: vec![TOP; n],
            opener: vec![TOP; n],
            close: vec![TOP; n],
            end: vec![TOP; n],
            depth: vec![0; n],
        };
        // Open constructs: (opener, arm).
        let mut open: Vec<(u32, u32)> = Vec::new();
        for (k, ins) in body.iter().enumerate() {
            visit();
            let at = u32::try_from(k).ok()?;
            let here = open.last().map_or(TOP, |&(_, a)| a);
            match ins {
                Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) => {
                    s.arm[k] = here;
                    s.depth[k] = u32::try_from(open.len()).ok()?;
                    s.opener[k] = at;
                    open.push((at, at));
                }
                Ins::Op(I::Else) => {
                    let (o, a) = open.pop()?;
                    s.close[a as usize] = at;
                    s.opener[k] = o;
                    s.arm[k] = s.arm[o as usize];
                    s.depth[k] = u32::try_from(open.len()).ok()?;
                    open.push((o, at));
                }
                Ins::Op(I::End) => {
                    let (o, a) = open.pop()?;
                    s.close[a as usize] = at;
                    s.end[o as usize] = at;
                    s.arm[k] = s.arm[o as usize];
                    s.depth[k] = u32::try_from(open.len()).ok()?;
                }
                _ => {
                    s.arm[k] = here;
                    s.depth[k] = u32::try_from(open.len()).ok()?;
                }
            }
        }
        open.is_empty().then_some(s)
    }

    fn parent(&self, arm: u32) -> u32 {
        self.arm[self.opener[arm as usize] as usize]
    }

    fn arm_depth(&self, arm: u32) -> u32 {
        if arm == TOP {
            0
        } else {
            self.depth[self.opener[arm as usize] as usize] + 1
        }
    }

    /// The innermost arm holding both arms.
    fn common(&self, mut a: u32, mut b: u32, visit: &mut impl FnMut()) -> u32 {
        while a != b {
            visit();
            if self.arm_depth(a) >= self.arm_depth(b) {
                a = self.parent(a);
            } else {
                b = self.parent(b);
            }
        }
        a
    }

    /// The instruction of arm `arm` that holds position `at`.
    fn item(&self, mut at: usize, arm: u32, visit: &mut impl FnMut()) -> usize {
        while self.arm[at] != arm {
            visit();
            at = self.opener[self.arm[at] as usize] as usize;
        }
        at
    }

    /// The position after the item that starts at `at`.
    fn after(&self, body: &[Ins], at: usize) -> usize {
        if matches!(body[at], Ins::Op(I::Block(_) | I::Loop(_) | I::If(_))) {
            self.end[at] as usize + 1
        } else {
            at + 1
        }
    }

    /// Where arm `arm`'s instructions start and stop.
    fn bounds(&self, arm: u32, n: usize) -> (usize, usize) {
        if arm == TOP {
            (0, n)
        } else {
            (arm as usize + 1, self.close[arm as usize] as usize)
        }
    }
}

/// The values a block type takes and gives; `None` for a type index.
fn block_arity(bt: BlockType) -> Option<(usize, usize)> {
    match bt {
        BlockType::Empty => Some((0, 0)),
        BlockType::Result(_) => Some((0, 1)),
        BlockType::FunctionType(_) => None,
    }
}

/// The region `[s, e)`: whole instructions of one arm, outside every
/// loop, holding every use of the base, with an empty operand stack at
/// both ends.
fn region(
    f: &Func,
    arity: &Arity,
    frame: &Frame,
    shape: &Shape,
    visit: &mut impl FnMut(),
) -> Option<(usize, usize)> {
    let body = &f.body;
    let mut arm = shape.common(shape.arm[frame.first_use], shape.arm[frame.last_use], visit);
    let mut s = shape.item(frame.first_use, arm, visit);
    let mut e = shape.after(body, shape.item(frame.last_use, arm, visit));
    // Out of the outermost loop around the arm.
    let mut up = arm;
    while up != TOP {
        visit();
        let o = shape.opener[up as usize];
        if matches!(body[o as usize], Ins::Op(I::Loop(_))) {
            arm = shape.arm[o as usize];
            s = o as usize;
            e = shape.end[o as usize] as usize + 1;
        }
        up = shape.arm[o as usize];
    }
    loop {
        let (lo, hi) = shape.bounds(arm, body.len());
        // The arm's empty-stack points: the last at or before `s`, the
        // first at or after `e`.
        let (mut start, mut stop) = (None, None);
        let mut height = 0usize;
        let mut at = lo;
        loop {
            visit();
            if height == 0 {
                if at <= s {
                    start = Some(at);
                }
                if at >= e {
                    stop = Some(at);
                    break;
                }
            }
            if at >= hi {
                break;
            }
            let (pops, pushes) = match &body[at] {
                Ins::Op(I::Block(bt) | I::Loop(bt)) => {
                    let (params, results) = block_arity(*bt)?;
                    (params, results)
                }
                Ins::Op(I::If(bt)) => {
                    let (params, results) = block_arity(*bt)?;
                    (params + 1, results)
                }
                Ins::Op(I::Br(_) | I::BrTable(..) | I::Return | I::Unreachable) => (height, 0),
                Ins::Op(I::BrIf(_)) => (1, 0),
                Ins::DrainGlue(_) => (0, 0),
                ins => effect(ins, arity, &f.symbols)?,
            };
            height = height.saturating_sub(pops) + pushes;
            at = shape.after(body, at);
        }
        if let (Some(start), Some(stop)) = (start, stop) {
            return (start >= frame.enter.end).then_some((start, stop));
        }
        if arm == TOP {
            return None;
        }
        let o = shape.opener[arm as usize] as usize;
        s = o;
        e = shape.end[o] as usize + 1;
        arm = shape.arm[o];
    }
}

/// Whether some path from the entry skips `[s, e)`: it stands in an arm
/// of an `if`, or a branch before it leaves to past its end.
fn skipped(
    f: &Func,
    frame: &Frame,
    shape: &Shape,
    s: usize,
    e: usize,
    visit: &mut impl FnMut(),
) -> bool {
    let body = &f.body;
    let mut up = shape.arm[s];
    while up != TOP {
        visit();
        let o = shape.opener[up as usize];
        if matches!(body[o as usize], Ins::Op(I::If(_))) {
            return true;
        }
        up = shape.arm[o as usize];
    }
    let mut open: Vec<usize> = Vec::new();
    // Whether a branch to label `d` from here leaves to `e` or later.
    let leaves = |open: &[usize], d: u32| {
        let Some(k) = open.len().checked_sub(d as usize + 1) else {
            return true;
        };
        !matches!(body[open[k]], Ins::Op(I::Loop(_))) && shape.end[open[k]] as usize >= e
    };
    for (at, ins) in body.iter().enumerate().take(s).skip(frame.enter.end) {
        visit();
        let skips = match ins {
            Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) => {
                open.push(at);
                false
            }
            Ins::Op(I::End) => {
                open.pop();
                false
            }
            Ins::Op(I::Return) => true,
            Ins::Op(I::Br(d) | I::BrIf(d)) => leaves(&open, *d),
            Ins::Op(I::BrTable(id, default)) => {
                leaves(&open, *default)
                    || f.label_list(*id).iter().any(|d| {
                        visit();
                        leaves(&open, *d)
                    })
            }
            _ => false,
        };
        if skips {
            return true;
        }
    }
    false
}

/// One open construct of the flow pass.
struct Open {
    height: usize,
    /// The node of its value, for a construct that gives one.
    value: Option<u32>,
    is_loop: bool,
}

/// A value that leaves the region's locals and stack.
struct Leave {
    value: u32,
    /// The address it is stored at; `None` for a global or a result.
    address: Option<u32>,
    /// Whether it leaves as an `i32`, the type of an address.
    word: bool,
}

/// What `[s, e)` does with frame addresses, from its flow graph: nodes are
/// locals and stack values, and an edge `a -> b` says `b` may hold what `a`
/// does. A call's result is a frame address only by a reference result
/// that depends on its arguments (`ref.dep`), an `i32`; so `through`, the
/// edges from arguments to results, count only for `i32` results, which
/// is checked where a value is kept: an `i32` local, an `i32` store, an
/// `i32` result, or a global. `Some` when no frame address outlives the
/// region and nothing leaves it but a return, a branch to the function's
/// label, or a `br`: the positions of those `br`s, which give the frame
/// back first.
fn flows(
    f: &Func,
    arity: &Arity,
    frame: &Frame,
    shape: &Shape,
    s: usize,
    e: usize,
    visit: &mut impl FnMut(),
) -> Option<Vec<usize>> {
    let body = &f.body;
    let types: Vec<Val> = f.params.iter().chain(&f.locals).copied().collect();
    let locals = u32::try_from(types.len()).ok()?;
    let mut nodes = locals;
    let mut fresh = || {
        nodes += 1;
        nodes - 1
    };
    let mut edges: Vec<(u32, u32)> = Vec::new();
    let mut through: Vec<(u32, u32)> = Vec::new();
    let mut leave: Vec<Leave> = Vec::new();
    let mut stack: Vec<u32> = Vec::new();
    let mut open: Vec<Open> = vec![Open {
        height: 0,
        value: None,
        is_loop: false,
    }];
    // The constructs around the region, innermost first.
    let mut around: Vec<usize> = Vec::new();
    let mut up = shape.arm[s];
    while up != TOP {
        visit();
        let o = shape.opener[up as usize];
        around.push(o as usize);
        up = shape.arm[o as usize];
    }
    let mut exits = Vec::new();
    let mut dead = false;
    macro_rules! pop {
        () => {{
            let floor = open.last().map_or(0, |o| o.height);
            if stack.len() > floor {
                stack.pop()?
            } else {
                fresh()
            }
        }};
    }
    // The function's results, from the top of the stack.
    let results = |stack: &[u32], leave: &mut Vec<Leave>| {
        for (&value, ty) in stack.iter().rev().zip(f.results.iter().rev()) {
            leave.push(Leave {
                value,
                address: None,
                word: *ty == Val::I32,
            });
        }
    };
    // A branch to label `d`, its values on top of the stack; `out` when
    // the branch may leave the region for a label around it.
    let branch = |d: usize,
                  out: bool,
                  stack: &[u32],
                  open: &[Open],
                  edges: &mut Vec<(u32, u32)>,
                  leave: &mut Vec<Leave>|
     -> Option<()> {
        let inner = open.len() - 1;
        if d < inner {
            let target = &open[open.len() - 1 - d];
            if let (false, Some(v), Some(&top)) = (target.is_loop, target.value, stack.last()) {
                edges.push((top, v));
            }
            return Some(());
        }
        let Some(&target) = around.get(d - inner) else {
            // The function's own label, which returns.
            results(stack, leave);
            return Some(());
        };
        out.then_some(())?;
        let gives = match body[target] {
            Ins::Op(I::Block(bt) | I::If(bt)) => block_arity(bt)?.1,
            _ => 0,
        };
        for &value in stack.iter().rev().take(gives) {
            leave.push(Leave {
                value,
                address: None,
                word: true,
            });
        }
        Some(())
    };
    for (at, ins) in body.iter().enumerate().take(e).skip(s) {
        visit();
        match ins {
            Ins::Op(I::Block(bt) | I::Loop(bt) | I::If(bt)) => {
                if matches!(ins, Ins::Op(I::If(_))) {
                    pop!();
                }
                let (_, gives) = block_arity(*bt)?;
                open.push(Open {
                    height: stack.len(),
                    value: (gives == 1).then(&mut fresh),
                    is_loop: matches!(ins, Ins::Op(I::Loop(_))),
                });
                dead = false;
            }
            Ins::Op(I::Else | I::End) => {
                let arm = open.last()?;
                if let (false, Some(v)) = (dead, arm.value) {
                    let top = pop!();
                    edges.push((top, v));
                }
                let arm = open.last()?;
                stack.truncate(arm.height);
                dead = false;
                if matches!(ins, Ins::Op(I::End)) {
                    let arm = open.pop()?;
                    if open.is_empty() {
                        return None;
                    }
                    stack.extend(arm.value);
                }
            }
            Ins::Op(I::Br(d)) => {
                let d = *d as usize;
                branch(d, true, &stack, &open, &mut edges, &mut leave)?;
                if (open.len() - 1..open.len() - 1 + around.len()).contains(&d) {
                    exits.push(at);
                }
                dead = true;
            }
            Ins::Op(I::BrIf(d)) => {
                pop!();
                branch(*d as usize, false, &stack, &open, &mut edges, &mut leave)?;
            }
            Ins::Op(I::BrTable(id, default)) => {
                pop!();
                for d in f.label_list(*id).iter().chain([default]) {
                    visit();
                    branch(*d as usize, false, &stack, &open, &mut edges, &mut leave)?;
                }
                dead = true;
            }
            Ins::Op(I::Return) => {
                results(&stack, &mut leave);
                dead = true;
            }
            Ins::Op(I::Unreachable) => dead = true,
            Ins::Op(I::LocalGet(l)) => stack.push(*l),
            Ins::Op(I::LocalSet(l)) => {
                let v = pop!();
                edges.push((v, *l));
            }
            Ins::Op(I::LocalTee(l)) => {
                let v = pop!();
                edges.push((v, *l));
                stack.push(*l);
            }
            Ins::GlobalSet(g) => {
                let value = pop!();
                if *g != frame.top {
                    leave.push(Leave {
                        value,
                        address: None,
                        word: true,
                    });
                }
            }
            Ins::DrainGlue(_) => {}
            Ins::Op(I::MemoryCopy { .. }) => {
                pop!();
                let value = pop!();
                let address = pop!();
                leave.push(Leave {
                    value,
                    address: Some(address),
                    word: true,
                });
            }
            Ins::Op(op) if is_load(op) => {
                let address = pop!();
                let v = fresh();
                edges.push((address, v));
                stack.push(v);
            }
            Ins::Op(op) if with_offset(op, 0).is_some() => {
                let value = pop!();
                let address = pop!();
                leave.push(Leave {
                    value,
                    address: Some(address),
                    word: !matches!(op, I::I64Store(_) | I::F32Store(_) | I::F64Store(_)),
                });
            }
            ins => {
                let (takes, gives) = effect(ins, arity, &f.symbols)?;
                let call = matches!(ins, Ins::Call(..) | Ins::CallIndirect(..));
                // Operands flow to results: one node between.
                let mid = fresh();
                for _ in 0..takes {
                    let v = pop!();
                    edges.push((v, mid));
                }
                for _ in 0..gives {
                    let v = fresh();
                    if call {
                        through.push((mid, v));
                    } else {
                        edges.push((mid, v));
                    }
                    stack.push(v);
                }
            }
        }
        if dead {
            let floor = open.last()?.height;
            stack.truncate(floor);
        }
    }
    let n = nodes as usize;
    // What the base reaches without calls, then with them.
    let direct = reach(n, &edges, &[frame.base], visit);
    let starts: Vec<u32> = (0..nodes).filter(|&v| direct[v as usize]).collect();
    edges.extend(through);
    let any = reach(n, &edges, &starts, visit);
    let address = |v: u32, word: bool| direct[v as usize] || (word && any[v as usize]);
    for l in &leave {
        if address(l.value, l.word) && !l.address.is_some_and(|a| any[a as usize]) {
            return None;
        }
    }
    // A local holding a frame address is accessed nowhere else.
    let mut outside = vec![false; types.len()];
    for (at, ins) in body.iter().enumerate() {
        visit();
        if (s..e).contains(&at) {
            continue;
        }
        if let Ins::Op(I::LocalGet(l) | I::LocalSet(l) | I::LocalTee(l)) = ins {
            outside[*l as usize] = true;
        }
    }
    (0..locals)
        .all(|l| {
            l == frame.base || !outside[l as usize] || !address(l, types[l as usize] == Val::I32)
        })
        .then_some(exits)
}

/// The nodes of `n` that `from` reaches along `edges`.
fn reach(n: usize, edges: &[(u32, u32)], from: &[u32], visit: &mut impl FnMut()) -> Vec<bool> {
    let mut start = vec![0u32; n + 1];
    for &(a, _) in edges {
        start[a as usize + 1] += 1;
    }
    for k in 0..n {
        start[k + 1] += start[k];
    }
    let mut next = start.clone();
    let mut to = vec![0u32; edges.len()];
    for &(a, b) in edges {
        visit();
        to[next[a as usize] as usize] = b;
        next[a as usize] += 1;
    }
    let mut reached = vec![false; n];
    let mut work = Vec::new();
    for &v in from {
        if !std::mem::replace(&mut reached[v as usize], true) {
            work.push(v);
        }
    }
    while let Some(a) = work.pop() {
        visit();
        for &b in &to[start[a as usize] as usize..start[a as usize + 1] as usize] {
            if !std::mem::replace(&mut reached[b as usize], true) {
                work.push(b);
            }
        }
    }
    reached
}

/// The body with the prologue at `s`, a restore at `e`, and no restore
/// outside `[s, e)`.
fn rebuild(
    f: &mut Func,
    frame: &Frame,
    s: usize,
    e: usize,
    exits: &[usize],
    visit: &mut impl FnMut(),
) {
    let source = std::mem::take(&mut f.body);
    let mut origins = Remap::new(f.origins.as_deref());
    let mut out = Vec::with_capacity(source.len() + 4);
    // Copies `[lo, hi)`, without its restores unless `keep`, with one
    // before each of `exits`, which are in order.
    let mut copy = |lo: usize,
                    hi: usize,
                    keep: bool,
                    exits: &[usize],
                    out: &mut Vec<Ins>,
                    origins: &mut Remap| {
        let mut at = lo;
        let mut exits = exits.iter().peekable();
        while at < hi {
            visit();
            if !keep && frame.restores[at] {
                at += 4;
                continue;
            }
            if exits.next_if_eq(&&at).is_some() {
                out.extend(frame.restore());
                origins.merged(at..at + 1, 4);
            }
            out.push(source[at]);
            origins.copy(at..at + 1);
            at += 1;
        }
    };
    copy(0, frame.enter.start, true, &[], &mut out, &mut origins);
    copy(frame.enter.end, s, false, &[], &mut out, &mut origins);
    copy(
        frame.enter.start,
        frame.enter.end,
        true,
        &[],
        &mut out,
        &mut origins,
    );
    copy(s, e, true, exits, &mut out, &mut origins);
    if !(e >= s + 4 && frame.restores[e - 4]) {
        out.extend(frame.restore());
        origins.repeat(f.origin_root, 4);
    }
    copy(e, source.len(), false, &[], &mut out, &mut origins);
    f.body = out;
    origins.finish(f);
}
