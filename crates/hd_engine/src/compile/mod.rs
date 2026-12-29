//! A module to machine code: threads check its functions part by part, then
//! take each part to QBE's input and through QBE, and all of them are linked
//! into one image.

pub mod meta;
pub mod qbe;
mod translate;
pub mod units;

use std::ops::Range;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use wasmparser::{Parser, Payload, ValidPayload, Validator, WasmFeatures};

use crate::Result;
use crate::layout::{self, EVERY_REQUEST, Layout};
use hd_base::SliceSort as _;
use meta::{Meta, bad};
use qbe::{FRAMED, INLINED, Loc, NO_LOC, Site};
use translate::{Made, Part, Work, words};
use units::{Asks, Unit, Units};

/// The choices that a module's code depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Whether code looks if it should stop.
    pub epochs: bool,
    /// Whether code counts the instructions that it runs.
    pub counts: bool,
    /// Whether code records how often each part of it runs.
    pub records: bool,
    /// How many threads compile, at most.
    pub threads: usize,
}

/// The code of a module, which runs at any address.
#[derive(Default)]
pub struct Code {
    /// The functions' code, then the constants.
    pub image: Vec<u8>,
    /// Where the constants start.
    pub text: u32,
    /// Where each function is, the imports first, then where the last ends.
    pub funcs: Vec<u32>,
    /// Where the code is that calls a function of each type.
    pub entries: Vec<u32>,
    /// The parts of functions that seldom run, which come after all functions.
    pub colds: Vec<Cold>,
    pub locs: Vec<Loc>,
    /// The bodies in place of calls, by place.
    pub sites: Vec<Site>,
    /// Of all code, in the order of the offsets.
    pub frames: Vec<Frame>,
}

/// How far the return address is from the stack pointer in the code from
/// `offset` on that is [`FRAMED`].
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub offset: u32,
    pub size: u32,
}

/// Where the part of a function that seldom runs starts.
#[derive(Clone, Copy, Debug)]
pub struct Cold {
    pub offset: u32,
    pub func: u32,
}

/// How many bytes of functions a thread takes at once: enough that asking for
/// them costs nothing beside them, and few enough that threads share a module.
const PART: usize = 24 << 10;

/// The features of the Wasm that hd and its users' modules may use.
fn features() -> WasmFeatures {
    WasmFeatures::WASM2
        | WasmFeatures::EXTENDED_CONST
        | WasmFeatures::MEMORY64
        | WasmFeatures::MULTI_MEMORY
        | WasmFeatures::TAIL_CALL
        | WasmFeatures::THREADS
        | WasmFeatures::WIDE_ARITHMETIC
}

/// Checks all of `wasm` but its functions' code, which it cuts into parts, and
/// says where that ends.
fn parts(wasm: &[u8], imported: u32) -> Result<(Vec<Part>, usize)> {
    let mut validator = Validator::new_with_features(features());
    let mut parts: Vec<Part> = Vec::new();
    let mut end = wasm.len();
    if end >= INLINED as usize {
        return Err(bad("the module is too large"));
    }
    for (payload, first) in Parser::new(0)
        .parse_all(wasm)
        .map(|payload| (payload, imported))
    {
        let payload = payload.map_err(bad)?;
        if let Payload::CodeSectionStart { range, .. } = &payload {
            end = range.end as usize;
        }
        if let ValidPayload::Func(check, body) = validator.payload(&payload).map_err(bad)? {
            let body = place_of(&body.range());
            if let Some(part) = parts.last_mut().filter(|part| part.size < PART) {
                part.size += body.len();
                part.checks.push((check, body));
            } else {
                let first = parts
                    .last()
                    .map_or(first, |last| last.first + last.checks.len() as u32);
                parts.push(Part {
                    first,
                    size: body.len(),
                    checks: vec![(check, body)],
                });
            }
        }
    }
    Ok((parts, end))
}

