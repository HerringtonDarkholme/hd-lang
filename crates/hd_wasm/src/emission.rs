//! A link's units: each from the store while its key and its reads are
//! unchanged, else from the emitter written in hd ([`crate::ported`],
//! #3384), which answers one request for the instances and one for the
//! count shims, so what crosses to it is what an edit reaches, not the
//! program.

use hd_base::{Hash128, HashMap, HashSet, InstId, NotImplemented, Stage, StageResult};
use hd_tir::ir::Body;
use hd_types::Ty;

use crate::module::{Emitted, Facts, Module, ShimRequest, Sym, wire};
use crate::ported::{Link, Reads, Unit};
use crate::units::Keys;
use crate::{Input, Reads as _, StoredUnit, emit};

/// One instance's unit on its way to the merge.
pub(crate) struct Made {
    pub id: InstId,
    pub unit: Emitted,
    /// What its emission read ([`StoredUnit::emission`]).
    pub emission: Option<Hash128>,
    /// Whether the store held it.
    pub reused: bool,
}

/// A unit that is looked up, asked for, or made.
struct Part {
    id: InstId,
    /// Its key in the store, when it can be stored.
    key: Option<Hash128>,
    unit: Option<Emitted>,
    emission: Option<Hash128>,
    reused: bool,
    /// The stored form of a unit from the store, where the store's units are
    /// checked: it is asked for again and compared.
    checked: Option<StoredUnit>,
    /// The emitter's answer, and its place in the request.
    answer: Option<(usize, Unit)>,
}

/// The units of `input`'s instances, in the link's order.
///
/// Cost: one lookup for each instance, and one emission of each that the
/// store does not hold; a part's reading and its locals run on the task's
/// threads.
pub(crate) fn instances<'a>(
    input: &Input<'a>,
    m: &Module,
    groups: &emit::BodyGroups<'a>,
    keys: Option<&Keys<'_, '_>>,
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
            emission: None,
            reused: false,
            checked: None,
            answer: None,
        })
        .collect();
    if let Some(keys) = keys {
        hd_sched::par_each_mut(&mut parts, |_, part| {
            part.key = keys.key(part.id);
            let Some(key) = part.key else { return };
            let Some((unit, stored)) = stored(facts, keys, key, known(part.id)) else {
                return;
            };
            part.emission = Some(stored.emission(key));
            part.unit = Some(unit);
            part.reused = true;
            part.checked = keys.store.verify().then_some(stored);
        });
    }
    let asked: Vec<usize> = (parts.iter().enumerate())
        .filter(|(_, part)| part.unit.is_none() || part.checked.is_some())
        .map(|(at, _)| at)
        .collect();
    let ids: Vec<InstId> = asked.iter().map(|&at| parts[at].id).collect();
    let link = Link::new(input, m, groups, &ids);
    if !ids.is_empty() {
        let answers = input.ported.emit(&link)?;
        for (n, (at, answer)) in asked.into_iter().zip(answers).enumerate() {
            match answer {
                Ok(unit) => parts[at].answer = Some((n, unit)),
                Err(why) => return Err(refused(input, parts[at].id, &why)),
            }
        }
    }
    // The link's init constants fold rewrites an init's locals first
    // (`opt::constants`), so an init's unit leaves them to the link.
    let inits: HashSet<Hash128> = facts.init_insts.iter().copied().collect();
    hd_sched::par_each_mut(&mut parts, |_, part| {
        let Some((n, (bytes, tys))) = part.answer.take() else {
            return;
        };
        let own = table.key[part.id.idx()];
        let Some(mut unit) = wire::decode(&bytes, &tys) else {
            return;
        };
        if !input.optimized() && !inits.contains(&own) {
            unit.share_locals();
        }
        if let Some(stored) = part.checked.take() {
            let path = || (input.path)(table.item[part.id.idx()]);
            assert_same(&unit, &stored, path);
            return;
        }
        // What the unit read of other bodies and of other instances.
        let read = link.reads_of(n);
        if let (Some(keys), Some(key)) = (keys, part.key)
            && let Some(unit) = to_store(facts, keys, own, &unit, read)
        {
            part.emission = Some(unit.emission(key));
            keys.store.put(key, &unit, known(part.id));
        }
        part.unit = Some(unit);
    });
    (parts.into_iter())
        .map(|part| {
            Ok(Made {
                id: part.id,
                unit: part.unit.ok_or_else(another_form)?,
                emission: part.emission,
                reused: part.reused,
            })
        })
        .collect()
}

