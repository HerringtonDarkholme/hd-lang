//! A link's units: each from the store while its key and its reads are
//! unchanged, else from the emitter written in hd ([`crate::ported`],
//! #3384), which answers a few requests at once for the instances and then for
//! the count shims, so what crosses to it is what an edit reaches, not the
//! program.

use std::ops::Range;
use std::sync::Arc;

use hd_base::{Hash128, HashMap, HashSet, InstId, NotImplemented, SliceSort, Stage, StageResult};
use hd_tir::ir::Body;
use hd_types::Ty;

use crate::module::wire::Emitted;
use crate::module::wire::{Out, Wire as _};
use crate::module::{Facts, Module, ShimRequest};
use crate::ported::{AskShims, Link, Reads, Unit};
use crate::units::Keys;
use crate::{Input, StoredUnit, emit};

/// One instance's unit on its way to the merge.
pub(crate) struct Made {
    pub id: InstId,
    pub unit: Emitted,
    /// Whether the store held it.
    pub reused: bool,
}

/// A unit that is looked up, asked for, or made.
struct Part {
    id: InstId,
    /// Its key in the store, when it can be stored.
    key: Option<Hash128>,
    unit: Option<Emitted>,
    reused: bool,
    /// The stored form of a unit from the store, where the store's units are
    /// checked: it is asked for again and compared.
    checked: Option<Unit>,
    /// The emitter's answer, and its request's place among the link's and
    /// its own in it.
    answer: Option<(usize, usize, Unit)>,
}

/// The units of `input`'s instances, in the link's order.
///
/// Cost: one lookup for each instance, and one emission of each that the
/// store does not hold; the emission ([`batches`]) and a part's reading and
/// its locals run on the task's `threads`.
pub(crate) fn instances<'a>(
    input: &Input<'a>,
    m: &Module,
    groups: &emit::BodyGroups<'a>,
    keys: Option<&Keys<'_, '_>>,
    threads: Threads<'_>,
) -> StageResult<Vec<Made>> {
    let facts = &*m.shared_facts();
    let table = &input.collected.table;
    // The instance's key holds its type arguments, which a stored entry
    // names by position.
    let known = |id: InstId| input.pool.list_items(table.args[id.idx()]);
    let mut parts: Vec<Part> = (input.order.iter())
        .map(|&id| Part {
            id,
            key: None,
            unit: None,
            reused: false,
            checked: None,
            answer: None,
        })
        .collect();
    if let Some(keys) = keys {
        hd_sched::par_each_mut(&mut parts, |_, part| {
            part.key = keys.key(part.id);
            let Some(key) = part.key else { return };
            let Some((unit, checked)) = stored(facts, keys, key, known(part.id)) else {
                return;
            };
            part.unit = Some(unit);
            part.reused = true;
            part.checked = checked;
        });
    }
    let asked: Vec<usize> = (parts.iter().enumerate())
        .filter(|(_, part)| part.unit.is_none() || part.checked.is_some())
        .map(|(at, _)| at)
        .collect();
    let ids: Vec<InstId> = asked.iter().map(|&at| parts[at].id).collect();
    let weights = ids
        .iter()
        .map(|&id| 1 + (input.body)(id).map_or(0, Body::len));
    let batches = batches(weights, hd_sched::map_width());
    let answered = threads.each(&batches, |ids_of| {
        let _span =
            hd_base::trace::span("phase", || format!("link: emit batch of {}", ids_of.len()));
        let link = Link::new(input, m, groups, &ids[ids_of])?;
        let answers = input.ported.emit(&link)?;
        Ok((link, answers))
    });
    let mut links = Vec::with_capacity(batches.len());
    for (ids_of, answered) in batches.iter().zip(answered) {
        let (link, answers) = answered?;
        for (n, (&at, answer)) in asked[ids_of.clone()].iter().zip(answers).enumerate() {
            match answer {
                Ok(unit) => parts[at].answer = Some((links.len(), n, unit)),
                Err(why) => {
                    let named = link.call_types(input.pool, n);
                    return Err(refused(input, parts[at].id, &named, &why));
                }
            }
        }
        links.push(link);
    }
    hd_sched::par_each_mut(&mut parts, |_, part| {
        let Some((of, n, unit)) = part.answer.take() else {
            return;
        };
        let own = table.key[part.id.idx()];
        let Some(unit) = Emitted::read(unit) else {
            return;
        };
        if let Some(stored) = part.checked.take() {
            let path = || (input.path)(table.item[part.id.idx()]);
            assert_same(&unit, &stored, path);
            return;
        }
        // What the unit read of other bodies and of other instances.
        let read = links[of].reads_of(n);
        part.unit = Some(match (keys, part.key) {
            (Some(keys), Some(key)) => store(facts, keys, (own, key), unit, read, known(part.id)),
            _ => unit,
        });
    });
    (parts.into_iter())
        .map(|part| {
            Ok(Made {
                id: part.id,
                unit: part.unit.ok_or_else(another_form)?,
                reused: part.reused,
            })
        })
        .collect()
}

