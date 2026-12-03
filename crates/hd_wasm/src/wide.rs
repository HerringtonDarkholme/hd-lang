//! Wide signatures and value storage use the shadow stack
//! (`crates/hd_wasm/DESIGN.md` §23.29). A value lays out as its flattened
//! Wasm values, so a function that takes or returns a struct of a
//! thousand fields would have a thousand parameters or results, more than
//! V8 accepts. Before encoding, every signature with more than [`WIDTH`]
//! parameters or more than [`WIDTH`] results changes, as clang's and
//! Rust's wasm32 `byval` and `sret` do:
//!
//! - wide parameters become one `i32`, the address of a frame on the
//!   shadow stack that holds each argument in order, in 8-byte scalar or
//!   naturally aligned 16-byte vector slots;
//!   the callee loads them all into locals before anything else runs, so
//!   a suspending callee keeps them in its own frame from then on;
//! - wide results become no results, and the function takes the frame's
//!   address as its last parameter; it stores each result in the frame's
//!   slots just before it returns.
//!
//! The caller reserves the frame below the stack pointer, writes the
//! arguments, calls, reads the results and gives the frame back. Every
//! function, `call` and `call_indirect` of a wide signature changes the
//! same way, so instances, closures, adapters, vtable slots and
//! runtime helpers agree without knowing of it; a function under the bound
//! never touches the stack pointer. The moves copy bits only: an
//! argument's or result's counts move through the frame as through Wasm
//! values, and the frame itself is never allocated or counted.

use std::collections::BTreeMap;

use crate::op::Op as I;
use hd_base::{NotImplemented, Stage, StageResult};
use wasm_encoder::BlockType;

use crate::module::{Func, Global, HEAP, Ins, STACK_PAGES, Sym, SymId, Symbols, Val, mem};

/// The most parameters, and the most results, that a signature passes as
/// Wasm values. V8 and wasmparser (wasmtime) both refuse a function type
/// of more than 1000 parameters or 1000 results, and any bound under that
/// is correct; 64 keeps every ordinary signature as Wasm values, a struct
/// of some thirty strings included, and moves only rare wide ones.
pub const WIDTH: usize = 64;

/// Preserve the scalar ABI's minimum cell size/alignment. Vectors use 16.
const SLOT: u32 = 8;

/// Whether a signature passes through the shadow stack.
#[must_use]
pub fn wide(params: &[Val], results: &[Val]) -> bool {
    params.len() > WIDTH || results.len() > WIDTH
}

/// The signature that a wide one lowers to: one frame address for wide
/// parameters, and the frame address after the parameters for wide
/// results.
fn lowered(params: &[Val], results: &[Val]) -> (Vec<Val>, Vec<Val>) {
    let wp = params.len() > WIDTH;
    let wr = results.len() > WIDTH;
    let mut p = if wp { Vec::new() } else { params.to_vec() };
    if wp || wr {
        p.push(Val::I32);
    }
    let r = if wr { Vec::new() } else { results.to_vec() };
    (p, r)
}

/// One prefix layout for stored Wasm values. Scalar-only offsets are exactly
/// the old `index * 8`; vectors have their natural 16-byte size/alignment.
struct Slots {
    offsets: Vec<u64>,
    bytes: u64,
    align: u32,
}

impl Slots {
    fn new(values: &[Val]) -> Self {
        // cost: one prefix pass over values, O(values), with no revisits.
        let mut offsets = Vec::with_capacity(values.len());
        let mut bytes = 0u64;
        let mut align = SLOT;
        for value in values {
            let cell = value.bytes().max(SLOT);
            align = align.max(cell);
            let mask = u64::from(cell - 1);
            bytes = (bytes + mask) & !mask;
            offsets.push(bytes);
            bytes += u64::from(cell);
        }
        let mask = u64::from(align - 1);
        bytes = (bytes + mask) & !mask;
        Self {
            offsets,
            bytes,
            align,
        }
    }
}

/// Arguments/results share storage; only the sides actually passed in memory
/// contribute. Work is linear in the values being marshalled.
fn frame(params: &[Val], results: &[Val]) -> (Slots, Slots, u64, u32) {
    let p = Slots::new(if params.len() > WIDTH { params } else { &[] });
    let r = Slots::new(if results.len() > WIDTH { results } else { &[] });
    let bytes = p.bytes.max(r.bytes);
    let align = p.align.max(r.align);
    (p, r, bytes, align)
}