fn place_of(range: &Range<u64>) -> Range<usize> {
    range.start as usize..range.end as usize
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Compiles `wasm`, which `meta` describes, but for the code that the store
/// has.
pub fn compile(
    wasm: &[u8],
    meta: &Meta,
    options: Options,
    mut store: Option<Units<'_>>,
) -> Result<(Layout, Code)> {
    let end = layout::end(meta).ok_or_else(|| bad("the module has too many globals and tables"))?;
    // One that shares another's memory has its place in this process.
    let of_all = !layout::is_beside(end);
    let known = store.as_mut().filter(|_| of_all).and_then(Units::module);
    let (places, units) = if let Some(known) = known {
        known
    } else {
        let made = translated(wasm, meta, options, end, store.as_mut())?;
        if let Some(store) = store.filter(|_| of_all) {
            store.keep(&made.0, &made.1);
        }
        made
    };
    let layout =
        Layout::new(meta, places, end).ok_or_else(|| bad("the translation left a place out"))?;
    Ok((layout, link(meta, &units)?))
}

/// Checks and translates `wasm`, whose instance's part of the heap ends at
/// `end`: the places in that part, and the code of all functions.
fn translated(
    wasm: &[u8],
    meta: &Meta,
    options: Options,
    end: i64,
    store: Option<&mut Units<'_>>,
) -> Result<(Box<[i32]>, Vec<Unit>)> {
    let (parts, code_end) = parts(wasm, meta.imported_funcs)?;
    let count = parts.len() + 1;
    let made = Made {
        parts: std::iter::repeat_with(|| None).take(count).collect(),
        ..Made::default()
    };
    let work = Arc::new(Work {
        wasm: wasm[..code_end].to_vec(),
        choices: u8::from(options.epochs)
            | (u8::from(options.counts) << 1)
            | (u8::from(options.records) << 2),
        end,
        parts: parts
            .iter()
            .map(|part| (part.first, part.checks.len() as u32))
            .collect(),
        taken: AtomicUsize::new(0),
        made: Mutex::new(made),
    });
    let pool = pool()?;
    let threads = options.threads.min(pool.current_num_threads()).min(count);
    // All before the first is translated, which reads others' bodies too.
    let left = Mutex::new(parts.into_iter());
    let error = Mutex::new(None);
    let check = || {
        loop {
            // Its own statement, so that others take parts meanwhile.
            let Some(part) = lock(&left).next() else {
                return;
            };
            if let Err(why) = part.validate(wasm) {
                lock(&error).get_or_insert(why);
            }
        }
    };
    let (asks, asked) = store.as_deref().map(Units::asks).unzip();
    let asks = asks.unwrap_or_default();
    // A thread waits for the tasks, which no caller may do that is a worker of
    // another pool: it would run that pool's other tasks meanwhile, above the
    // locks that it holds.
    let compile = |asks: Asks| {
        // cost: a task for each thread, at most one for each part.
        pool.scope(|scope| (0..threads).for_each(|_| scope.spawn(|_| check())));
        if lock(&error).is_some() {
            return;
        }
        pool.scope(|scope| {
            for asks in std::iter::repeat_n(asks, threads) {
                // cost: a task for each thread, at most one for each part.
                scope.spawn(|_| work.run(asks));
            }
        });
    };
    std::thread::scope(|scope| {
        // cost: one thread; the store is asked once for each part.
        scope.spawn(|| compile(asks));
        if let (Some(store), Some(asked)) = (store, asked) {
            store.serve(&asked);
        }
    });
    if let Some(error) = lock(&error).take() {
        return Err(error);
    }
    let made = std::mem::take(&mut *lock(&work.made));
    if let Some(error) = made.error {
        return Err(error);
    }
    let parts = made.parts.into_iter().collect::<Option<Vec<_>>>();
    let parts = parts.ok_or_else(|| bad("the translation left a part out"))?;
    Ok((made.places, parts.into_iter().flatten().collect()))
}

/// Stack size for compiler worker threads. QBE's passes are iterative, so a
/// modest stack suffices regardless of function size.
const STACK: usize = 4 << 20;

/// The threads that compile, as many as cores, of which a module may take
/// fewer.
fn pool() -> Result<&'static rayon::ThreadPool> {
    static POOL: OnceLock<std::result::Result<rayon::ThreadPool, String>> = OnceLock::new();
    let made = POOL.get_or_init(|| {
        let name = |k| format!("hd-compile-{k}");
        rayon::ThreadPoolBuilder::new()
            .stack_size(STACK)
            .thread_name(name)
            .build()
            .map_err(|error| error.to_string())
    });
    made.as_ref().map_err(crate::Error::msg)
}

