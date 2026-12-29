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

/// Minimum hot `.text` size before C³ call-graph function layout runs:
/// modules whose entire hot code fits within 256 KiB (~L1i/code working set)
/// do not suffer iTLB/i-cache thrashing and avoid `code.colds` index overhead.
const C3_MIN_TEXT_BYTES: usize = 256 * 1024;

/// Maximum bytes in a single C³ cluster (Ottoni & Maher, CGO'17): 16 x 16 KiB
/// pages keeps hot call chains tightly packed within L1i/L2i and iTLB sets.
const C3_MAX_CLUSTER_BYTES: u32 = 256 * 1024;

/// Maximum density degradation ratio permitted when merging two C³ clusters.
const C3_MAX_DENSITY_DEGRADE: u64 = 8;

fn uf_find(uf: &mut [u32], mut x: u32) -> u32 {
    let mut r = x;
    while uf[r as usize] != r {
        r = uf[r as usize];
    }
    while uf[x as usize] != r {
        let nx = uf[x as usize];
        uf[x as usize] = r;
        x = nx;
    }
    r
}

struct UnitOrder {
    glue: Vec<usize>,
    /// Own-function units in C³ layout order: `(unit_index, func_index)`.
    own: Vec<(usize, u32)>,
}

/// Orders module-defined functions using static C³ (Call-Chain Clustering,
/// Ottoni & Maher CGO'17 / HHVM / BOLT / LLD `--call-graph-sort`) built
/// directly from `object.relocations`:
/// 1. Hot reachability BFS from exports, `start`, and table elements over
///    non-cold call relocations segregates cold-only error/panic helpers to
///    the end of `.text`.
/// 2. Bottom-up union-find + singly-linked-list cluster merging (`O((V+E) log V)`,
///    strictly iterative) colocates callers with their primary callees.
/// 3. Clusters are emitted in descending call-density order so the hottest
///    call chains share the fewest i-cache lines and iTLB pages.
fn order_units(meta: &Meta, units: &[Unit]) -> Option<UnitOrder> {
    let own_start = meta.imported_funcs;
    let total_funcs = meta.funcs.len() as u32;
    let n_own = total_funcs.saturating_sub(own_start) as usize;
    if n_own < 2 {
        return None;
    }

    let mut glue = Vec::new();
    let mut func_to_unit: Vec<Option<usize>> = vec![None; n_own];
    let mut own_present = 0usize;
    let mut own_text_bytes = 0usize;

    for (k, Unit { object, place, .. }) in units.iter().enumerate() {
        let mut defined_own: Option<u32> = None;
        let mut multiple = false;
        for sym in &object.symbols {
            if sym.global
                && sym.section == qbe::TEXT
                && let Some(&global_id) = place.symbols.get(sym.id as usize)
                && global_id >= own_start
                && global_id < total_funcs
            {
                if defined_own.is_some() {
                    multiple = true;
                } else {
                    defined_own = Some(global_id);
                }
            }
        }
        match defined_own {
            Some(f) if !multiple && !object.text.is_empty() => {
                let idx = (f - own_start) as usize;
                if func_to_unit[idx].is_none() {
                    func_to_unit[idx] = Some(k);
                    own_present += 1;
                    own_text_bytes += object.text.len().next_multiple_of(16);
                } else {
                    glue.push(k);
                }
            }
            _ => glue.push(k),
        }
    }
    if own_present < 2 || own_text_bytes < C3_MIN_TEXT_BYTES {
        return None;
    }

    // Build directed hot call graph and incoming edges from relocations.
    let mut hot_out: Vec<Vec<(u32, u32)>> = vec![Vec::new(); n_own];
    let mut hot_in_edges: Vec<Vec<(u32, u32)>> = vec![Vec::new(); n_own];
    let mut hot_in_deg = vec![0u32; n_own];
    let mut hot_out_deg = vec![0u32; n_own];

    for u in 0..n_own {
        let Some(k) = func_to_unit[u] else { continue };
        let Unit { object, place, .. } = &units[k];
        let mut targets: Vec<u32> = Vec::new();
        for rel in &object.relocations {
            if rel.cold {
                continue;
            }
            let sym = &object.symbols[rel.symbol as usize];
            if !sym.global {
                continue;
            }
            let Some(&gid) = place.symbols.get(sym.id as usize) else {
                continue;
            };
            if gid < own_start || gid >= total_funcs {
                continue;
            }
            let v = (gid - own_start) as usize;
            if v != u && func_to_unit[v].is_some() {
                targets.push(v as u32);
            }
        }
        if targets.is_empty() {
            continue;
        }
        targets.sort_stable();
        let mut i = 0;
        while i < targets.len() {
            let v = targets[i];
            let mut j = i + 1;
            while j < targets.len() && targets[j] == v {
                j += 1;
            }
            let w = (j - i) as u32;
            hot_out[u].push((v, w));
            hot_in_edges[v as usize].push((u as u32, w));
            hot_out_deg[u] = hot_out_deg[u].saturating_add(w);
            hot_in_deg[v as usize] = hot_in_deg[v as usize].saturating_add(w);
            i = j;
        }
    }

    // Iterative BFS from externally visible roots over non-cold edges to
    // identify functions reachable on non-trap paths vs cold-only helpers.
    let mut is_hot = vec![false; n_own];
    let mut queue: Vec<usize> = Vec::new();
    let mut mark_root = |f: u32| {
        if f >= own_start && f < total_funcs {
            let idx = (f - own_start) as usize;
            if func_to_unit[idx].is_some() && !is_hot[idx] {
                is_hot[idx] = true;
                queue.push(idx);
            }
        }
    };
    for (_, ext) in &meta.exports {
        if let meta::Extern::Func(f) = *ext {
            mark_root(f);
        }
    }
    if let Some(f) = meta.start {
        mark_root(f);
    }
    for elem in &meta.elements {
        for item in &elem.items {
            if let Some(f) = *item {
                mark_root(f);
            }
        }
    }
    for expr in &meta.starts {
        for step in expr {
            if let meta::Step::Func(f) = *step {
                mark_root(f);
            }
        }
    }
    let mut qhead = 0;
    while qhead < queue.len() {
        let u = queue[qhead];
        qhead += 1;
        for &(v, _) in &hot_out[u] {
            let vi = v as usize;
            if !is_hot[vi] {
                is_hot[vi] = true;
                queue.push(vi);
            }
        }
    }

    // C³ cluster structures using union-find + singly-linked lists (O(1) merge).
    let mut uf: Vec<u32> = (0..n_own as u32).collect();
    let head: Vec<u32> = (0..n_own as u32).collect();
    let mut tail: Vec<u32> = (0..n_own as u32).collect();
    let mut next: Vec<u32> = vec![u32::MAX; n_own];
    let mut csize: Vec<u32> = vec![0; n_own];
    let mut cweight: Vec<u64> = vec![0; n_own];
    let mut alive: Vec<bool> = vec![false; n_own];
    let mut hot_funcs: Vec<usize> = Vec::with_capacity(queue.len());
    let mut cold_funcs: Vec<usize> = Vec::new();

    for idx in 0..n_own {
        let Some(k) = func_to_unit[idx] else { continue };
        let sz = (units[k].object.text.len().next_multiple_of(16) as u32).max(16);
        csize[idx] = sz;
        if is_hot[idx] {
            cweight[idx] = 1 + u64::from(hot_in_deg[idx]) + u64::from(hot_out_deg[idx]);
            alive[idx] = true;
            hot_funcs.push(idx);
        } else {
            cold_funcs.push(idx);
        }
    }

    // Process hot functions in descending weight order (smaller size breaks ties).
    hot_funcs.sort_stable_by(|&a, &b| {
        cweight[b]
            .cmp(&cweight[a])
            .then_with(|| csize[a].cmp(&csize[b]))
            .then_with(|| a.cmp(&b))
    });

    for &v in &hot_funcs {
        let mut best_pred: Option<(u32, u32, u64)> = None;
        for &(u, w) in &hot_in_edges[v] {
            if !is_hot[u as usize] {
                continue;
            }
            let cand = (w, cweight[u as usize]);
            if best_pred.is_none_or(|(_, bw, bwu)| (w, cand.1) > (bw, bwu)) {
                best_pred = Some((u, w, cand.1));
            }
        }
        let Some((u, _, _)) = best_pred else { continue };
        let cu = uf_find(&mut uf, u) as usize;
        let cv = uf_find(&mut uf, v as u32) as usize;
        if cu == cv {
            continue;
        }
        let merged_sz = csize[cu].saturating_add(csize[cv]);
        if merged_sz > C3_MAX_CLUSTER_BYTES {
            continue;
        }
        let merged_w = cweight[cu].saturating_add(cweight[cv]);
        let degrade = u128::from(C3_MAX_DENSITY_DEGRADE);
        let lhs = u128::from(merged_w) * degrade;
        let msz = u128::from(merged_sz);
        if lhs * u128::from(csize[cu]) < u128::from(cweight[cu]) * msz
            || lhs * u128::from(csize[cv]) < u128::from(cweight[cv]) * msz
        {
            continue;
        }
        // Append cv's list onto the end of cu's list in O(1).
        next[tail[cu] as usize] = head[cv];
        tail[cu] = tail[cv];
        csize[cu] = merged_sz;
        cweight[cu] = merged_w;
        uf[cv] = cu as u32;
        alive[cv] = false;
    }

    let mut clusters: Vec<usize> = (0..n_own).filter(|&i| alive[i]).collect();
    clusters.sort_stable_by(|&a, &b| {
        let lhs = u128::from(cweight[b]) * u128::from(csize[a]);
        let rhs = u128::from(cweight[a]) * u128::from(csize[b]);
        lhs.cmp(&rhs)
            .then_with(|| cweight[b].cmp(&cweight[a]))
            .then_with(|| a.cmp(&b))
    });

    let mut own = Vec::with_capacity(own_present);
    for c in clusters {
        let mut cur = head[c];
        while cur != u32::MAX {
            let idx = cur as usize;
            own.push((func_to_unit[idx].expect("present"), own_start + cur));
            cur = next[idx];
        }
    }
    for idx in cold_funcs {
        own.push((func_to_unit[idx].expect("present"), own_start + idx as u32));
    }
    debug_assert_eq!(own.len(), own_present);
    Some(UnitOrder { glue, own })
}