/// Fold the existing runtime stack-region check when a frame can never fit.
/// This is not a new input limit: an executed reservation still reports the
/// same stack-exhausted panic, while an uncalled function remains compilable.
fn frame_size(bytes: u64) -> Option<u32> {
    u32::try_from(bytes)
        .ok()
        .filter(|size| *size <= STACK_PAGES * 65_536)
}

fn exhausted(f: &mut Func) -> Vec<Ins> {
    let panic = f.intern(Sym::Helper(crate::rt::Helper::Panic(
        "stack-exhausted: the call stack ran out; check for recursion that never ends".into(),
    )));
    vec![Ins::Call(panic, f.at), Ins::Op(I::Unreachable)]
}

fn exhausted_body(f: &mut Func) {
    f.body = exhausted(f);
    f.locals.clear();
    if let Some(names) = &mut f.local_names {
        names.retain(|local, _| (*local as usize) < f.params.len());
    }
    if f.origins.is_some() {
        f.origins = Some(vec![f.origin_root; f.body.len()]);
    }
}

/// Like LLVM `WebAssemblyFrameLowering::hasBP`, save the incoming pointer only
/// when stricter alignment needs dynamic padding. Scalar reservations retain
/// their original instruction sequence. `bytes` has passed `frame_size`, so
/// adding at most 15 padding bytes cannot wrap wasm32 arithmetic.
fn reserve(f: &mut Func, base: u32, bytes: u32, align: u32, saved: Option<u32>) -> Vec<Ins> {
    let Some(previous) = saved else {
        return frame_enter(f, base, bytes).0;
    };
    let stack = f.intern_global(Global::Stack);
    let mut out = vec![Ins::GlobalGet(stack), Ins::Op(I::LocalSet(previous))];
    out.extend(enter(
        f,
        base,
        &[
            Ins::Op(I::I32Const(bytes.cast_signed())),
            Ins::Op(I::LocalGet(previous)),
            Ins::Op(I::I32Const((align - 1).cast_signed())),
            Ins::Op(I::I32And),
            Ins::Op(I::I32Add),
        ],
    ));
    out
}

fn restore_frame(
    base: u32,
    bytes: u32,
    saved: Option<u32>,
    stack: crate::module::GlobalId,
    out: &mut Vec<Ins>,
) {
    if let Some(previous) = saved {
        out.push(Ins::Op(I::LocalGet(previous)));
    } else {
        out.extend([
            Ins::Op(I::LocalGet(base)),
            Ins::Op(I::I32Const(bytes.cast_signed())),
            Ins::Op(I::I32Add),
        ]);
    }
    out.push(Ins::GlobalSet(stack));
}

/// Lowers every wide signature and every call of one. Whether any was
/// wide: the module then needs the stack memory. Fails on a wide import
/// or export, which the host calls by its Wasm signature.
pub fn lower(
    funcs: &mut [Option<Func>],
    exports: &[(String, SymId)],
    symbols: &Symbols,
) -> StageResult<bool> {
    let sig: Vec<Option<(Vec<Val>, Vec<Val>)>> = funcs
        .iter()
        .map(|f| {
            f.as_ref()
                .filter(|f| wide(&f.params, &f.results))
                .map(|f| (f.params.clone(), f.results.clone()))
        })
        .collect();
    for (_, id) in exports {
        if sig.get(id.idx()).is_some_and(Option::is_some) {
            return Err(bug(&format!(
                "an export of a wide signature {:?}",
                *symbols.get(*id)
            )));
        }
    }
    let mut any = sig.iter().any(Option::is_some);
    for f in funcs.iter_mut().flatten() {
        if wide(&f.params, &f.results) {
            callee(f)?;
        }
        any |= calls(f, &sig)?;
        any |= storage(f)?;
        f.rebuild_callees();
    }
    Ok(any)
}

/// The most locals a body keeps as Wasm locals: V8 refuses a function of
/// more than 50,000 (`kV8MaxWasmFunctionLocals`), and wasmparser, which
/// wasmtime validates with, has the same bound.
pub const MAX_LOCALS: usize = 50_000;