/// The fewest instructions of the bodies of one request, when there are more
/// than one: an instance of the stage and the tables that two requests both
/// name cost about what emitting a few thousand instructions does.
pub const BATCH: usize = 1 << 14;

/// The parts of a link's instances, whose bodies hold `weights` instructions,
/// that each go to the emitter in a request of their own, on `threads`
/// threads: runs of neighbours of about equal weight. A unit does not depend
/// on what is asked with it, so the parts change no byte of the link.
///
/// LLVM's `ParallelCodeGen` and rustc's codegen units split a module the same
/// way; here nothing is lost by it, since inlining is done.
///
/// Cost: one walk. Two parts a thread, so that a slow one leaves no thread
/// idle for long.
#[must_use]
pub fn batches(weights: impl Iterator<Item = usize>, threads: usize) -> Vec<Range<usize>> {
    let weights: Vec<usize> = weights.collect();
    let total: usize = weights.iter().sum();
    let most = if threads == 1 { 1 } else { 2 * threads };
    let size = total.div_ceil(most).max(BATCH);
    let mut out = Vec::new();
    let (mut from, mut held) = (0, 0);
    for (at, weight) in weights.iter().enumerate() {
        held += weight;
        if held >= size {
            out.push(from..at + 1);
            (from, held) = (at + 1, 0);
        }
    }
    if from < weights.len() {
        out.push(from..weights.len());
    }
    out
}

/// Writes the symbol of count shim `request`, whose function takes `width`
/// values (`Sym` of `selfhost/src/emit/sym.hd`): its shape's key, and for one
/// that is not a cell's glue its kind and whether it runs a `Drop` hook, so
/// that releasing nothing counted is not doing nothing.
pub(crate) fn put_shim_sym(
    input: &Input<'_>,
    &(t, kind, portion, _, key): &ShimRequest,
    width: u32,
    o: &mut Out,
) {
    use hd_layout::shims::{Portion, Shim};
    if kind == Shim::CellDrop {
        o.w.u8(2);
        return key.put(o);
    }
    let hooked = kind == Shim::Release
        && portion != Portion::Thin
        && hd_layout::holds_drop(input.pool, input.env, t);
    o.w.u8(1);
    (key, kind == Shim::Retain, width, hooked).put(o);
}

/// What a thread of the link's maps puts in place before it asks a type's
/// facts, which the link's own thread has: the link's mutation targets, and its
/// key for a thread's layout cache.
#[derive(Clone, Copy)]
pub(crate) struct Threads<'a> {
    pub targets: Option<&'a Arc<HashSet<Ty>>>,
    pub layouts: u64,
}

impl Threads<'_> {
    /// Runs `f` for each part of a request, on the task's threads.
    fn each<R: Send>(
        self,
        parts: &[Range<usize>],
        f: impl Fn(Range<usize>) -> R + Sync + Send,
    ) -> Vec<R> {
        hd_sched::par_map(parts, |of| {
            let _cycles = crate::cycle::mutation_targets(self.targets.cloned());
            hd_layout::cached_for_run(self.layouts, || f(of.clone()))
        })
    }
}

