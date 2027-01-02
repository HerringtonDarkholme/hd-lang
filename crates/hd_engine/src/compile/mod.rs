//! A module to machine code: threads check its functions part by part and make
//! a program of it, then take each part to QBE's input and through QBE, and all
//! of them are linked into one image.

#[cfg(feature = "compiler")]
mod kept;
pub mod meta;
pub mod program;
#[cfg(feature = "compiler")]
pub mod qbe;
#[cfg(feature = "compiler")]
mod translate;
#[cfg(feature = "compiler")]
pub mod units;

/// A bit of a location word, for code of a function that has made its frame.
pub const FRAMED: u32 = 0x8000_0000;
/// The rest of a location word of code that has no location.
pub const NO_LOC: u32 = 0x7FFF_FFFF;
/// The least number of an instruction in place of a call.
pub const INLINED: u32 = 0x1000_0000;
/// Words per inlined-site row in an image's `SITES` table.
pub const SITE_WORDS: usize = 4;

/// The bit of a symbol's number that is the offset of static data that never changes
/// (`selfhost/src/qbe/il.hd`).
#[cfg(feature = "compiler")]
pub const DATA: u32 = 1 << 31;

#[cfg(feature = "compiler")]
use std::ops::Range;
#[cfg(feature = "compiler")]
use std::sync::atomic::AtomicUsize;
#[cfg(feature = "compiler")]
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, mpsc};

#[cfg(feature = "compiler")]
use wasmparser::{Parser, Payload, ValidPayload, Validator, WasmFeatures};

#[cfg(feature = "compiler")]
use crate::Result;
#[cfg(feature = "compiler")]
use crate::layout::{self, EVERY_REQUEST, Layout};
#[cfg(feature = "compiler")]
use hd_base::SliceSort as _;
#[cfg(feature = "compiler")]
use kept::{Facts, Function};
#[cfg(feature = "compiler")]
use meta::{Meta, bad};
#[cfg(feature = "compiler")]
use program::Program;
#[cfg(feature = "compiler")]
use qbe::{Loc, Site};
#[cfg(feature = "compiler")]
use translate::{Part, Work};
#[cfg(feature = "compiler")]
pub use translate::{StageFiles, keep_stage, stage_image};
#[cfg(feature = "compiler")]
use units::{Asks, Before, Last, Translated, Unit, Units};

/// The choices that a module's code depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Whether code looks if it should stop.
    pub epochs: bool,
    /// Whether code counts the instructions that it runs.
    pub counts: bool,
    /// Whether code records how often each part of it runs.
    pub records: bool,
    /// Whether hd's own link wrote the module for this engine: then its section
    /// [`PROGRAM`] has the program, whose functions are not in Wasm.
    pub linked: bool,
    /// How many threads compile, at most.
    pub threads: usize,
}

#[cfg(feature = "compiler")]
mod builder {
    use super::*;
    /// The section with the program of a module for this engine
    /// (`selfhost/src/link/write.hd`). Of Wasm's sections it has only those that a
    /// host reads.
    const PROGRAM: &str = "hd.program";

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
        /// Sorted `(pc_offset, trap_code)` entries for PC-indexed hardware trap
        /// decoding (`ud2` on x86-64).
        pub traps: Box<[(u32, u8)]>,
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