/// A body of more than [`MAX_LOCALS`] locals keeps its temporaries in one
/// zeroed shadow frame. Every other body, wide values included, keeps
/// Wasm locals, which the engine's register allocator assigns, as clang
/// and rustc keep a wasm32 function's scalars in locals whatever the
/// aggregates around them: only signatures are bounded ([`WIDTH`]), and
/// those lower apart ([`lower`]). A frame turns each local access into a
/// memory access and zeroes the frame at each entry, O(its locals) per
/// call, so it is only for a body the engines would refuse. Rewriting
/// after value emission leaves ownership, suspension saves and early-exit
/// cleanup unchanged. All locals spill, so helper scratch and copies
/// cannot recreate the bound.
pub fn storage(f: &mut Func) -> StageResult<bool> {
    if f.locals.len() <= MAX_LOCALS {
        return Ok(false);
    }
    if f.raw.is_some() {
        return Err(bug("a raw body needing wide local storage"));
    }
    let slots = Slots::new(&f.locals);
    let Some(size) = frame_size(slots.bytes) else {
        exhausted_body(f);
        return Ok(true);
    };
    let np = u32::try_from(f.params.len()).expect("params");
    let locals = f.locals.clone();
    let end = np + u32::try_from(locals.len()).expect("locals");
    let base = f.local(Val::I32);
    let mut temps = BTreeMap::new();
    for &v in &locals {
        temps.entry(v).or_insert_with(|| f.local(v));
    }
    let selector = f.local(Val::I32);
    let stack = f.intern_global(Global::Stack);
    let saved = (slots.align > SLOT).then(|| f.local(Val::I32));
    let mut out = reserve(f, base, size, slots.align, saved);
    out.extend([
        Ins::Op(I::LocalGet(base)),
        Ins::Op(I::I32Const(0)),
        Ins::Op(I::I32Const(size.cast_signed())),
        crate::bulk::fill(HEAP),
    ]);
    let restore = |out: &mut Vec<Ins>| restore_frame(base, size, saved, stack, out);
    let mut origins = crate::origins::Remap::new(f.origins.as_deref());
    origins.repeat(f.origin_root, out.len());
    let body = std::mem::take(&mut f.body);
    let mut depth = 0;
    for (position, ins) in body.into_iter().enumerate() {
        let output_start = out.len();
        match ins {
            Ins::Op(I::LocalGet(l)) if (np..end).contains(&l) => {
                out.push(Ins::Op(I::LocalGet(base)));
                out.push(Ins::Op(load(
                    locals[(l - np) as usize],
                    slots.offsets[(l - np) as usize],
                )));
            }
            Ins::Op(I::LocalSet(l) | I::LocalTee(l)) if (np..end).contains(&l) => {
                let v = locals[(l - np) as usize];
                let t = temps[&v];
                let tee = matches!(ins, Ins::Op(I::LocalTee(_)));
                out.push(Ins::Op(if tee { I::LocalTee(t) } else { I::LocalSet(t) }));
                out.push(Ins::Op(I::LocalGet(base)));
                out.push(Ins::Op(I::LocalGet(t)));
                out.push(Ins::Op(store(v, slots.offsets[(l - np) as usize])));
            }
            ins => exit(f, ins, &mut depth, selector, &restore, &mut out),
        }
        origins.merged(position..position + 1, out.len() - output_start);
    }
    let output_start = out.len();
    restore(&mut out);
    origins.repeat(f.origin_root, out.len() - output_start);
    f.body = out;
    origins.finish(f);
    crate::opt::renumber(f);
    Ok(true)
}