/// The unit of each count shim that `m` waits for (`Module::shim_key`), and
/// of each that those ask for, by key: the stored ones, then the rest from
/// the emitter. A shim is an instance of its lang item at its type whose one
/// parameter is lent, so the shim's own statements are its only counts.
///
/// With the link's unit `keys`, a shim is a unit too: stored under its
/// key, which names its shape in every build
/// (`hd_layout::shims::Counts::shape`), and taken from the store while its
/// reads are unchanged, as an instance's unit is (#2423). The link takes them
/// in the order the module asks, wherever each came from, so the module's
/// bytes do not depend on the store or on the threads. Cost: each shim emitted
/// or read once.
pub(crate) fn shim_units(
    input: &Input<'_>,
    m: &Module,
    keys: Option<&Keys<'_, '_>>,
    threads: Threads<'_>,
) -> StageResult<HashMap<Hash128, Emitted>> {
    let mut shims = Shims {
        input,
        facts: m.shared_facts(),
        keys,
        made: HashMap::default(),
        checked: HashMap::default(),
        seen: HashSet::default(),
    };
    let mut missing = shims.look(m.shim_queue.clone());
    // Most shims that these ask for are among them. So threads make these
    // alone, and one request makes what they lack with all that it asks for
    // in turn: a nest of types is one request, not one for each level.
    let parts = batches(missing.iter().map(|_| SHIM), hd_sched::map_width());
    if parts.len() > 1 {
        let answered = threads.each(&parts, |of| {
            let ask = AskShims {
                asked: missing[of].to_vec(),
                had: None,
            };
            let link = Link::of_shims(input, m, ask);
            let answers = input.ported.emit(&link)?;
            Ok((link, answers))
        });
        let mut asked = Vec::new();
        for (of, answered) in parts.iter().zip(answered) {
            let (link, answers) = answered?;
            for (&ask, answer) in missing[of.clone()].iter().zip(answers) {
                asked.extend(shims.take(&link, ask, answer)?);
            }
        }
        missing = shims.look(asked);
    }
    if missing.is_empty() {
        return shims.done();
    }
    // The stage answers with the shims asked for, then those each one asks
    // for in turn that the link does not have.
    let mut asked: HashSet<Hash128> = (shims.made.keys())
        .filter(|&key| !shims.checked.contains_key(key))
        .copied()
        .collect();
    let mut have: Vec<Hash128> = asked.iter().copied().collect();
    have.sort_stable();
    let ask = AskShims {
        asked: missing.clone(),
        had: Some(have),
    };
    let link = Link::of_shims(input, m, ask);
    let mut order = Vec::new();
    let mut next = missing;
    for (at, answer) in input.ported.emit(&link)?.into_iter().enumerate() {
        order.extend(next.drain(..).filter(|ask| asked.insert(ask.4)));
        let ask = *(order.get(at)).ok_or_else(another_form)?;
        next.extend(shims.take(&link, ask, answer)?);
    }
    if next.iter().any(|ask| !asked.contains(&ask.4)) {
        return Err(another_form());
    }
    shims.done()
}

/// What a count shim adds to the weight of its request ([`batches`]), in
/// instructions: its emission makes its body too.
const SHIM: usize = 1 << 7;

/// The count shims of a link, on their way to its request.
struct Shims<'i, 'a, 'k, 's> {
    input: &'i Input<'a>,
    facts: Arc<Facts>,
    keys: Option<&'i Keys<'k, 's>>,
    made: HashMap<Hash128, Emitted>,
    /// The stored form of each that is asked for again and compared.
    checked: HashMap<Hash128, Unit>,
    seen: HashSet<Hash128>,
}

impl Shims<'_, '_, '_, '_> {
    /// The key holds the shim's type, so its unit names that type and its
    /// parts by position: a nest's shims write a row per part, not their
    /// whole types (#3342).
    fn known(&self, ask: &ShimRequest) -> Vec<Ty> {
        hd_types::wire::with_parts(self.input.pool, ask.0)
    }

    /// Takes the stored ones of `queue`, and of what those ask for. Returns
    /// the ones to emit.
    fn look(&mut self, mut queue: Vec<ShimRequest>) -> Vec<ShimRequest> {
        let mut missing = Vec::new();
        while let Some(ask) = queue.pop() {
            if !self.seen.insert(ask.4) {
                continue;
            }
            let found = self.keys.and_then(|keys| {
                let key = keys.shim_key(ask.4, ask.0)?;
                stored(&self.facts, keys, key, &self.known(&ask))
            });
            let Some((unit, again)) = found else {
                missing.push(ask);
                continue;
            };
            queue.extend(unit.shims());
            self.made.insert(ask.4, unit);
            if let Some(again) = again {
                self.checked.insert(ask.4, again);
                missing.push(ask);
            }
        }
        missing
    }

    /// Takes the `answer` to `ask` of `link`, and returns the shims its unit
    /// asks for.
    fn take(
        &mut self,
        link: &Link<'_>,
        ask: ShimRequest,
        answer: Result<Unit, String>,
    ) -> StageResult<Vec<ShimRequest>> {
        let unit = answer.map_err(|why| stage_bug("a count shim", &why))?;
        let mut unit = Emitted::read(unit).ok_or_else(another_form)?;
        let asked = unit.shims().collect();
        if let Some(stored) = self.checked.remove(&ask.4) {
            assert_same(&unit, &stored, || "a count shim".to_owned());
            return Ok(asked);
        }
        crate::work::shim_emitted();
        if let Some(keys) = self.keys
            && let Some(key) = keys.shim_key(ask.4, ask.0)
        {
            let read = link.shim_reads(self.input, &ask);
            let known = self.known(&ask);
            unit = store(&self.facts, keys, (ask.4, key), unit, &read, &known);
        }
        self.made.insert(ask.4, unit);
        Ok(asked)
    }