/// Puts the functions after one another: all code, then all that seldom runs,
/// so that code which runs shares its pages and cache lines with no other, then
/// all constants. Large modules use static C³ call-graph layout (`order_units`).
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
    let ordered = order_units(meta, units);
    let mut texts = vec![0u32; units.len()];
    if let Some(order) = &ordered {
        for &k in &order.glue {
            texts[k] = add(&mut code, &units[k].object.text)?;
        }
        for &(k, func) in &order.own {
            let at = add(&mut code, &units[k].object.text)?;
            texts[k] = at;
            // Record every reordered own function in `code.colds` (sorted by
            // offset) so `Inner::place(pc)` resolves any pc >= first own func
            // in O(log N) without requiring monotonic `funcs` offsets.
            code.colds.push(Cold { offset: at, func });
        }
    } else {
        for (k, unit) in units.iter().enumerate() {
            texts[k] = add(&mut code, &unit.object.text)?;
        }
    }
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
    if let Some(order) = &ordered {
        for &k in &order.glue {
            locate(k, texts[k], &units[k].object.locs);
        }
        for &(k, _) in &order.own {
            locate(k, texts[k], &units[k].object.locs);
        }
    } else {
        for (k, unit) in units.iter().enumerate() {
            locate(k, texts[k], &unit.object.locs);
        }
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
    // is none of these. When C³ reorders own functions, every own entry is at
    // least the first own offset so glue lookups fall through to None while
    // own/cold lookups resolve via `code.colds`.
    if ordered.is_some() {
        for place in &mut places {
            if *place == NOWHERE {
                *place = hot;
            }
        }
    } else {
        let mut next = hot;
        for place in places.iter_mut().rev() {
            if *place == NOWHERE {
                *place = next;
            }
            next = *place;
        }
    }
    code.funcs = places;
    Ok(code)
}

/// Pads `image` for what comes next, and says where that starts.
fn align(image: &mut Vec<u8>, with: u8) -> Result<u32> {
    image.resize(image.len().next_multiple_of(16), with);
    u32::try_from(image.len()).map_err(bad)
}