/// Writes `ins` to `out`, with the code `restore` writes before it where
/// it leaves the function: a `return`, or a branch to the function's own
/// label at `depth`, conditional and table branches included. `depth`
/// follows the blocks `ins` opens and closes; `selector` is an `i32`
/// local that holds a branch's condition or index around the restore.
pub(crate) fn exit(
    f: &Func,
    ins: Ins,
    depth: &mut u32,
    selector: u32,
    restore: &impl Fn(&mut Vec<Ins>),
    out: &mut Vec<Ins>,
) {
    match ins {
        Ins::Op(I::Return) => {
            restore(out);
            out.push(ins);
        }
        Ins::Op(I::Br(d)) if d == *depth => {
            restore(out);
            out.push(ins);
        }
        Ins::Op(I::BrIf(d)) if d == *depth => {
            // Preserve the branch payload below the selector; no
            // branch crosses the temporary if's operand-stack floor.
            out.push(Ins::Op(I::LocalTee(selector)));
            out.push(Ins::Op(I::If(BlockType::Empty)));
            restore(out);
            out.push(Ins::Op(I::End));
            out.push(Ins::Op(I::LocalGet(selector)));
            out.push(ins);
        }
        Ins::Op(I::BrTable(id, default))
            if default == *depth || f.label_list(id).contains(depth) =>
        {
            let labels = f.label_list(id);
            out.push(Ins::Op(I::LocalSet(selector)));
            out.push(Ins::Op(I::I32Const(0)));
            for (k, &label) in labels.iter().enumerate() {
                if label == *depth {
                    out.push(Ins::Op(I::LocalGet(selector)));
                    out.push(Ins::Op(I::I32Const(i32::try_from(k).expect("labels"))));
                    out.push(Ins::Op(I::I32Eq));
                    out.push(Ins::Op(I::I32Or));
                }
            }
            if default == *depth {
                out.push(Ins::Op(I::LocalGet(selector)));
                out.push(Ins::Op(I::I32Const(
                    i32::try_from(labels.len()).expect("labels"),
                )));
                out.push(Ins::Op(I::I32GeU));
                out.push(Ins::Op(I::I32Or));
            }
            out.push(Ins::Op(I::If(BlockType::Empty)));
            restore(out);
            out.push(Ins::Op(I::End));
            out.push(Ins::Op(I::LocalGet(selector)));
            out.push(ins);
        }
        Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) => {
            *depth += 1;
            out.push(ins);
        }
        Ins::Op(I::End) => {
            *depth -= 1;
            out.push(ins);
        }
        _ => out.push(ins),
    }
}

/// Reserves a frame of `size` bytes on the local stack (§23.38) at the
/// entry of `f`, whose address local `base` holds, and gives it back at
/// every exit. The shared heap-memory region is checked before each
/// reservation; the allocator cannot consume its pages.
pub fn locals_frame(f: &mut Func, base: u32, size: u32) {
    let (mut out, size) = frame_enter(f, base, size);
    let selector = f.local(Val::I32);
    let top = f.intern_global(Global::Stack);
    let restore = |out: &mut Vec<Ins>| {
        out.extend([
            Ins::Op(I::LocalGet(base)),
            Ins::Op(I::I32Const(size)),
            Ins::Op(I::I32Add),
            Ins::GlobalSet(top),
        ]);
    };
    let mut origins = crate::origins::Remap::new(f.origins.as_deref());
    origins.repeat(f.origin_root, out.len());
    let body = std::mem::take(&mut f.body);
    let mut depth = 0;
    for (position, ins) in body.into_iter().enumerate() {
        let output_start = out.len();
        exit(f, ins, &mut depth, selector, &restore, &mut out);
        origins.merged(position..position + 1, out.len() - output_start);
    }
    let output_start = out.len();
    restore(&mut out);
    origins.repeat(f.origin_root, out.len() - output_start);
    f.body = out;
    origins.finish(f);
}

/// The entry of a frame of `size` bytes on the local stack (§23.38),
/// its address set in local `base`: [`locals_frame`]'s prologue, and the
/// size as an `i32.const` takes it. O(1) code.
pub fn frame_enter(f: &mut Func, base: u32, size: u32) -> (Vec<Ins>, i32) {
    let size = size.cast_signed();
    (enter(f, base, &[Ins::Op(I::I32Const(size))]), size)
}

/// Check available bytes before subtraction so a large frame cannot wrap.
fn enter(f: &mut Func, base: u32, size: &[Ins]) -> Vec<Ins> {
    let top = f.intern_global(Global::Stack);
    let limit = f.intern_global(Global::StackLimit);
    let panic = f.intern(Sym::Helper(crate::rt::Helper::Panic(
        "stack-exhausted: the call stack ran out; check for recursion that never ends".into(),
    )));
    let mut out = vec![
        Ins::GlobalGet(top),
        Ins::GlobalGet(limit),
        Ins::Op(I::I32Sub),
    ];
    out.extend_from_slice(size);
    out.extend([
        Ins::Op(I::I32LtU),
        Ins::Op(I::If(BlockType::Empty)),
        Ins::Call(panic, f.at),
        Ins::Op(I::Unreachable),
        Ins::Op(I::End),
        Ins::GlobalGet(top),
    ]);
    out.extend_from_slice(size);
    out.extend([
        Ins::Op(I::I32Sub),
        Ins::Op(I::LocalTee(base)),
        Ins::GlobalSet(top),
    ]);
    out
}