    fn done(self) -> StageResult<HashMap<Hash128, Emitted>> {
        if !self.checked.is_empty() {
            return Err(another_form());
        }
        Ok(self.made)
    }
}

/// The unit stored under `key`, while what its emission read is unchanged, and
/// the entry when the store's units are checked.
fn stored(
    facts: &Facts,
    keys: &Keys<'_, '_>,
    key: Hash128,
    known: &[Ty],
) -> Option<(Emitted, Option<Unit>)> {
    let stored = keys.store.get(key, known)?;
    if !keys.fresh(facts, &stored.reads) || !keys.store.unchanged(&stored.summaries) {
        return None;
    }
    let unit = (stored.bytes, stored.tys);
    let checked = keys.store.verify().then(|| unit.clone());
    Some((Emitted::read(unit)?, checked))
}

/// Stores `unit`, of the instance or shim keyed `own`, under `key` with what it
/// `read`, unless it may not be stored; gives it back.
fn store(
    facts: &Facts,
    keys: &Keys<'_, '_>,
    (own, key): (Hash128, Hash128),
    mut unit: Emitted,
    read: &Reads,
    known: &[Ty],
) -> Emitted {
    let entry = || {
        Some((
            read.summaries.as_ref()?,
            keys.reads(facts, own, read.insts.clone())?,
        ))
    };
    if let Some((summaries, reads)) = entry() {
        let (bytes, tys) = unit.stored;
        let entry = StoredUnit {
            reads,
            tys,
            bytes,
            summaries: summaries.to_vec(),
        };
        keys.store.put(key, &entry, known);
        unit.stored = (entry.bytes, entry.tys);
    }
    unit
}

/// Panics unless `unit`, emitted again, is what the store holds of it.
fn assert_same(unit: &Emitted, stored: &Unit, path: impl Fn() -> String) {
    assert!(
        unit.stored == *stored,
        "a stored unit of {} differs from its emission again",
        path()
    );
}

/// The error of instance `id`, which the emitter refused for `why`: the
/// language limit that one of its types breaks, at the code that asked for
/// the instance, else a bug. `named` are the types that only its calls name,
/// as the element an intrinsic sizes.
///
/// Cost: one layout of each type of the body, on a failed link only.
fn refused(input: &Input<'_>, id: InstId, named: &[Ty], why: &str) -> NotImplemented {
    let error = (input.body)(id)
        .and_then(|b| broken_limit(input, b, named))
        .unwrap_or_else(|| stage_bug(&(input.path)(input.collected.table.item[id.idx()]), why));
    crate::locate_unit_error(input, id, error)
}

/// The limit that the first type of `b` or of `named` with no layout breaks,
/// or that the captures of one of its closures break together
/// (`types.limit.value-size.error`).
fn broken_limit(input: &Input<'_>, b: &Body, named: &[Ty]) -> Option<NotImplemented> {
    let (pool, env) = (input.pool, input.env);
    let held = crate::ported::referents(input, b);
    let recursive = hd_tir::own::RecursiveBindings::new(b);
    let captured = |ci: usize| {
        let fields: Vec<_> = hd_tir::own::closure_captures(b, ci, &recursive)
            .map(|(l, shared)| (b.local_ty[l.idx()], shared))
            .collect();
        hd_layout::env_mem(pool, env, &fields).err()
    };
    (b.ty.iter().chain(&b.local_ty).chain(&held).chain(named))
        .filter(|&&t| !matches!(pool.get(t), hd_types::TyData::Poison))
        .find_map(|&t| hd_layout::mem(pool, env, t).err())
        .or_else(|| {
            (0..b.len())
                .filter(|&i| b.tags[i] == hd_tir::ir::Tag::Closure)
                .find_map(captured)
        })
}

fn stage_bug(what: &str, why: &str) -> NotImplemented {
    NotImplemented::bug(
        Stage::Emit,
        format!("the `emit` stage refused {what}: {why}"),
    )
}

fn another_form() -> NotImplemented {
    NotImplemented::bug(Stage::Emit, "the `emit` stage gave a unit of another form")
}