/// Compiles the words of a module's glue and functions, which came with it.
pub fn of_words(meta: &Meta, parts: &[&[u8]]) -> Result<Code> {
    // Threads of their own: those of the pool may wait for the outcome.
    let units = std::thread::scope(|scope| {
        let start = |part| {
            let builder = std::thread::Builder::new().stack_size(STACK);
            builder.spawn_scoped(scope, move || Asks::default().units(&words(part)))
        };
        let threads = parts
            .iter()
            .map(|part| start(*part))
            .collect::<std::io::Result<Vec<_>>>()?;
        let join = |thread: std::thread::ScopedJoinHandle<'_, _>| {
            thread.join().map_err(|_| bad("QBE stopped"))?
        };
        threads
            .into_iter()
            .map(join)
            .collect::<Result<Vec<Vec<Unit>>>>()
    });
    link(meta, &units?.into_iter().flatten().collect::<Vec<_>>())
}

/// The place of a function whose body is in place of the one call of it.
const NOWHERE: u32 = u32::MAX;

/// Puts the functions after one another: all code, then all that seldom runs,
/// so that code which runs shares its pages and cache lines with no other, then
/// all constants.
fn link(meta: &Meta, units: &[Unit]) -> Result<Code> {
    let mut code = Code::default();
    // By symbol (`selfhost/src/qbe/il.hd`): the functions, the entries, then
    // the requests.
    let mut places = vec![NOWHERE; meta.funcs.len() + meta.types.len() + EVERY_REQUEST.len()];
    let add = |code: &mut Code, bytes: &[u8]| {
        let at = align(&mut code.image, crate::arch::CODE_PAD)?;
        code.image.extend(bytes);
        Ok::<_, crate::Error>(at)
    };
    let texts: Vec<u32> = (units.iter())
        .map(|unit| add(&mut code, &unit.object.text))
        .collect::<Result<_>>()?;
    let hot = align(&mut code.image, crate::arch::CODE_PAD)?;
    let colds: Vec<u32> = (units.iter())
        .map(|unit| add(&mut code, &unit.object.cold))
        .collect::<Result<_>>()?;
    code.text = align(&mut code.image, crate::arch::CODE_PAD)?;
    // Where the places of each function's bodies in place of calls start:
    // after those of the functions before it.
    let mut inlined = Vec::with_capacity(units.len());
    let mut next = 0u32;
    for unit in units {
        inlined.push(next);
        next = (next.checked_add(unit.place.inlined))
            .filter(|places| *places < NO_LOC - INLINED)
            .ok_or_else(|| bad("the module is too large"))?;
    }
    let wasm = |k: usize, wasm: u32| match wasm & !FRAMED {
        NO_LOC => wasm,
        0..INLINED => wasm + units[k].place.body,
        _ => wasm + inlined[k],
    };
    let mut locate = |k: usize, at: u32, locs: &[Loc]| {
        code.locs.extend(locs.iter().map(|loc| Loc {
            offset: loc.offset + at,
            wasm: wasm(k, loc.wasm),
        }));
    };
    for (k, unit) in units.iter().enumerate() {
        locate(k, texts[k], &unit.object.locs);
    }
    for (k, unit) in units.iter().enumerate() {
        locate(k, colds[k], &unit.object.cold_locs);
    }
    let unknown = || bad("an unknown symbol");
    for (k, Unit { object, place, .. }) in units.iter().enumerate() {
        code.sites.extend(place.sites.iter().map(|site| Site {
            place: wasm(k, site.place),
            caller: wasm(k, site.caller),
            ..*site
        }));
        for symbol in &object.symbols {
            let base = match symbol.section {
                qbe::TEXT => Some(texts[k]),
                qbe::COLD => Some(colds[k]),
                _ => None,
            };
            if let Some(base) = base {
                code.frames.push(Frame {
                    offset: base + symbol.offset,
                    size: symbol.frame,
                });
            }
            let of = || (place.symbols.get(symbol.id as usize)).ok_or_else(unknown);
            if symbol.global && symbol.section != qbe::UNDEFINED {
                let place = places.get_mut(*of()? as usize).ok_or_else(unknown)?;
                *place = texts[k] + symbol.offset;
            } else if symbol.section == qbe::COLD {
                code.colds.push(Cold {
                    offset: colds[k] + symbol.offset,
                    func: *of()?,
                });
            }
        }
    }
    for (k, Unit { object, place, .. }) in units.iter().enumerate() {
        let rodata = align(&mut code.image, 0)?;
        code.image.extend(&object.rodata);
        for relocation in &object.relocations {
            let symbol = &object.symbols[relocation.symbol as usize];
            let to = if symbol.global {
                (place.symbols.get(symbol.id as usize))
                    .and_then(|symbol| places.get(*symbol as usize))
                    .filter(|place| **place != NOWHERE)
                    .copied()
                    .ok_or_else(unknown)?
            } else {
                symbol.offset
                    + match symbol.section {
                        qbe::RODATA => rodata,
                        qbe::COLD => colds[k],
                        _ => texts[k],
                    }
            };
            let from = if relocation.cold { &colds } else { &texts };
            let at = (from[k] + relocation.offset) as usize;
            crate::arch::apply_relocation(
                &mut code.image,
                at,
                to as usize,
                relocation.add,
                relocation.kind,
            )?;
        }
    }
    code.frames.sort_stable_by_key(|frame| frame.offset);
    let entries = &places[meta.funcs.len()..][..meta.types.len()];
    code.entries = (0..)
        .zip(entries)
        .map(|(ty, _)| entries[meta.canonical(ty) as usize])
        .collect();
    places.truncate(meta.funcs.len());
    // An address is of the last function that starts at it or before it, which
    // is none of these.
    let mut next = hot;
    for place in places.iter_mut().rev() {
        if *place == NOWHERE {
            *place = next;
        }
        next = *place;
    }
    code.funcs = places;
    Ok(code)
}