fn bug(what: &str) -> NotImplemented {
    NotImplemented::bug(Stage::Link, format!("the linear backend has {what}"))
}

fn load(v: Val, at: u64) -> I {
    I::load(v, mem(HEAP, at, v.bytes().trailing_zeros()))
}

fn store(v: Val, at: u64) -> I {
    I::store(v, mem(HEAP, at, v.bytes().trailing_zeros()))
}

/// Scratch locals of one function, by type, that each lowered sequence
/// takes afresh: the `k`th of each type it needs.
#[derive(Default)]
struct Scratch {
    by: [Vec<u32>; 5],
    used: [usize; 5],
}

impl Scratch {
    /// Starts a new sequence: every scratch local is free again.
    fn reset(&mut self) {
        self.used.fill(0);
    }

    fn take(&mut self, f: &mut Func, v: Val) -> u32 {
        let k = &mut self.used[v.index()];
        let pool = &mut self.by[v.index()];
        if *k == pool.len() {
            pool.push(f.local(v));
        }
        *k += 1;
        pool[*k - 1]
    }
}

/// Pops `vals`, the top of the stack, into scratch locals and stores each
/// in its slot of the frame at local `base`.
fn spill(
    f: &mut Func,
    scratch: &mut Scratch,
    vals: &[Val],
    slots: &Slots,
    base: u32,
    out: &mut Vec<Ins>,
) {
    let tmps: Vec<u32> = vals.iter().map(|v| scratch.take(f, *v)).collect();
    for t in tmps.iter().rev() {
        out.push(Ins::Op(I::LocalSet(*t)));
    }
    for (k, (v, t)) in vals.iter().zip(&tmps).enumerate() {
        out.push(Ins::Op(I::LocalGet(base)));
        out.push(Ins::Op(I::LocalGet(*t)));
        out.push(Ins::Op(store(*v, slots.offsets[k])));
    }
}

/// Lowers a wide function's own signature: its parameters load from the
/// frame first, and every return stores its results there.
pub fn callee(f: &mut Func) -> StageResult<()> {
    if f.raw.is_some() {
        return Err(bug(&format!("a raw body of a wide signature {}", f.name)));
    }
    let (params, results) = (f.params.clone(), f.results.clone());
    let wp = params.len() > WIDTH;
    let wr = results.len() > WIDTH;
    if wr && branches_out(f) {
        return Err(bug(&format!(
            "a branch out of {} with wide results",
            f.name
        )));
    }
    let (np, nr) = lowered(&params, &results);
    let (param_slots, result_slots, bytes, _) = frame(&params, &results);
    if frame_size(bytes).is_none() {
        f.params = np;
        f.results = nr;
        exhausted_body(f);
        return Ok(());
    }
    let old_np = u32::try_from(params.len()).expect("params");
    // Each old local's new index: wide parameters become the first
    // locals, after the frame address; narrow ones keep their places
    // before it.
    let to = |l: u32| -> u32 { if wp || l >= old_np { l + 1 } else { l } };
    for i in &mut f.body {
        if let Ins::Op(I::LocalGet(l) | I::LocalSet(l) | I::LocalTee(l)) = i {
            *l = to(*l);
        }
    }
    let base = u32::try_from(np.len() - 1).expect("params");
    if let Some(names) = &mut f.local_names {
        *names = hd_base::btree_map(std::mem::take(names).into_iter().map(|(l, n)| (to(l), n)));
        names.insert(base, "args".to_owned());
    }
    let mut locals = if wp { params.clone() } else { Vec::new() };
    locals.append(&mut f.locals);
    f.params = np;
    f.results = nr;
    f.locals = locals;
    let mut origins = crate::origins::Remap::new(f.origins.as_deref());
    let body = std::mem::take(&mut f.body);
    let mut out = Vec::with_capacity(body.len() + 3 * params.len());
    if wp {
        for (k, v) in params.iter().enumerate() {
            out.push(Ins::Op(I::LocalGet(base)));
            out.push(Ins::Op(load(*v, param_slots.offsets[k])));
            out.push(Ins::Op(I::LocalSet(1 + u32::try_from(k).expect("params"))));
        }
    }
    origins.repeat(f.origin_root, out.len());
    let mut scratch = Scratch::default();
    for (position, i) in body.into_iter().enumerate() {
        let output_start = out.len();
        if wr && matches!(i, Ins::Op(I::Return)) {
            scratch.reset();
            spill(f, &mut scratch, &results, &result_slots, base, &mut out);
        }
        out.push(i);
        origins.merged(position..position + 1, out.len() - output_start);
    }
    let output_start = out.len();
    if wr {
        scratch.reset();
        spill(f, &mut scratch, &results, &result_slots, base, &mut out);
    }
    origins.repeat(f.origin_root, out.len() - output_start);
    f.body = out;
    origins.finish(f);
    Ok(())
}