/// Defines each count shim the units asked for (`Module::shim_key`), and
/// those that they ask for, until none is left: an instance of its lang
/// item at its type whose one parameter is lent, so the shim's own
/// statements are its only counts.
///
/// With the link's unit `keys`, a shim is a unit too: stored under its
/// key, which names its shape in every build
/// (`hd_layout::shims::Counts::shape`), and taken from the store while its
/// reads are unchanged, as an instance's unit is (#2423). They merge in the
/// order the module asks, wherever each came from, so the module's bytes do
/// not depend on the store. Cost: each shim emitted or read once.
pub(crate) fn shims(
    input: &Input<'_>,
    m: &mut Module,
    keys: Option<&Keys<'_, '_>>,
) -> StageResult<()> {
    let mut made = shim_units(input, m, keys)?;
    while let Some(request) = m.shim_queue.pop() {
        // ruled out: `shim_units` follows every request of every unit.
        let unit = emit::required(made.remove(&request.4), "a requested count shim");
        let f = m.merge(
            unit,
            crate::static_data::DataRank::Toolchain,
            // ruled out: a count shim coerces nothing.
            |_, _| Err(emit::dyn_value::no_table()),
        )?;
        let sym = shim_sym(input, &request, f.params.len());
        m.define(sym, f);
    }
    Ok(())
}

/// The symbol of count shim `request`, whose function takes `width` values.
fn shim_sym(input: &Input<'_>, &(t, kind, portion, _, key): &ShimRequest, width: usize) -> Sym {
    use hd_layout::shims::{Portion, Shim};
    let width = u32::try_from(width).unwrap_or(u32::MAX);
    let hooked = kind == Shim::Release
        && portion != Portion::Thin
        && hd_layout::holds_drop(input.pool, input.env, t);
    match kind {
        Shim::CellDrop => Sym::CellDrop(key),
        _ => Sym::Shim(key, kind == Shim::Retain, width, hooked),
    }
}

/// The unit of each count shim that `m` waits for, and of each that those
/// ask for, by key: the stored ones, then the rest from one request.
fn shim_units(
    input: &Input<'_>,
    m: &Module,
    keys: Option<&Keys<'_, '_>>,
) -> StageResult<HashMap<Hash128, Emitted>> {
    let facts = &*m.shared_facts();
    let mut made = HashMap::default();
    let mut checked = HashMap::default();
    let mut missing = Vec::new();
    let mut seen = HashSet::default();
    let mut queue = m.shim_queue.clone();
    // The key holds the shim's type, so its unit names that type and its
    // parts by position: a nest's shims write a row per part, not their
    // whole types (#3342).
    let known = |ask: &ShimRequest| hd_types::wire::with_parts(input.pool, ask.0);
    while let Some(ask) = queue.pop() {
        if !seen.insert(ask.4) {
            continue;
        }
        let found = keys.and_then(|keys| {
            let key = keys.shim_key(ask.4, ask.0)?;
            stored(facts, keys, key, &known(&ask))
        });
        let Some((unit, stored)) = found else {
            missing.push(ask);
            continue;
        };
        queue.extend(unit.shims());
        made.insert(ask.4, unit);
        if keys.is_some_and(|keys| keys.store.verify()) {
            checked.insert(ask.4, stored);
            missing.push(ask);
        }
    }
    if missing.is_empty() {
        return Ok(made);
    }
    let link = Link::of_shims(input, m, missing.clone());
    // The stage answers with the shims asked for, then those each one asks
    // for in turn.
    let mut asked = HashSet::default();
    let mut order = Vec::new();
    let mut next = missing;
    for (at, answer) in input.ported.emit(&link)?.into_iter().enumerate() {
        order.extend(next.drain(..).filter(|ask| asked.insert(ask.4)));
        let ask = *(order.get(at)).ok_or_else(another_form)?;
        let (bytes, tys) = answer.map_err(|why| stage_bug("a count shim", &why))?;
        let unit = wire::decode(&bytes, &tys).ok_or_else(another_form)?;
        next.extend(unit.shims());
        if let Some(stored) = checked.remove(&ask.4) {
            assert_same(&unit, &stored, || "a count shim".to_owned());
            continue;
        }
        // One that a checked shim asks for came from the store too.
        if made.contains_key(&ask.4) {
            continue;
        }
        crate::work::shim_emitted();
        if let Some(keys) = keys
            && let Some(key) = keys.shim_key(ask.4, ask.0)
            && let read = link.shim_reads(input, &ask)
            && let Some(unit) = to_store(facts, keys, ask.4, &unit, &read)
        {
            keys.store.put(key, &unit, &known(&ask));
        }
        made.insert(ask.4, unit);
    }
    if next.iter().any(|ask| !asked.contains(&ask.4)) || !checked.is_empty() {
        return Err(another_form());
    }
    Ok(made)
}