    /// The section `name` of a module, if it has one.
    ///
    /// cost: a step for each section and each function.
    fn section<'a>(module: &'a [u8], name: &str) -> Option<&'a [u8]> {
        Parser::new(0)
            .parse_all(module)
            .find_map(|part| match part {
                Ok(Payload::CustomSection(section)) if section.name() == name => {
                    Some(section.data())
                }
                _ => None,
            })
    }

    /// Checks all of `wasm` but its functions' code, which it cuts into parts.
    fn parts(wasm: &[u8]) -> Result<Vec<Part>> {
        let mut validator = Validator::new_with_features(features());
        let mut parts: Vec<Part> = Vec::new();
        if wasm.len() >= INLINED as usize {
            return Err(bad("the module is too large"));
        }
        for payload in Parser::new(0).parse_all(wasm) {
            let payload = payload.map_err(bad)?;
            if let ValidPayload::Func(check, body) = validator.payload(&payload).map_err(bad)? {
                let body = place_of(&body.range());
                if parts.last().is_none_or(|part| part.size >= PART) {
                    parts.push(Part::default());
                }
                if let Some(part) = parts.last_mut() {
                    part.size += body.len();
                    part.checks.push((check, body));
                }
            }
        }
        Ok(parts)
    }

    fn place_of(range: &Range<u64>) -> Range<usize> {
        range.start as usize..range.end as usize
    }

    fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
        of.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What a module is compiled to.
    pub struct Compiled {
        /// Its program without the code.
        pub rest: Vec<u8>,
        pub layout: Layout,
        pub code: Code,
    }

    /// Where the instance's part is ([`layout::end`]), which can be another place
    /// at each call.
    fn end_of(meta: &Meta) -> Result<i64> {
        layout::end(meta).ok_or_else(|| bad("the module has too many globals and tables"))
    }

    /// Compiles the module `wasm`, but for the code that the store has.
    pub fn compile(
        wasm: &[u8],
        options: Options,
        mut store: Option<Units<'_>>,
    ) -> Result<Compiled> {
        let (known, before) = match store.as_mut().and_then(Units::last) {
            Some(Last::Same(known)) => (Some(known), None),
            Some(Last::Other(before)) => (None, Some(before)),
            None => (None, None),
        };
        let is_known = known.is_some();
        let (made, meta, end) = if let Some(known) = known {
            let meta = Meta::read(Program::of(&known.rest)?)?;
            let end = end_of(&meta)?;
            (known, meta, end)
        } else {
            translated(wasm, options, store.as_mut(), before)?
        };
        // One that shares another's memory has its place in this process.
        if let Some(store) = store.filter(|_| !is_known && !layout::is_beside(end)) {
            store.keep(&made);
        }
        let layout = Layout::new(&meta, made.places, end)
            .ok_or_else(|| bad("the translation left a place out"))?;
        let code = link(&meta, Program::of(&made.rest)?, &made.units)?;
        Ok(Compiled {
            rest: made.rest,
            layout,
            code,
        })
    }

    /// Checks all of `wasm`, a module that hd's own link did not write, before hd
    /// makes its code.
    pub fn check(wasm: &[u8]) -> Result<()> {
        let parts = parts(wasm)?;
        pool()?.install(|| {
            use rayon::iter::{IntoParallelIterator as _, ParallelIterator as _};
            parts
                .into_par_iter()
                .try_for_each(|part| part.validate(wasm))
        })
    }

    /// Checks the functions of `parts` and makes the program of `wasm` meanwhile.
    fn checked(
        pool: &rayon::ThreadPool,
        wasm: &[u8],
        parts: Vec<Part>,
        options: Options,
    ) -> Result<Vec<u8>> {
        let threads = options.threads.min(pool.current_num_threads());
        let threads = threads.min(parts.len());
        let left = Mutex::new(parts.into_iter());
        let error = Mutex::new(None);
        let mut program = Err(bad("no thread made the program"));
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
        // cost: a task for each thread, and one for the program.
        pool.scope(|scope| {
            scope.spawn(|_| program = translate::program_of(wasm));
            (0..threads).for_each(|_| scope.spawn(|_| check()));
        });
        match lock(&error).take() {
            Some(error) => Err(error),
            None => program,
        }
    }

    /// Cuts the functions of `program` into parts, each the first one's number and
    /// how many it has, but for those that `is_left` says to leave, by their numbers
    /// without the imports.
    fn cut(
        program: Program<'_>,
        imported: u32,
        is_left: impl Fn(usize) -> bool,
    ) -> Result<Vec<(u32, u32)>> {
        let mut parts: Vec<(u32, u32)> = Vec::new();
        let mut size = PART;
        for (k, [_, bytes, _, _]) in program.rows(program::CODES)?.enumerate() {
            if is_left(k) {
                // What follows one is no part with what is before it.
                size = PART;
                continue;
            }
            let function = imported + count_of(k)?;
            if size >= PART {
                parts.push((function, 0));
                size = 0;
            }
            size += bytes as usize;
            if let Some((_, count)) = parts.last_mut() {
                *count += 1;
            }
        }
        Ok(parts)
    }

    /// The code of all functions by their numbers, after the glue, which the first of
    /// the `parts` has: that of a part, or that which is `still` there.
    fn in_order(parts: Vec<Vec<Unit>>, still: Vec<Option<Unit>>, imported: u32) -> Vec<Unit> {
        let mut parts = parts.into_iter();
        let mut units = parts.next().unwrap_or_default();
        let mut made = parts.flatten().peekable();
        for (function, unit) in (imported..).zip(still) {
            let is_made = |made: &Unit| made.place.symbols.first() == Some(&function);
            units.extend(unit.or_else(|| made.next_if(is_made)));
        }
        units.extend(made);
        units
    }

    fn count_of(count: usize) -> Result<u32> {
        u32::try_from(count).map_err(bad)
    }

    /// Translates the module `wasm`, which it checks if hd's link did not write it for
    /// this engine: what is made of it, what an instance reads of it, and where the
    /// instance's part of the heap ends. Of the functions that the module `before` had
    /// too it takes the code from there.
    fn translated(
        wasm: &[u8],
        options: Options,
        store: Option<&mut Units<'_>>,
        before: Option<Before>,
    ) -> Result<(Translated, Meta, i64)> {
        let linked = options.linked.then(|| section(wasm, PROGRAM)).flatten();
        let checks = if linked.is_none() {
            parts(wasm)?
        } else {
            Vec::new()
        };
        let pool = pool()?;
        // A thread waits for the tasks, which no caller may do that is a worker of
        // another pool: it would run that pool's other tasks meanwhile, above the
        // locks that it holds.
        let compile = |asks: Asks| {
            let made;
            let bytes = if let Some(program) = linked {
                program
            } else {
                made = checked(pool, wasm, checks, options)?;
                &made
            };
            let program = Program::of(bytes)?;
            let rest = program.without_code(section(wasm, "name").unwrap_or_default())?;
            // What an instance reads later is in `rest`.
            let meta = Meta::read(Program::of(&rest)?)?;
            let end = end_of(&meta)?;
            let work = Arc::new(Work {
                choices: u8::from(options.epochs)
                    | (u8::from(options.counts) << 1)
                    | (u8::from(options.records) << 2),
                end,
                parts: OnceLock::new(),
                taken: AtomicUsize::new(0),
                made: Mutex::default(),
            });
            let most = options.threads.min(pool.current_num_threads());
            // On this thread, which is none of the pool's, as it waits for one of them.
            let (facts, still) = pool.in_place_scope(|scope| {
                let start = |count: usize| {
                    for asks in std::iter::repeat_n(asks.clone(), count) {
                        // cost: a task for each thread, at most one for each part.
                        scope.spawn(|_| work.run(bytes, asks, None));
                    }
                };
                let plan = || -> Result<(Facts, Vec<Option<Unit>>)> {
                    let imported = meta.imported_funcs;
                    let all = |k: usize| k == usize::MAX;
                    if !asks.is_some() {
                        work.set_parts(cut(program, imported, all)?);
                        start(most.min(work.count()));
                        return Ok((Facts::default(), Vec::new()));
                    }
                    // The glue is the first thread's, whatever the parts are.
                    if before.is_none() {
                        work.set_parts(cut(program, imported, all)?);
                        start(most.min(work.count()) - 1);
                    }
                    let (to, answer) = mpsc::channel();
                    let first = asks.clone();
                    // cost: one task, which makes the glue and then takes parts as the others do.
                    scope.spawn(|_| work.run(bytes, first, Some(to)));
                    let codes = kept::codes(program)?;
                    // None where that thread stopped with an error, which is in `made`.
                    let Ok(answer) = answer.recv() else {
                        return Ok((Facts::default(), Vec::new()));
                    };
                    let facts = Facts::of(&answer, &codes, imported, count_of(meta.known.len())?);
                    let Some(before) = before else {
                        return Ok((facts, Vec::new()));
                    };
                    let still = asks.still(before.facts.still(before.units, &facts, &codes));
                    let is_moved =
                        |k: usize| facts.functions.get(k).is_some_and(Function::is_moved);
                    let is_left =
                        |k: usize| is_moved(k) || still.get(k).is_some_and(Option::is_some);
                    let parts = cut(program, imported, is_left)?;
                    let more = most.min(parts.len()).saturating_sub(1);
                    work.set_parts(parts);
                    start(more);
                    Ok((facts, still))
                };
                let planned = plan();
                // No thread waits for parts that an error kept from being known.
                if work.parts.get().is_none() {
                    work.set_parts(Vec::new());
                }
                planned
            })?;
            let made = std::mem::take(&mut *lock(&work.made));
            if let Some(error) = made.error {
                return Err(error);
            }
            let units = made.parts.into_iter().collect::<Option<Vec<_>>>();
            let units = units.ok_or_else(|| bad("the translation left a part out"))?;
            let made = Translated {
                rest,
                places: made.places,
                units: in_order(units, still, meta.imported_funcs),
                facts,
            };
            Ok((made, meta, end))
        };
        let (asks, asked) = store.as_deref().map(Units::asks).unzip();
        let asks = asks.unwrap_or_default();
        std::thread::scope(|scope| {
            // cost: one thread; the store is asked once for each part.
            let made = scope.spawn(|| compile(asks));
            if let (Some(store), Some(asked)) = (store, asked) {
                store.serve(&asked);
            }
            made.join()
                .map_err(|_| bad("a thread that compiles stopped"))?
        })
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

    /// Compiles the words of a module's glue and functions, which came with it;
    /// `rest` is its program.
    pub fn of_words(meta: &Meta, rest: &[u8], parts: &[Vec<u32>]) -> Result<Code> {
        // Threads of their own: those of the pool may wait for the outcome.
        let units = std::thread::scope(|scope| {
            let threads = parts
                .iter()
                .map(|part| {
                    let builder = std::thread::Builder::new().stack_size(STACK);
                    builder.spawn_scoped(scope, move || Asks::default().units(part))
                })
                .collect::<std::io::Result<Vec<_>>>()?;
            let join = |thread: std::thread::ScopedJoinHandle<'_, _>| {
                thread.join().map_err(|_| bad("QBE stopped"))?
            };
            threads
                .into_iter()
                .map(join)
                .collect::<Result<Vec<Vec<Unit>>>>()
        });
        link(
            meta,
            Program::of(rest)?,
            &units?.into_iter().flatten().collect::<Vec<_>>(),
        )
    }

    /// Marker `Odbgloc` base emitted by `selfhost/src/qbe/func.hd` right before
    /// `Jhlt` in native OS-memory mode (`TRAP_LOC | trap_code`). Fits in QBE's
    /// 29-bit `Odbgloc` payload (`< 0x2000_0000`).
    const TRAP_LOC: u32 = 0x1FFF_FF00;
    const TRAP_LOC_END: u32 = TRAP_LOC + 32;

    /// The place of a function whose body is in place of the one call of it.
    const NOWHERE: u32 = u32::MAX;

    /// Those of a function's bodies in place of calls that code is still of, or
    /// whose own calls have such a body. QBE leaves no code of many a small one.
    ///
    /// Cost: O(log sites) a location and a body.
    pub(super) fn named<'a>(
        object: &qbe::Object,
        sites: &'a [Site],
    ) -> impl Iterator<Item = &'a Site> {
        let mut named = vec![false; sites.len()];
        // The bodies' places are in their order, and a body comes after the one
        // that calls it.
        let of = |wasm: u32| match wasm & !FRAMED {
            NO_LOC | 0..INLINED | TRAP_LOC..TRAP_LOC_END => None,
            wasm => sites
                .partition_point(|site| site.place <= wasm)
                .checked_sub(1),
        };
        for loc in object.locs.iter().chain(&object.cold_locs) {
            if let Some(k) = of(loc.wasm) {
                named[k] = true;
            }
        }
        for k in (0..sites.len()).rev() {
            if named[k]
                && let Some(caller) = of(sites[k].caller)
            {
                named[caller] = true;
            }
        }
        sites
            .iter()
            .zip(named)
            .filter_map(|(site, named)| named.then_some(site))
    }

    /// Puts the functions after one another: all code, then all that seldom runs,
    /// so that code which runs shares its pages and cache lines with no other, then
    /// all constants. The static data of `rest` comes before it in an image.
    fn link(meta: &Meta, rest: Program<'_>, units: &[Unit]) -> Result<Code> {
        let mut code = Code::default();
        // By symbol (`selfhost/src/qbe/il.hd`): the functions, the entries, of which
        // the imports have none, then the requests.
        let functions = meta.functions as usize;
        let data = rest.before_end(program::BYTES)?;
        let mut places = vec![NOWHERE; functions + meta.known.len() + EVERY_REQUEST.len()];
        let add = |code: &mut Code, bytes: &[u8], to: u32| {
            let at = align(&mut code.image, crate::arch::CODE_PAD, to)?;
            code.image.extend(bytes);
            Ok::<_, crate::Error>(at)
        };
        let texts: Vec<u32> = (units.iter())
            .map(|unit| add(&mut code, &unit.object.text, unit.object.align))
            .collect::<Result<_>>()?;
        let hot = align(&mut code.image, crate::arch::CODE_PAD, 16)?;
        let colds: Vec<u32> = (units.iter())
            .map(|unit| add(&mut code, &unit.object.cold, 16))
            .collect::<Result<_>>()?;
        code.text = align(&mut code.image, crate::arch::CODE_PAD, 16)?;
        // Where the places of each function's bodies in place of calls start:
        // after those of the functions before it.
        let mut inlined = Vec::with_capacity(units.len());
        let mut next = 0u32;
        for unit in units {
            inlined.push(next);
            next = (next.checked_add(unit.place.inlined))
                .filter(|places| *places < TRAP_LOC - INLINED)
                .ok_or_else(|| bad("the module is too large"))?;
        }
        let wasm = |k: usize, wasm: u32| match wasm & !FRAMED {
            NO_LOC => wasm,
            0..INLINED => wasm + units[k].place.body,
            _ => wasm + inlined[k],
        };
        let mut traps: Vec<(u32, u8)> = Vec::new();
        let mut locate = |k: usize, at: u32, locs: &[Loc]| {
            for loc in locs {
                let raw = loc.wasm & !FRAMED;
                if (TRAP_LOC..TRAP_LOC_END).contains(&raw) {
                    let pc_off = loc.offset + at;
                    let trap_code = (raw - TRAP_LOC) as u8;
                    traps.push((pc_off, trap_code));
                    #[cfg(target_arch = "aarch64")]
                    if let Some(slot) = code.image.get_mut(pc_off as usize..pc_off as usize + 4)
                        && *slot == 0x0108u32.to_le_bytes()
                    {
                        slot.copy_from_slice(&(0x0100u32 + u32::from(trap_code)).to_le_bytes());
                    }
                    continue;
                }
                code.locs.push(Loc {
                    offset: loc.offset + at,
                    wasm: wasm(k, loc.wasm),
                });
            }
        };
        for (k, unit) in units.iter().enumerate() {
            locate(k, texts[k], &unit.object.locs);
        }
        for (k, unit) in units.iter().enumerate() {
            locate(k, colds[k], &unit.object.cold_locs);
        }
        code.traps = traps.into_boxed_slice();
        let unknown = || bad("an unknown symbol");
        for (k, Unit { object, place, .. }) in units.iter().enumerate() {
            code.sites
                .extend(named(object, &place.sites).map(|site| Site {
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
            let rodata = align(&mut code.image, 0, 16)?;
            code.image.extend(&object.rodata);
            for relocation in &object.relocations {
                let symbol = &object.symbols[relocation.symbol as usize];
                let to = if symbol.global {
                    let number = *(place.symbols.get(symbol.id as usize)).ok_or_else(unknown)?;
                    if number & DATA != 0 {
                        data + i64::from(number & !DATA)
                    } else {
                        let place = places.get(number as usize).copied();
                        place
                            .filter(|at| *at != NOWHERE)
                            .ok_or_else(unknown)?
                            .into()
                    }
                } else {
                    i64::from(symbol.offset)
                        + i64::from(match symbol.section {
                            qbe::RODATA => rodata,
                            qbe::COLD => colds[k],
                            _ => texts[k],
                        })
                };
                let from = if relocation.cold { &colds } else { &texts };
                let at = (from[k] + relocation.offset) as usize;
                crate::arch::apply_relocation(
                    &mut code.image,
                    at,
                    to,
                    relocation.add,
                    relocation.kind,
                )?;
            }
        }
        code.frames.sort_stable_by_key(|frame| frame.offset);
        code.entries =
            places[functions..][..meta.known.len()][meta.imported_funcs as usize..].to_vec();
        places.truncate(functions);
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

    /// Pads `image` for what comes next at a multiple of `to`, and says where that
    /// starts.
    fn align(image: &mut Vec<u8>, with: u8, to: u32) -> Result<u32> {
        let to = to.max(16) as usize;
        image.resize(image.len().next_multiple_of(to), with);
        u32::try_from(image.len()).map_err(bad)
    }
}
#[cfg(feature = "compiler")]
pub use builder::{Code, Compiled, check, compile, of_words};

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::builder::named;
    use super::*;

    #[test]
    fn a_body_keeps_its_row_while_code_is_of_it_or_of_a_call_in_it() {
        let site = |place: u32, caller: u32| Site {
            place: INLINED + place,
            body: 0,
            func: place,
            caller,
        };
        // The third is in the first, and the fourth in the second.
        let sites = [
            site(0, 7),
            site(10, 9),
            site(20, INLINED + 3),
            site(30, INLINED + 12),
            site(40, 11),
        ];
        let loc = |wasm| Loc { offset: 0, wasm };
        let object = qbe::Object {
            locs: vec![loc(5), loc(NO_LOC), loc((INLINED + 29) | FRAMED)],
            cold_locs: vec![loc(INLINED + 40)],
            ..Default::default()
        };
        let named: Vec<u32> = named(&object, &sites).map(|site| site.func).collect();
        assert_eq!(named, [0, 20, 40]);
    }
}