/// Whether a body branches to its function's own label, which would
/// return its results without a [`I::Return`].
fn branches_out(f: &Func) -> bool {
    let mut d = 0u32;
    for i in &f.body {
        match i {
            Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) => d += 1,
            Ins::Op(I::End) => d = d.saturating_sub(1),
            Ins::Op(I::Br(l) | I::BrIf(l)) if *l == d => return true,
            Ins::Op(I::BrTable(ls, def)) if *def == d || f.label_list(*ls).contains(&d) => {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Lowers each call of a wide signature in `f`: the caller reserves a
/// frame below the stack pointer, stores the arguments there and passes
/// its address, loads the results after the call and frees the frame.
/// Whether `f` made such a call.
pub fn calls(f: &mut Func, sig: &[Option<(Vec<Val>, Vec<Val>)>]) -> StageResult<bool> {
    for i in &f.body {
        if let Ins::Call(id, _) = i
            && let Sym::Import(im) = &*f.symbol(*id)
            && wide(&im.params, &im.results)
        {
            return Err(bug(&format!("a wide import {}/{}", im.module, im.name)));
        }
    }
    let needs = f.body.iter().any(|i| match i {
        Ins::Call(id, _) => sig.get(id.idx()).is_some_and(Option::is_some),
        Ins::CallIndirect(id, _) => {
            let signature = f.signature(*id);
            wide(&signature.0, &signature.1)
        }
        _ => false,
    });
    if !needs {
        return Ok(false);
    }
    let mut origins = crate::origins::Remap::new(f.origins.as_deref());
    let body = std::mem::take(&mut f.body);
    let mut out = Vec::with_capacity(body.len());
    let mut scratch = Scratch::default();
    let stack = f.intern_global(Global::Stack);
    for (position, i) in body.into_iter().enumerate() {
        let output_start = out.len();
        let signature = match i {
            Ins::Call(id, _) => sig.get(id.idx()).and_then(Option::as_ref).cloned(),
            Ins::CallIndirect(id, _) => {
                let signature = f.signature(id);
                wide(&signature.0, &signature.1).then(|| signature.clone())
            }
            _ => None,
        };
        let Some((params, results)) = signature else {
            out.push(i);
            origins.copy(position..position + 1);
            continue;
        };
        scratch.reset();
        // A `call_indirect`'s table slot is over its arguments.
        let index = matches!(i, Ins::CallIndirect(..)).then(|| {
            let t = scratch.take(f, Val::I32);
            out.push(Ins::Op(I::LocalSet(t)));
            t
        });
        let (param_slots, result_slots, bytes, align) = frame(&params, &results);
        let Some(size) = frame_size(bytes) else {
            out.extend(exhausted(f));
            origins.merged(position..position + 1, out.len() - output_start);
            continue;
        };
        let base = scratch.take(f, Val::I32);
        let saved = (align > SLOT).then(|| scratch.take(f, Val::I32));
        out.extend(reserve(f, base, size, align, saved));
        if params.len() > WIDTH {
            spill(f, &mut scratch, &params, &param_slots, base, &mut out);
        }
        out.push(Ins::Op(I::LocalGet(base)));
        match index {
            Some(t) => {
                out.push(Ins::Op(I::LocalGet(t)));
                let (p, r) = lowered(&params, &results);
                out.push(Ins::CallIndirect(
                    f.symbols.intern_signature(p, r),
                    i.call_anchor(),
                ));
            }
            None => out.push(i),
        }
        if results.len() > WIDTH {
            for (k, v) in results.iter().enumerate() {
                out.push(Ins::Op(I::LocalGet(base)));
                out.push(Ins::Op(load(*v, result_slots.offsets[k])));
            }
        }
        restore_frame(base, size, saved, stack, &mut out);
        origins.merged(position..position + 1, out.len() - output_start);
    }
    f.body = out;
    origins.finish(f);
    Ok(true)
}