/// The unit stored under `key`, while what its emission read is unchanged.
fn stored(
    facts: &Facts,
    keys: &Keys<'_, '_>,
    key: Hash128,
    known: &[Ty],
) -> Option<(Emitted, StoredUnit)> {
    let stored = keys.store.get(key, known)?;
    if !keys.fresh(facts, &stored.reads) || !keys.store.unchanged(&stored.summaries) {
        return None;
    }
    Some((wire::decode(&stored.bytes, &stored.tys)?, stored))
}

/// The form in which `unit`, of the instance or shim keyed `own`, is stored
/// with what it `read`; `None` where it may not be.
fn to_store(
    facts: &Facts,
    keys: &Keys<'_, '_>,
    own: Hash128,
    unit: &Emitted,
    read: &Reads,
) -> Option<StoredUnit> {
    let summaries = read.summaries.as_ref()?.to_vec();
    let (bytes, tys) = wire::encode(unit)?;
    Some(StoredUnit {
        reads: keys.reads(facts, own, read.insts.clone())?,
        tys,
        bytes,
        summaries,
    })
}

/// Panics unless `unit`, emitted again, is what the store holds of it.
fn assert_same(unit: &Emitted, stored: &StoredUnit, path: impl Fn() -> String) {
    assert!(
        wire::encode(unit).is_some_and(|(b, t)| b == stored.bytes && t == stored.tys),
        "a stored unit of {} differs from its emission again",
        path()
    );
}

/// The error of instance `id`, which the emitter refused for `why`: the
/// language limit that one of its types breaks, at the code that asked for
/// the instance, else a bug.
///
/// Cost: one layout of each type of the body, on a failed link only.
fn refused(input: &Input<'_>, id: InstId, why: &str) -> NotImplemented {
    let error = (input.body)(id)
        .and_then(|b| broken_limit(input, b))
        .unwrap_or_else(|| stage_bug(&(input.path)(input.collected.table.item[id.idx()]), why));
    crate::locate_unit_error(input, id, error)
}

/// The limit that the first type of `b` with no layout breaks, or that the
/// captures of one of its closures break together
/// (`types.limit.value-size.error`).
fn broken_limit(input: &Input<'_>, b: &Body) -> Option<NotImplemented> {
    let (pool, env) = (input.pool, input.env);
    let held = crate::ported::referents(input, b);
    let recursive = hd_tir::own::RecursiveBindings::new(b);
    let captured = |ci: usize| {
        let fields: Vec<_> = hd_tir::own::closure_captures(b, ci, &recursive)
            .map(|(l, shared)| (b.local_ty[l.idx()], shared))
            .collect();
        hd_layout::env_mem(pool, env, &fields).err()
    };
    (b.ty.iter().chain(&b.local_ty).chain(&held))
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