/// Pads `image` for what comes next, and says where that starts.
fn align(image: &mut Vec<u8>, with: u8) -> Result<u32> {
    image.resize(image.len().next_multiple_of(16), with);
    u32::try_from(image.len()).map_err(bad)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasm_encoder::{
        BlockType, CodeSection, ConstExpr, ExportKind, ExportSection, Function, FunctionSection,
        GlobalSection, GlobalType, Instruction as I, MemArg, MemorySection, MemoryType, Module,
        TypeSection, ValType,
    };

    /// Translates `wasm` via the real `selfhost/src/qbe` stage and returns the
    /// raw QBE IL word streams for each function (without compiling them yet),
    /// so we can compile the identical IL on both `arm64_apple` and `amd64_sysv`.
    fn translate_il(wasm: &[u8]) -> Result<Vec<Vec<u32>>> {
        let meta = Meta::read(wasm)?;
        let end = layout::end(&meta).ok_or_else(|| bad("too many globals/tables"))?;
        let (parts, code_end) = parts(wasm, meta.imported_funcs)?;
        let part_ranges: Vec<(u32, u32)> = parts
            .iter()
            .map(|p| (p.first, p.checks.len() as u32))
            .collect();
        let count = part_ranges.len() + 1;
        let made = Made {
            parts: std::iter::repeat_with(|| None).take(count).collect(),
            raw_il: Some(Vec::new()),
            ..Made::default()
        };
        let work = Arc::new(Work {
            wasm: wasm[..code_end].to_vec(),
            choices: 0,
            end,
            parts: part_ranges,
            taken: AtomicUsize::new(0),
            made: Mutex::new(made),
        });
        // Run on a thread with a 4 MiB stack matching production workers.
        std::thread::Builder::new()
            .stack_size(STACK)
            .spawn({
                let work = Arc::clone(&work);
                move || work.run(Asks::default())
            })
            .map_err(|e| crate::Error::msg(e.to_string()))?
            .join()
            .map_err(|_| bad("translate worker panicked"))?;
        let mut made = lock(&work.made);
        if let Some(err) = made.error.take() {
            return Err(err);
        }
        let mut ils = Vec::new();
        for chunk in made.raw_il.take().unwrap_or_default() {
            let mut cursor = chunk.as_slice();
            while !cursor.is_empty() {
                let len = cursor[3] as usize + 2;
                let (il, after) = cursor.split_at(len);
                ils.push(il.to_vec());
                let syms = after[2] as usize;
                let sites = after[3] as usize;
                cursor = &after[4 + syms + sites * Site::WORDS..];
            }
        }
        Ok(ils)
    }

    /// Generates a `deep_cfg`-shaped module with `n_loops` sequential sibling
    /// loops in one function (~6 blocks per loop), each guarded by a branch
    /// (requiring preheader insertion) and containing a linear-memory store plus
    /// a hoistable `memory.size` + `global.get` load.
    fn sibling_loops_module(n_loops: u32) -> Vec<u8> {
        let mut types = TypeSection::new();
        types.ty().function([ValType::I32], [ValType::I32]);
        let mut funcs = FunctionSection::new();
        funcs.function(0);
        let mut memories = MemorySection::new();
        memories.memory(MemoryType {
            minimum: 2,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        let mut globals = GlobalSection::new();
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i32_const(3),
        );
        let mut exports = ExportSection::new();
        exports.export("run", ExportKind::Func, 0);

        let mut code = CodeSection::new();
        // param 0 = iters, local 1 = i, local 2 = acc
        let mut f = Function::new([(2, ValType::I32)]);
        for k in 0..n_loops {
            // Two outside entries into each loop header via an if/else guard so
            // `get_preheader` must insert a fresh preheader block for every loop.
            f.instruction(&I::LocalGet(0));
            f.instruction(&I::I32Const(0));
            f.instruction(&I::I32GtS);
            f.instruction(&I::If(BlockType::Empty));
            f.instruction(&I::I32Const(0));
            f.instruction(&I::LocalSet(1));
            f.instruction(&I::Else);
            f.instruction(&I::LocalGet(0));
            f.instruction(&I::LocalSet(1));
            f.instruction(&I::End);

            f.instruction(&I::Block(BlockType::Empty));
            f.instruction(&I::Loop(BlockType::Empty));
            f.instruction(&I::LocalGet(1));
            f.instruction(&I::LocalGet(0));
            f.instruction(&I::I32GeS);
            f.instruction(&I::BrIf(1));
            // Store to linear memory (MemHeap)
            f.instruction(&I::I32Const(((k % 256) * 4).cast_signed()));
            f.instruction(&I::LocalGet(1));
            f.instruction(&I::I32Store(MemArg {
                offset: 0,
                align: 2,
                memory_index: 0,
            }));
            // Hoistable MemMeta loads (memory.size + global.get)
            f.instruction(&I::LocalGet(2));
            f.instruction(&I::MemorySize(0));
            f.instruction(&I::I32Add);
            f.instruction(&I::GlobalGet(0));
            f.instruction(&I::I32Add);
            f.instruction(&I::LocalSet(2));
            f.instruction(&I::LocalGet(1));
            f.instruction(&I::I32Const(1));
            f.instruction(&I::I32Add);
            f.instruction(&I::LocalSet(1));
            f.instruction(&I::Br(0));
            f.instruction(&I::End);
            f.instruction(&I::End);
        }
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::End);
        code.function(&f);

        let mut module = Module::new();
        module
            .section(&types)
            .section(&funcs)
            .section(&memories)
            .section(&globals)
            .section(&exports)
            .section(&code);
        module.finish()
    }

    /// Generates a module with a deep dominator chain of `depth` sequential `if`
    /// blocks followed by a loop containing `depth` distinct large 64-bit
    /// constants (non-32-bit, non-ARM64-immediate), exercising `outer[]` lookup
    /// in both `amd64_hoist_consts` and `arm64_hoist_consts`.
    fn deep_nest_large_consts_module(depth: u32) -> Vec<u8> {
        let mut types = TypeSection::new();
        types
            .ty()
            .function([ValType::I32, ValType::I64], [ValType::I64]);
        let mut funcs = FunctionSection::new();
        funcs.function(0);
        let mut exports = ExportSection::new();
        exports.export("run", ExportKind::Func, 0);

        let mut code = CodeSection::new();
        // param 0 = n, param 1 = acc, local 2 = i
        let mut f = Function::new([(1, ValType::I32)]);
        // Deep dominator chain of `depth` sequential `if` diamonds.
        for k in 0..depth {
            f.instruction(&I::LocalGet(0));
            f.instruction(&I::I32Const((k & 7).cast_signed()));
            f.instruction(&I::I32GeS);
            f.instruction(&I::If(BlockType::Empty));
            f.instruction(&I::LocalGet(1));
            f.instruction(&I::I64Const(1));
            f.instruction(&I::I64Add);
            f.instruction(&I::LocalSet(1));
            f.instruction(&I::End);
        }
        // Loop at the bottom of the deep dominator chain with `depth` large
        // 64-bit constants that both amd64_hoist_consts and arm64_hoist_consts
        // inspect for hoisting.
        f.instruction(&I::Block(BlockType::Empty));
        f.instruction(&I::Loop(BlockType::Empty));
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::I32GeS);
        f.instruction(&I::BrIf(1));
        for k in 0..depth {
            let big = 0x1234_5678_9abc_def0_u64
                .wrapping_add(u64::from(k).wrapping_mul(0x0001_0001_0001_0003));
            f.instruction(&I::LocalGet(1));
            f.instruction(&I::I64Const(big.cast_signed()));
            f.instruction(&I::I64Xor);
            f.instruction(&I::LocalSet(1));
        }
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Const(1));
        f.instruction(&I::I32Add);
        f.instruction(&I::LocalSet(2));
        f.instruction(&I::Br(0));
        f.instruction(&I::End);
        f.instruction(&I::End);
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::End);
        code.function(&f);

        let mut module = Module::new();
        module
            .section(&types)
            .section(&funcs)
            .section(&exports)
            .section(&code);
        module.finish()
    }

    fn count_work_for_target(target: &std::ffi::CStr, ils: &[Vec<u32>]) -> Result<(u64, u64)> {
        std::thread::Builder::new()
            .stack_size(STACK)
            .spawn({
                let target = target.to_owned();
                let ils = ils.to_vec();
                move || -> Result<(u64, u64)> {
                    qbe::work_reset();
                    for il in &ils {
                        let _ = qbe::compile_for(&target, il)?;
                    }
                    Ok(qbe::work_get())
                }
            })
            .map_err(|e| crate::Error::msg(e.to_string()))?
            .join()
            .map_err(|_| bad("qbe worker panicked"))?
    }

    /// Counted scaling test for `get_preheader` (`prev_link[]`): 15k-block
    /// `deep_cfg` shape with `n` and `4n` sibling loops, each requiring a fresh
    /// preheader and hoisting a `MemMeta` load. Verifies `O(N)` work scaling
    /// (`steps(4n) <= 5 * steps(n)`, vs `~16x` for an `O(loops * blocks)` walk)
    /// on both `arm64_apple` and `amd64_sysv`.
    #[test]
    fn sibling_loops_preheader_scaling_is_linear() -> Result<()> {
        let small_il = translate_il(&sibling_loops_module(500))?;
        let quad_il = translate_il(&sibling_loops_module(2_000))?;
        for target in [c"arm64_apple", c"amd64_sysv"] {
            let (small_steps, _) = count_work_for_target(target, &small_il)?;
            let (quad_steps, _) = count_work_for_target(target, &quad_il)?;
            assert!(
                small_steps > 0 && quad_steps > small_steps,
                "{}: expected positive preheader work (n={small_steps}, 4n={quad_steps})",
                target.to_string_lossy()
            );
            assert!(
                quad_steps <= small_steps * 5,
                "{}: preheader work scaled super-linearly: n={small_steps}, 4n={quad_steps}",
                target.to_string_lossy()
            );
        }
        Ok(())
    }

    /// Counted scaling test for `amd64_hoist_consts` and `arm64_hoist_consts`
    /// (`outer[]` RPO pass): deep dominator nest with many large 64-bit
    /// constants at `n` and `4n`. Verifies `O(V + C)` work scaling
    /// (`steps(4n) <= 5 * steps(n)`, vs `~16x` for an `O(consts * depth)` walk)
    /// on both `arm64_apple` and `amd64_sysv`.
    #[test]
    fn deep_nest_large_consts_scaling_is_linear() -> Result<()> {
        let small_il = translate_il(&deep_nest_large_consts_module(250))?;
        let quad_il = translate_il(&deep_nest_large_consts_module(1_000))?;
        for target in [c"arm64_apple", c"amd64_sysv"] {
            let (_, small_steps) = count_work_for_target(target, &small_il)?;
            let (_, quad_steps) = count_work_for_target(target, &quad_il)?;
            assert!(
                small_steps > 0 && quad_steps > small_steps,
                "{}: expected positive const-hoist work (n={small_steps}, 4n={quad_steps})",
                target.to_string_lossy()
            );
            assert!(
                quad_steps <= small_steps * 5,
                "{}: const-hoist work scaled super-linearly: n={small_steps}, 4n={quad_steps}",
                target.to_string_lossy()
            );
        }
        Ok(())
    }
}
