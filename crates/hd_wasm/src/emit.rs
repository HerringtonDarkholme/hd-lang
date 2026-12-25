//! One instance's TIR body to one Wasm function
//! (`crates/hd_wasm/DESIGN.md` §23).
//!
//! Emission uses virtual Wasm locals; wide bodies later move them to
//! shadow storage (wide.rs). An instruction's value is stored in
//! fresh locals of its layout as it is computed, a constant is pushed as an
//! immediate, and a TIR local owns the locals of its layout. Structured
//! control is Wasm's own: a `Match` is a block per arm around its decision
//! tree, whose `ToArm` branches out to its arm, and a `Loop` is a block
//! around a loop. Integer arithmetic follows §13.15 of
//! `crates/hd_mono/DESIGN.md`, including its panic checks.

use crate::Reads as _;
use hd_base::BuiltinOp;
use hd_base::SliceSort as _;
use hd_types::AdtId;
use std::collections::{BTreeMap, BTreeSet};

use crate::op::Op as Instruction;
use crate::op::Op as I;
use hd_base::{DefId, Hash128, HashMap, InstId, LocalId, StageResult};
use hd_mono::{ProgramEnv, Sub, Target, TargetKind, subst};
use hd_tir::ir::count::{At as CountAt, Info as CountInfo, Part as CountPart};
use hd_tir::ir::{
    Body, BodyKind, Callee, Coercion, IntrinsicOp, NONE, PrimOp, Ref, Storage, Tag, local_flags,
};
use hd_tir::own::Reason;
use hd_tir::own::boundary::Entry;
use hd_types::{InternPool, Ty, TyData, TyList};
use wasm_encoder::BlockType;

use crate::Input;
use crate::layout::{Enc, Is, IsOps as _, NumWidth, Pass, Test, num_width, vals};
use crate::module::{
    Edit, Func, GLUE, Global, HEAP, Import, Ins, Module, Part, Stored, Sym, Val, mem,
};
use crate::rt::Helper;

mod body_facts;
pub(crate) mod borrow;
pub(crate) use body_facts::{BodyFactCell, BodyGroups};
pub(crate) use indirect::prepare as prepare_indirect;
mod loan_facts;
pub(crate) use borrow::lent_receiver_reads;
pub(crate) use hd_tir::own::pointer::LoanSite;
pub(crate) use hd_tir::own::pointer::global_root;
mod closure;
mod const_value;
pub(crate) mod control;
mod count;
pub(crate) mod ctx;
pub(crate) mod payload;
pub(crate) use ctx::ctx_lookup;
pub(crate) use ctx::key_id;
mod drop_flags;
pub(crate) use ctx::slot_ctx;
pub(crate) mod dyn_value;
pub(crate) use dyn_value::slot_call;
mod excl;
pub(crate) use excl::collect_loans;
mod indirect;
mod int_switch;
pub(crate) use indirect::Params as IndirectParams;
mod loan;
mod match_value;
#[cfg(feature = "testing")]
pub use match_value::{emit_tag_table, tag_test_relation_for_testing};
mod ordering;
mod promote;
pub use promote::{Settle, Settled, settled};
pub(crate) mod refs;
mod row;
pub(crate) mod shape;
pub(crate) mod susp;
pub(crate) mod susp_spill;
mod switch;
mod text;
pub(crate) mod value;
mod vector;

/// Read a fact guaranteed by the named checked/collected producer.
/// Typed accessors keep the producer proof beside the lookup; sharing this
/// failure avoids a separate impossible branch at every consumer.
#[track_caller]
pub(crate) fn required<T>(value: Option<T>, producer: &str) -> T {
    match value {
        Some(value) => value,
        // ruled out: each typed accessor establishes its checker, collection
        // or ownership producer before requesting the mandatory fact.
        None => unreachable!("{producer}"),
    }
}

/// The function of instance `id`; the module assigns its final index.
pub fn instance(input: &Input<'_>, m: &mut Module, id: InstId) -> StageResult<Func> {
    let t = &input.collected.table;
    let item = t.item[id.idx()];
    let args = t.args[id.idx()];
    let sub = match t.sub[id.idx()] {
        Sub::Body(sub) => sub,
        Sub::Adapter => return adapter(input, m, id),
    };
    // Collection scanned every instance and refused one whose body it
    // could not find; the driver looks bodies up in the same order.
    let b = (input.body)(id).expect("collection scanned this instance's TIR");
    let own = Own {
        item,
        args,
        sub: t.sub[id.idx()],
        key: t.key[id.idx()],
        cold: None,
        // A promoted copy borrows what it takes by value (§23.40).
        lends: t.lent(id) | hd_mono::defaults::promoted_mask(&t.defaults[id.idx()]),
        indirect: indirect::params(m, id),
    };
    let Some(abi) = own.indirect.clone() else {
        return body_func(input, m, &own, sub, &input.collected.calls[id.idx()], b);
    };
    // The worker takes them, or gives its result, by address; the
    // instance's own symbol is the leaf-ABI wrapper (`indirect.rs`).
    let worker = body_func(input, m, &own, sub, &input.collected.calls[id.idx()], b)?;
    let leaves = param_locals(b)
        .into_iter()
        .map(|l| vals(input.pool, input.env, b.local_ty[l.idx()]))
        .collect::<StageResult<Vec<_>>>()?;
    let results = vals(
        input.pool,
        input.env,
        subst(
            input.pool,
            input.env,
            item,
            args,
            input.env.ret(item).unwrap_or(Ty::VOID),
        ),
    )?;
    let wrapper = indirect::wrapper(m, own.key, &worker, &abi, &leaves, results);
    m.define(Sym::Part(own.key, Part::Indirect), worker);
    Ok(wrapper)
}

/// What [`body_func`] emits: item `item`'s instance at `args`, its sub-body
/// `sub` and key. `cold` is the result
/// type of a plain function of a suspending item, which only makes the
/// item's cold call ([`call_func`]); it never suspends.
struct Own {
    item: DefId,
    args: TyList,
    sub: Sub,
    key: Hash128,
    cold: Option<Ty>,
    /// The parameters the instance receives lent (`InstanceTable::lent`):
    /// none for a body that only calls the item.
    lends: u64,
    /// What this body, an instance's worker, takes or gives by address
    /// (`indirect.rs`): none for every other body.
    indirect: Option<indirect::Params>,
}

/// Defines each count shim emission asked for (`Module::shim_key`), and
/// those that they ask for, until none is left: an instance of its lang
/// item at its type whose one parameter is lent, so the shim's own
/// statements are its only counts.
///
/// With the link's unit `keys`, a shim is a unit too: stored under its
/// key, which names its shape in every build
/// (`hd_layout::shims::Counts::shape`), and taken from the store while its
/// reads are unchanged, as an instance's unit is (#2423). The others are
/// asked of the `ported` stage at once. A shim's unit does not depend on
/// where it came from, and they merge in the order the module asks, so the
/// module's bytes do not either. Cost: each shim emitted or decoded once.
pub(crate) fn shims(
    input: &Input<'_>,
    m: &mut Module,
    keys: Option<&crate::units::Keys<'_, '_>>,
    ported: Option<&dyn crate::ported::Emitter>,
    recorded: Option<Recorded<'_>>,
) -> StageResult<()> {
    let mut made = shim_units(input, m, keys, ported, recorded)?;
    while let Some(request) = m.shim_queue.pop() {
        // ruled out: `shim_units` follows every request of every unit.
        let unit = required(made.remove(&request.4), "a requested count shim");
        let f = m.merge(
            unit,
            crate::static_data::DataRank::Toolchain,
            |m| shim(input, m, &request),
            // ruled out: a count shim coerces nothing.
            |_, _| Err(dyn_value::no_table()),
        )?;
        m.define(shim_sym(input, &request, f.params.len()), f);
    }
    Ok(())
}

/// The symbol of count shim `request`, whose function takes `width` values.
pub(crate) fn shim_sym(
    input: &Input<'_>,
    &(t, kind, portion, _, key): &crate::module::ShimRequest,
    width: usize,
) -> Sym {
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

/// A recorded link's request and the units of its instances, which its
/// shims follow (`testing` only).
pub(crate) type Recorded<'a> = (crate::ported::Link<'a>, Vec<Option<crate::ported::Unit>>);

pub(crate) type ShimUnit = crate::module::Emitted<hd_base::NotImplemented>;

/// The unit of each count shim that `m` waits for, and of each that those
/// ask for, by key: the stored ones, then the rest from one request.
pub(crate) fn shim_units(
    input: &Input<'_>,
    m: &Module,
    keys: Option<&crate::units::Keys<'_, '_>>,
    ported: Option<&dyn crate::ported::Emitter>,
    recorded: Option<Recorded<'_>>,
) -> StageResult<HashMap<Hash128, ShimUnit>> {
    let mut recorded = recorded;
    let facts = m.shared_facts();
    let mut made = HashMap::default();
    let mut missing = Vec::new();
    let mut seen = hd_base::HashSet::default();
    let mut queue = m.shim_queue.clone();
    while let Some(ask) = queue.pop() {
        if !seen.insert(ask.4) {
            continue;
        }
        match keys.and_then(|keys| stored_shim(input, &facts, keys, &ask)) {
            Some(unit) => {
                queue.extend(unit.shims());
                made.insert(ask.4, unit);
            }
            None => missing.push(ask),
        }
    }
    let answer = match ported.filter(|_| recorded.is_none() && !missing.is_empty()) {
        None => None,
        Some(ported) => {
            let link = crate::ported::Link::of_shims(input, m, missing.clone());
            Some((ported.emit(&link)?, link))
        }
    };
    // Each shim's unit in the order the stage answers: the ones asked for,
    // then those each one asks for in turn.
    let mut asked = hd_base::HashSet::default();
    let mut order = Vec::new();
    let mut next = missing.clone();
    let mut at = 0;
    loop {
        order.extend(next.into_iter().filter(|ask| asked.insert(ask.4)));
        let Some(ask) = order.get(at) else { break };
        crate::work::shim_emitted();
        let emit = || Module::emit_unit(&facts, None, false, |u| shim(input, u, ask));
        let (unit, summaries, reads) = match &answer {
            None => {
                let (unit, summaries) = crate::recorded(input, emit);
                let reads = unit.take_reads();
                (unit, summaries, reads)
            }
            Some((units, link)) => {
                let unit = (units.get(at).and_then(Option::as_ref))
                    .and_then(|(bytes, tys)| crate::module::wire::decode(bytes, tys))
                    .ok_or_else(|| {
                        hd_base::NotImplemented::bug(
                            hd_base::Stage::Emit,
                            "the ported `emit` stage made no unit of a count shim",
                        )
                    })?;
                let read = link.shim_reads(input, ask);
                (unit, read.summaries, read.insts)
            }
        };
        if let Some((_, answers)) = &mut recorded {
            answers.push(crate::module::wire::encode(&unit));
        }
        if let Some(keys) = keys
            && let Some(key) = keys.shim_key(ask.4, ask.0)
            && let Some(summaries) = summaries
            && let Some((bytes, tys)) = crate::module::wire::encode(&unit)
            && let Some(reads) = keys.reads(&facts, ask.4, reads)
        {
            let unit = crate::StoredUnit {
                reads,
                tys,
                bytes,
                summaries: summaries.to_vec(),
            };
            let known = hd_types::wire::with_parts(input.pool, ask.0);
            keys.store.put(key, &unit, &known);
        }
        next = unit.shims().collect();
        made.insert(ask.4, unit);
        at += 1;
    }
    if let (Some(ported), Some((mut link, answers))) = (ported, recorded) {
        link.ask_shims(input, m, missing);
        ported.record(&link, &answers);
    }
    Ok(made)
}

/// Shim `request`'s stored unit, while its reads are unchanged.
fn stored_shim(
    input: &Input<'_>,
    facts: &std::sync::Arc<crate::module::Facts>,
    keys: &crate::units::Keys<'_, '_>,
    request: &crate::module::ShimRequest,
) -> Option<ShimUnit> {
    let key = keys.shim_key(request.4, request.0)?;
    // The key holds the shim's type, so its unit names that type and its
    // parts by position: a nest's shims write a row per part, not their
    // whole types (#3342).
    let known = hd_types::wire::with_parts(input.pool, request.0);
    let stored = keys.store.get(key, &known)?;
    if !keys.fresh(facts, &stored.reads) || !keys.store.unchanged(&stored.summaries) {
        return None;
    }
    let unit = crate::module::wire::decode(&stored.bytes, &stored.tys)?;
    if keys.store.verify() {
        let emit = || Module::emit_unit(facts, None, false, |u| shim(input, u, request));
        let again = crate::module::wire::encode(&emit());
        assert!(
            again.is_some_and(|(bytes, tys)| bytes == stored.bytes && tys == stored.tys),
            "a stored count shim differs from its emission again"
        );
    }
    Some(unit)
}

/// The function of count shim `request`, emitted on `m`.
pub(crate) fn shim(
    input: &Input<'_>,
    m: &mut Module,
    &(t, kind, portion, by_value, key): &crate::module::ShimRequest,
) -> StageResult<Func> {
    let (_, _, Some(b)) = (input.shim)(t, kind, portion, by_value)? else {
        return Err(hd_base::NotImplemented::bug(
            hd_base::Stage::Emit,
            "a count shim asked for a type that counts one address or none",
        ));
    };
    let own = Own {
        item: b.item,
        args: input.pool.list(&[t]),
        sub: Sub::Body(0),
        key,
        cold: None,
        lends: 1,
        indirect: None,
    };
    // A shim calls only collected instances: its type's `Drop` hooks.
    let table = &input.collected.table;
    let calls: HashMap<u32, Target> = (0..b.len())
        .filter(|&i| b.tags[i] == Tag::Call)
        .filter_map(|i| {
            let Some(hd_tir::ir::Callee::Item { def, targs }) = b.callee(i) else {
                return None;
            };
            let id = table.get(def, Sub::Body(0), targs)?;
            let call = hd_mono::CallTarget {
                key: table.key[id.idx()],
                item: def,
                args: targs,
                ret: Ty::VOID,
                kind: hd_mono::TargetKind::Instance,
                lends: table.lent(id),
            };
            Some((u32::try_from(i).ok()?, Target::Call(call)))
        })
        .collect();
    body_func(input, m, &own, 0, &calls, &b)
}

/// The ownership boundary of body `b` of `item`, which no link pass
/// settled: a generated body's.
fn boundary_of(
    input: &Input<'_>,
    b: &Body,
    targets: &HashMap<u32, Target>,
    item: DefId,
    cold: bool,
    lends: u64,
) -> std::sync::Arc<hd_tir::own::boundary::Boundary> {
    let inputs = promote::boundary_inputs(input, b, targets, item, cold, lends);
    let topo = hd_tir::ir::Topology::new(b);
    let work = &mut crate::work::loan_queries;
    let mut boundary = hd_tir::own::boundary::plan(b, &topo, input.own_cx, &inputs, work);
    promote::short_loans(input, b, &topo, &mut boundary);
    std::sync::Arc::new(boundary)
}

/// The function of body `b`'s sub-body `sub`, the instance `own`, whose
/// call targets are `targets`.
fn body_func<'i>(
    input: &'i Input<'_>,
    m: &mut Module,
    own: &Own,
    sub: u16,
    targets: &'i HashMap<u32, Target>,
    b: &'i Body,
) -> StageResult<Func> {
    let (item, args) = (own.item, own.args);
    let inst = m.inst(own.key);
    // Each collected instance emits once. Consume its cell reference so
    // the shared body facts end after the last sibling emitter, rather
    // than retaining every body's analysis until the module links.
    let body_cell = inst
        .and_then(|id| {
            m.body_fact
                .take_if(|(key, _)| *key == id)
                .map(|(_, cell)| cell)
        })
        .unwrap_or_default();
    let settled = inst.and_then(|id| (input.boundary)(id));
    let boundary = settled.map_or_else(
        || boundary_of(input, b, targets, item, own.cold.is_some(), own.lends),
        |s| s.boundary(input, b),
    );
    // Sibling sub-bodies share these facts, made by the first that asks.
    let (facts, reads) = body_cell.get_or_init(|| {
        crate::recorded(input, || {
            body_facts::BodyFacts::new(
                b,
                input.own_cx,
                m.track_origins,
                input.runtime.checked.is_some(),
                &boundary,
                |def| input.env.intrinsic(def).as_deref() == Some("threads_reachable"),
            )
        })
    });
    crate::absorb(input, reads);

    // A suspending body is a state machine over a frame (`susp.rs`), but
    // a root that only the entry calls and that never suspends runs as a
    // plain function: it ends on its first poll.
    let plan = susp::plan(b, b.sub_root[sub as usize], &|i| {
        susp::waits(input, targets, b, i)
    });
    let closure = (sub != 0).then(|| {
        closure::closure_of(
            input,
            b,
            // ruled out: verified non-root sub-bodies have a defining closure.
            facts.closures[sub as usize].expect("a sub-body's closure"),
        )
    });
    let suspending = match closure {
        None => {
            own.cold.is_none()
                && input.env.suspends(item)
                && !(input.entry.root(item)
                    && input.entry.held(item).is_none()
                    && plan.0.is_empty())
        }
        Some((_, suspends, _)) => suspends,
    };
    ledger!(if suspending => "body/suspending");
    ledger!("susp/states" += if suspending { plan.0.len() } else { 0 });
    // Where each local lives: the final rows (`promote::settled`).
    let rows = &facts.storage[usize::from(sub)];
    let kind = |k| rows.iter().filter(move |r| r.1 == k).map(|r| r.0.idx());
    let slots: Vec<usize> = kind(Storage::Slot).collect();
    // A body with a suspension point, a root or a closure, keeps its slots
    // in its frame object (#1707, #3136).
    let framed_slots = suspending && !plan.0.is_empty();
    let cells = rows
        .iter()
        .map(|&(l, _)| {
            crate::work::use_facts(1);
            (l.idx(), facts.cell_stores[l.idx()])
        })
        .collect();
    let mut em = Em::new(input, m, b, item, targets, cells, (sub, boundary, facts));
    em.ordering_queries = em.ordering_queries(&facts.calls[sub as usize]);
    em.inst = inst.unwrap_or(InstId::from_raw(u32::MAX));
    em.static_cells = kind(Storage::Static).collect();
    // Each promoted argument reads as its referent (`own::boundary`).
    em.retyped
        .extend(em.boundary.subs[usize::from(sub)].promoted.iter().copied());
    em.plan_slots(&slots, framed_slots)?;
    em.origin_root = b.anchor(b.sub_root[sub as usize]);
    if own.cold.is_none() {
        em.find_borrows();
    }
    let mut params = Vec::new();
    // A suspending body takes its frame first (`susp::FRAME`).
    if suspending {
        params.push(em.m.ptr());
    }
    // A closure's code takes its environment first, then its own
    // parameters and one context (`closure.rs`, `ctx.rs`).
    let (plocals, ret, keys, closure) = if let Some((ci, _, result)) = closure {
        params.push(em.m.ptr());
        (sub_param_locals(b, sub), result, Vec::new(), Some(ci))
    } else {
        (
            param_locals(b),
            own.cold.unwrap_or_else(|| {
                // The declared result at the instance's arguments: a
                // signature's, which no body column holds.
                subst(
                    input.pool,
                    input.env,
                    item,
                    args,
                    input.env.ret(item).unwrap_or(Ty::VOID),
                )
            }),
            hd_mono::declared_row_keys(input.pool, input.env, item, args),
            None,
        )
    };
    em.parameter_positions = plocals
        .iter()
        .enumerate()
        .map(|(k, &local)| (local.idx(), k))
        .collect();
    // Plain functions use `layout::Pass` (§23.25). Cold and fresh
    // suspending entries use the selected cold argument convention.
    for (k, &l) in plocals.iter().enumerate() {
        if let Some(Some(mem)) = own.indirect.as_ref().map(|abi| abi.params[k].clone()) {
            let at = hd_tir::ir::u32_of(params.len());
            em.mem_locals
                .insert(l.idx(), (at, 0, std::rc::Rc::new(mem)));
            params.push(em.m.ptr());
            continue;
        }
        let ty = b.local_ty[l.idx()];
        let vs = em.vals(ty)?;
        let at = u32::try_from(params.len()).expect("params");
        em.locals.insert(
            l.idx(),
            (at..at + u32::try_from(vs.len()).expect("params")).collect(),
        );
        params.extend(vs);
    }
    for key in keys {
        let at = u32::try_from(params.len()).expect("params");
        em.providers.push((key, [at, at + 1]));
        params.extend([em.m.ptr(); 2]);
    }
    // A function with row parameters takes their keys' context last, and
    // a closure's code its caller's (`ctx.rs`).
    let ctx = (closure.is_some() || hd_mono::has_row_params(input.env, item)).then(|| {
        let at = u32::try_from(params.len()).expect("params");
        params.push(em.m.ptr());
        at
    });
    // A closure's own row: each key's provider from the context, once the
    // body has its locals. A row that lists the open row keeps the
    // context for the keys it does not name.
    let mut row = Vec::new();
    if let Some(ci) = closure {
        let (ks, open) = em.fn_row(b.ty[ci]);
        row = ks;
        if open {
            em.open_ctx = ctx;
        }
    } else {
        em.open_ctx = ctx;
    }
    em.open_base = em.providers.len();
    // A worker that writes its result takes the block's address last and
    // returns nothing (`indirect.rs`).
    if let Some(mem) = own.indirect.as_ref().and_then(|abi| abi.ret.clone()) {
        em.sret = Some((hd_tir::ir::u32_of(params.len()), mem));
        params.push(em.m.ptr());
    }
    let results = if em.sret.is_some() {
        Vec::new()
    } else {
        em.vals(ret)?
    };
    em.results.clone_from(&results);
    let mut fres = results.clone();
    if suspending {
        fres.push(em.m.ptr());
    }
    em.frame_index.clear();
    em.frame_of.clear();
    em.f = em.m.func(
        format!("{}#{}", (input.path)(item), sub),
        params.clone(),
        fres,
    );
    // A local over 16 values kept in memory takes a slot of the frame
    // block (`indirect.rs`); a suspending body keeps its locals unpacked.
    if !suspending && own.cold.is_none() {
        em.frame_locals()?;
    }
    em.borrow_init_flags()?;
    em.f.reason = Some(Reason::Conservative("entry"));
    em.f.names_counts = em.names_counts();
    if em.m.track_origins {
        em.f.origins = Some(Vec::new());
        em.f.set_origin_source_len(b.anchor_len());
        em.f.origin_item = Some((input.path)(b.item));
        em.f.origin_root = Some(b.anchor(b.sub_root[sub as usize]));
        em.f.origin_at = em.f.origin_root;
        em.f.local_names = Some(BTreeMap::new());
        em.f.statics = Some(BTreeSet::new());
        em.f.origin_args = input
            .pool
            .list_items(args)
            .iter()
            .map(|t| hd_mono::printed_type_name(input.pool, input.env, *t))
            .collect();
        // The parameters that are no TIR local, by their role.
        let mut at = 0;
        if suspending {
            em.f.name_local(susp::FRAME, "frame");
            at += 1;
        }
        if closure.is_some() {
            em.f.name_local(at, "env");
        }
        for (n, (_, [data, vtable])) in em.providers.clone().into_iter().enumerate() {
            em.f.name_local(data, format!("provider{n}"));
            em.f.name_local(vtable, format!("provider{n}.vtable"));
        }
        if let Some(c) = ctx {
            em.f.name_local(c, "ctx");
        }
    }
    em.init_slot_headers(&slots);
    let key = own.key;
    let once = match (sub, own.sub, b.kind) {
        (0, Sub::Body(_), BodyKind::Fact) => Some(Some(b.label.as_ref())),
        (0, Sub::Body(_), BodyKind::Handle) => Some(None),
        _ => None,
    }
    .map(|fact| OnceCell {
        key,
        results: results.clone(),
        fact,
    });
    em.key = key;
    let reentry = (sub == 0 && input.coinductive_flags.contains(&key)).then(|| Reentry::new(key));
    if let Some(guard) = &reentry {
        guard.enter(&mut em, &input.path, item);
    }
    if let Some(cell) = &once {
        if em.m.track_origins {
            let name = format!("{}#once", (input.path)(item));
            em.m.edit(Edit::StorageName(key, name, true));
        }
        cell.enter(&mut em, ret)?;
    }
    em.bangs = plan.2;
    if suspending {
        let [pc, cancelled, spill_base] = em.f.locals([Val::I32, Val::I32, em.m.ptr()]);
        // A frame holds a count of each provider's data, and of the
        // context, which holds the closure's own.
        let provs = em.providers.iter().map(|p| p.1[0]).chain(ctx).collect();
        // A frame its slots made, still this invocation's (#1707).
        let own = (em.susp_slots != 0).then(|| em.f.local(Val::I32));
        em.susp = Some(susp::Susp {
            key,
            pc,
            states: plan.0,
            ranges: plan.1,
            cancel_to: None,
            cancelled,
            spill_base,
            provs,
            alls: HashMap::default(),
            own,
            park: None,
        });
        em.open_park();
    }
    // A function that holds a counted reference ends at one exit, which
    // releases what it owns (`count.rs`): a return stores its value in
    // `ret` and branches there.
    // A suspending closure's body runs only over the frame its code
    // built, which holds the captures (`susp::finish`).
    if let Some(ci) = closure {
        if suspending {
            em.f.get(susp::FRAME);
            em.f.addr(Instruction::I32Eqz);
            em.f.op(Instruction::If(BlockType::Empty));
        }
        em.load_captures(ci, u32::from(suspending))?;
        if suspending {
            em.f.op(Instruction::End);
        }
    }
    // Once-cells also need the common exit when their result is uncounted:
    // every return must publish the cached value and end fact evaluation.
    // A frame can own referenced objects even when all parameter values
    // count nothing (for example Option[&i32]). It still needs its normal
    // counting exit so completion releases those saved owners.
    let frame_counts = suspending
        && plocals.iter().any(|&local| {
            crate::layout::holds_local_ref(em.pool(), em.env(), b.local_ty[local.idx()])
        });
    em.counting = em.counts_anything() || frame_counts || once.is_some() || reentry.is_some();
    let mut held: Vec<(usize, Vec<u32>)> = em.locals.iter().map(|(k, v)| (*k, v.clone())).collect();
    held.sort_stable();
    if em.counting {
        em.ret = results.iter().map(|v| em.f.local(*v)).collect();
    }
    // A resumed body reloads its locals, which hold their counts, from the
    // frame; only a fresh start takes its parameters' counts.
    if suspending {
        em.f.get(susp::FRAME);
        em.f.addr_nonzero();
        em.f.op(Instruction::If(BlockType::Empty));
        em.f.push(crate::module::Ins::LoadAll);
        em.f.get(susp::FRAME);
        em.f.op(Instruction::I32Load(mem(HEAP, crate::task::F_STATE, 2)));
        em.f.set(em.susp.as_ref().map_or(0, |s| s.pc));
        em.f.op(Instruction::Else);
    }
    // The TIR boundary pass decided each parameter's entry and which
    // captures and reads lend here (`own::boundary`).
    let rows = &em.boundary.subs[usize::from(sub)];
    // A body that runs once took its environment's counts.
    let takes = b.sub_flags[usize::from(sub)] & hd_tir::ir::sub_flags::ONCE != 0;
    let lent_here: hd_base::HashSet<_> = rows.borrowed.iter().copied().collect();
    let entries: HashMap<usize, Entry> = rows.entry.iter().copied().collect();
    if em.counting {
        for (l, ls) in &held {
            // A parameter still holds its value until it moves into its
            // cell below.
            if em.parameter_positions.contains_key(l) {
                let t = b.local_ty[*l];
                match entries.get(l) {
                    Some(Entry::Lent) => {
                        em.borrowed.insert(*l);
                    }
                    Some(&Entry::Retain(reason)) => {
                        em.because(reason, |em| em.count_locals(ls, t, true))?;
                    }
                    // The native owner arrived with this argument. Only the
                    // reference-count portion of the common ABI was lent, so
                    // acquire exactly that portion for the body.
                    Some(&Entry::Transfer(reason)) => {
                        let (borrowed, _) = hd_layout::shims::input_portions(em.env(), t);
                        if let Some(portion) = borrowed {
                            em.because(reason, |em| {
                                em.count_portion(count::Lies::Locals(ls), t, true, portion)
                            })?;
                        }
                    }
                    None => {}
                }
            } else if em.borrowed.contains(l) || lent_here.contains(l) {
                em.borrowed.insert(*l);
            } else if !takes {
                let copy = em.stated_count(Tag::Retain, CountAt::Entry, CountPart::Captures);
                // ruled out: own::capture_entry states the shared/counted
                // captures' entry retain. Read its actual reason below.
                assert!(copy.is_some() || !(em.is_cell(*l) || em.cx().tracked(b.local_ty[*l])));
                if let Some(reason) = copy {
                    em.because(reason, |em| em.count_local(*l, ls, true))?;
                }
            }
        }
        // A parameter passed by address has no leaves to hold, but is lent
        // as its entry says all the same: its drops stand under
        // `ParamOwned`, false for it (#2399).
        for (&l, entry) in &entries {
            if matches!(entry, Entry::Lent)
                && em.parameter_positions.contains_key(&l)
                && em.mem_locals.contains_key(&l)
            {
                em.borrowed.insert(l);
            }
        }
    }
    // A parameter a closure shares, or a reference refers to, moves into
    // the cell or frame slot its `Box` at the root names, which takes over
    // its count: here, so a suspending body's cold constructor finds it.
    let root = b.sub_root[usize::from(sub)] as usize;
    for &x in b.record(b.data[root][0]) {
        let [l, w] = b.data[x as usize];
        if b.tags[x as usize] == Tag::Box
            && b.local_flags[l as usize] & hd_tir::ir::local_flags::PARAM != 0
            && Storage::from_word(w).is_some()
        {
            let ls = em.locals[&(l as usize)].clone();
            em.param_cell(hd_base::LocalId::from_raw(l), &ls)?;
        }
    }
    if sub == 0 && b.kind == BodyKind::Init {
        em.slot_constants(own.key)?;
    }
    if suspending {
        em.f.op(Instruction::End);
        // A frame owns its reference parameters
        // (docs/compiler/ownership.md#the-mechanism-in-detail-formerly-e2): a
        // local reference counts nothing, so the cold constructor takes a
        // page-table count of each one's object into a temporary that the
        // frame's exit or release glue releases (`susp::finish`). A tuple
        // or struct parameter holds its thin local references by value,
        // and the frame counts each one's object the same way.
        if em.counting {
            for &l in &plocals {
                let t = b.local_ty[l.idx()];
                if em
                    .stated_count(Tag::Retain, CountAt::Cold, CountPart::Referent(l.raw()))
                    .is_none()
                {
                    continue;
                }
                let plan = crate::frame_referents::for_type(em.pool(), em.env(), t);
                if !plan.refs.is_empty() {
                    em.frame_refs.push(FrameRefs::new(l, plan, &mut em.f));
                }
            }
        }
    }
    if let Some(c) = ctx {
        for k in row {
            let id = ctx::key_id(input, k);
            let ls = ctx::ctx_lookup(&mut em.f, c, id);
            em.providers.push((k, ls));
        }
        em.open_base = em.providers.len();
    }
    let chains = if em.counting {
        em.open(Ctl::Exit);
        em.open_exit_tree()
    } else {
        0..0
    };
    em.prepare_own_loans()?;
    em.prepare_short_loans(em.boundary.subs[usize::from(sub)].short.clone());
    let root = b.sub_root[sub as usize];
    em.place_result(em.live_tail(root))?;
    if !suspending {
        em.keep = em.kept_results();
    }
    // After every plan that names a read copied into memory.
    em.forward = em.forwarded();
    em.block_into(root, None)?;
    let tail = em.live_tail(root);
    if let Some((base, mem)) = em.sret.clone()
        && tail != NONE
        && !em.diverges(tail)
    {
        em.store_result(tail, base, &mem, None)?;
    }
    if !results.is_empty() {
        if tail == NONE || em.diverges(tail) {
            em.f.op(Instruction::Unreachable);
        } else if em.counting {
            em.f.reason = Some(Reason::Conservative("return"));
            // The root consumes its tail: the result leaves with its count.
            let moved = em.take_from(tail, root);
            em.push(tail)?;
            for l in em.ret.clone().iter().rev() {
                em.f.set(*l);
            }
            if moved {
                em.settle_value(tail);
            }
        } else {
            em.push(tail)?;
        }
    }
    if em.counting {
        em.close_exit_tree(chains)?;
        em.close();
        em.release_all();
        for l in em.ret.clone() {
            em.f.get(l);
        }
    }
    if let Some(cell) = &once {
        cell.leave(&mut em, ret)?;
    }
    if let Some(guard) = &reentry {
        guard.leave(&mut em.f);
    }
    if em.f.local_names.is_some() {
        em.name_locals();
    }
    if let Some(s) = em.susp.as_ref() {
        em.exit_frame(s.cancelled, s.own);
        em.close_park();
    }
    let Some(suspension) = em.susp.take() else {
        // A frame area a call reads by address, which the IR does not see:
        // a closure's image or a drive's buffer in the frame of slots, or
        // a local kept in memory. No call leaves it (`crate::tail`).
        if em.closure_spill.is_some()
            || em.frame_envs
            || em.drive_buffer.is_some()
            || em.stack_frame.is_some()
        {
            for ins in &mut em.f.body {
                if let Ins::Call(_, site) | Ins::CallIndirect(_, site) = ins {
                    site.tail = false;
                }
            }
        }
        if let Some((base, size)) = em.frame.filter(|f| f.0 != NONE) {
            crate::wide::locals_frame(&mut em.f, base, size);
        }
        if let Some((base, size)) = em.stack_frame {
            crate::wide::locals_frame(&mut em.f, base, size);
        }
        payload::specialize(&mut em.f, &mut || {});
        return Ok(em.f);
    };
    let held = if sub == 0 {
        input.entry.held(item)
    } else {
        None
    };
    susp::finish(em, suspension, key, &plocals, &params, ret, closure, held)
}

/// The evaluating flag of a flag method on a call cycle
/// (`annot.bound.recursive.flag`): a call that finds it set is a call made
/// while the same instance evaluates, and answers `true` at once; any
/// other sets it for the body's run. This is co-SLD resolution's rule
/// (Simon, Gupta et al., ICLP 2006), a call that meets its own ancestor
/// succeeds, which for a body that only joins the cycle's results with
/// `&&` and `||` is their greatest fixpoint. Cost: a global read and two
/// writes per call of such a method, none for any other.
struct Reentry {
    /// The storage cell of the flag's one `i32` global.
    cell: Hash128,
}

impl Reentry {
    fn new(key: Hash128) -> Self {
        let mut h = hd_base::StableHasher::new("coinductive-flag");
        h.hash(key);
        Self { cell: h.finish() }
    }

    fn flag(&self) -> Global {
        Global::Storage(self.cell, 0, Val::I32)
    }

    fn enter(&self, em: &mut Em<'_, '_, '_>, path: &dyn Fn(DefId) -> String, item: DefId) {
        let cell = self.cell;
        if em.input.runtime.checked.is_some() {
            // Teardown zeros the flag between test cases, as a once-cell's.
            em.m.edit(Edit::Stored(
                cell,
                Stored {
                    vals: vec![Val::I32],
                    counted: crate::rt::Counted::None,
                    slot: None,
                },
            ));
        }
        if em.m.track_origins {
            em.m.edit(Edit::StorageName(
                cell,
                format!("{}#evaluating", path(item)),
                true,
            ));
        }
        em.f.global_get(self.flag());
        em.f.op(I::If(BlockType::Empty));
        em.f.i32(1);
        em.f.op(I::Return);
        em.f.op(I::End);
        em.f.i32(1);
        em.f.global_set(self.flag());
    }

    /// At the common exit, the result on the stack: the run is over.
    fn leave(&self, f: &mut Func) {
        f.i32(0);
        f.global_set(self.flag());
    }
}

/// A facts or structure-handle body owns one cached result per instance.
/// Its flag follows the result globals: 0 empty, 2 evaluating, 1 ready.
pub struct OnceCell<'b> {
    pub key: Hash128,
    pub results: Vec<Val>,
    pub fact: Option<&'b str>,
}

impl OnceCell<'_> {
    fn global(&self, k: usize) -> Global {
        Global::Storage(
            self.key,
            u32::try_from(k).expect("once-cell values"),
            self.results.get(k).copied().unwrap_or(Val::I32),
        )
    }

    /// Opens the cached path and loads its result, before its retain.
    pub fn load_cached(&self, f: &mut Func) -> Vec<u32> {
        f.global_get(self.global(self.results.len()));
        f.i32(1);
        f.op(I::I32Eq);
        f.op(I::If(BlockType::Empty));
        let held: Vec<u32> = self.results.iter().map(|v| f.local(*v)).collect();
        for (k, l) in held.iter().enumerate() {
            f.global_get(self.global(k));
            f.set(*l);
        }
        held
    }

    pub fn return_cached(f: &mut Func, held: &[u32]) {
        for l in held {
            f.get(*l);
        }
        f.op(I::Return);
        f.op(I::End);
    }

    /// Publishes the values after the global has taken its own count.
    pub fn publish(&self, f: &mut Func, held: &[u32]) {
        for (k, l) in held.iter().enumerate() {
            f.get(*l);
            f.global_set(self.global(k));
        }
        f.i32(1);
        f.global_set(self.global(self.results.len()));
    }

    fn fact_import() -> Sym {
        Sym::Import(Import::new("hd:rt", "fact", &[Val::I32], &[]))
    }

    fn enter(&self, em: &mut Em<'_, '_, '_>, ret: Ty) -> StageResult<()> {
        if em.input.runtime.checked.is_some() {
            // Teardown releases the cached count and zeros the whole cell,
            // including an uncounted result and the flag, between test cases.
            let mut vals = self.results.clone();
            vals.push(Val::I32);
            let counted = crate::rt::counted_of(em.input, em.m, ret)?;
            em.m.edit(Edit::Stored(
                self.key,
                Stored {
                    vals,
                    counted,
                    slot: None,
                },
            ));
        }
        let held = self.load_cached(&mut em.f);
        // The global keeps its count; every caller receives a fresh one.
        if let Some(reason) = em.stated_count(Tag::Retain, CountAt::CacheRead, CountPart::Result) {
            em.because(reason, |em| em.retain_locals(&held, ret))?;
        }
        Self::return_cached(&mut em.f, &held);
        let flag = self.global(self.results.len());
        if let Some(label) = self.fact {
            let at = em.m.static_bytes(label.as_bytes(), 1);
            em.f.static_addr(at);
            em.f.addr_len(label.len());
            em.f.helper(Helper::ToBuf);
            em.f.call(Self::fact_import());
            em.f.global_get(flag);
            em.trap_if("reentrant-evaluation: the fact reads itself");
            em.f.i32(2);
            em.f.global_set(flag);
            em.forbid_by(1);
        }
        Ok(())
    }

    fn leave(&self, em: &mut Em<'_, '_, '_>, ret: Ty) -> StageResult<()> {
        let held: Vec<u32> = self.results.iter().map(|v| em.f.local(*v)).collect();
        for l in held.iter().rev() {
            em.f.set(*l);
        }
        // The result already owns its caller's count; the global takes a
        // copy.
        let kept = match em.stated_count(Tag::Retain, CountAt::CacheWrite, CountPart::Result) {
            Some(reason) => em.because(reason, |em| em.copy_locals(&held, ret))?,
            None => held.clone(),
        };
        self.publish(&mut em.f, &kept);
        if self.fact.is_some() {
            em.f.i32(-1);
            em.f.call(Self::fact_import());
            em.forbid_by(-1);
        }
        for l in &held {
            em.f.get(*l);
        }
        Ok(())
    }
}

/// The parameter locals of closure body `sub`, in order.
fn sub_param_locals(b: &Body, sub: u16) -> Vec<hd_base::LocalId> {
    b.sub_param_locals(sub as usize)
        .iter()
        .map(|&l| hd_base::LocalId::from_raw(l))
        .collect()
}

/// The code of a function reference (`Sub::Adapter`), a closure's code
/// whose environment it never reads: `(environment, parameters,
/// providers) -> results`, one call of its target. A target the emitter
/// lowers at each call, an intrinsic, a built-in family's method or a
/// trait method at a trait-value `Self`, is called from a function of one
/// `Call` whose operands are the parameters ([`call_func`]), so the
/// reference lowers as a direct call at the same types does
/// (`crates/hd_mono/DESIGN.md` §13.11).
fn adapter(input: &Input<'_>, m: &mut Module, id: InstId) -> StageResult<Func> {
    let item = input.collected.table.item[id.idx()];
    // Collection resolves every adapter's one target (`scan_adapter`).
    let target = &input.collected.calls[id.idx()][&0];
    let Some(ct) = forwards(input, target) else {
        let (sym, ret) = call_func(input, m, id, target.clone())?;
        let args = input.collected.table.args[id.idx()];
        return forward(input, m, item, (item, args), ret, sym, (0, false));
    };
    let borrowed_result = input.env.return_loan_parameter(ct.item, ct.args).is_some();
    forward(
        input,
        m,
        item,
        (ct.item, ct.args),
        ct.ret,
        Sym::Inst(ct.key),
        (ct.lends, borrowed_result),
    )
}

/// The function of adapter `id`'s call body, one call of its item through
/// `target` whose operands are its parameters, which collection built
/// and the ownership passes ran over (`hd_mono::adapter_call_body`):
/// `(parameters, providers) -> results`, as a plain instance of the item
/// takes them. It is defined under a key derived from the adapter's;
/// with its result type.
fn call_func(
    input: &Input<'_>,
    m: &mut Module,
    id: InstId,
    target: Target,
) -> StageResult<(Sym, Ty)> {
    let t = &input.collected.table;
    let (item, args) = (t.item[id.idx()], t.args[id.idx()]);
    // Collection built this body, one `Call` of `target`.
    let b = (input.body)(id).expect("collection built the adapter's call body");
    let call = CallBody::of(input, id, b);
    let calls = HashMap::from_iter([(call.at, target)]);
    let own = Own {
        item,
        args,
        sub: Sub::Body(0),
        key: call.key,
        cold: call.cold,
        lends: 0,
        indirect: None,
    };
    let f = body_func(input, m, &own, 0, &calls, b)?;
    let sym = Sym::Inst(own.key);
    m.define(sym.clone(), f);
    Ok((sym, call.ret))
}

/// The call body of an adapter ([`call_func`]).
pub(crate) struct CallBody {
    /// Its key.
    pub key: Hash128,
    /// Its one `Call`.
    pub at: u32,
    /// The item's result, and the suspension the function gives instead
    /// for a suspending item: the item's call is its cold constructor,
    /// whose frame the function returns (`fn.ref.suspending`).
    pub ret: Ty,
    pub cold: Option<Ty>,
}

impl CallBody {
    /// Adapter `id`'s, whose body is `b`.
    pub(crate) fn of(input: &Input<'_>, id: InstId, b: &Body) -> Self {
        let t = &input.collected.table;
        let (item, args) = (t.item[id.idx()], t.args[id.idx()]);
        let (pool, env) = (input.pool, input.env);
        let ret = subst(pool, env, item, args, env.ret(item).unwrap_or(Ty::VOID));
        let cold = env.suspends(item).then(|| {
            pool.intern_ty(&TyData::Adt(
                AdtId::Declared(env.suspend_def()),
                pool.list(&[ret]),
            ))
        });
        // cost: the same first-match scan, retaining instruction ids.
        let at = (0u32..=u32::MAX)
            .zip(&b.tags)
            .find_map(|(i, &t)| (t == Tag::Call).then_some(i))
            // ruled out: collection built this body with one `Call`.
            .expect("one call");
        let mut k = hd_base::StableHasher::new("linear-adapter-call");
        k.hash(t.key[id.idx()]);
        Self {
            key: k.finish(),
            at,
            ret,
            cold,
        }
    }

    /// Its ownership boundary, whose one call reaches `target`.
    pub(crate) fn boundary(
        &self,
        input: &Input<'_>,
        id: InstId,
        b: &Body,
        target: Target,
    ) -> std::sync::Arc<hd_tir::own::boundary::Boundary> {
        let calls = HashMap::from_iter([(self.at, target)]);
        let item = input.collected.table.item[id.idx()];
        boundary_of(input, b, &calls, item, self.cold.is_some(), 0)
    }
}

/// The call an adapter of `target` forwards to itself; `None` when it needs
/// a call body ([`adapter`]).
pub(crate) fn forwards<'t>(
    input: &Input<'_>,
    target: &'t Target,
) -> Option<&'t hd_mono::CallTarget> {
    match target {
        Target::Call(ct)
            if ct.kind == TargetKind::Instance && !input.env.transfer_adapter(ct.item, ct.args) =>
        {
            Some(ct)
        }
        _ => None,
    }
}

/// The closure code of a reference to `item` that forwards its
/// parameters and its row's providers, read from the caller's context,
/// to one call of `sym`, a function of `callee` at its arguments, of
/// result type `ret`. The value's caller passes each parameter as the
/// function type says; `sym` borrows those in `lends` (the call's
/// `CallTarget::lends`), which the adapter releases after the call.
fn forward(
    input: &Input<'_>,
    m: &mut Module,
    item: DefId,
    (callee, cargs): (DefId, TyList),
    ret: Ty,
    sym: Sym,
    (lends, borrowed_result): (u64, bool),
) -> StageResult<Func> {
    let (pool, env) = (input.pool, input.env);
    let mut params = vec![m.ptr()];
    let mut lent = Vec::new();
    let mut copied = Vec::new();
    for (k, p) in env
        .params(callee)
        .unwrap_or_default()
        .into_iter()
        .enumerate()
    {
        let t = subst(pool, env, callee, cargs, p);
        let vs = vals(pool, env, t)?;
        let target_lends = hd_tir::own::ParameterMode::Owned.with_lends(lends, k)
            == hd_tir::own::ParameterMode::Lent;
        if let Pass::Owned = crate::layout::pass(pool, env, true, t) {
            let (borrowed, owned) = hd_layout::shims::input_portions(env, t);
            // ruled out: collected function signatures use Wasm's u32
            // parameter indices, as the existing signature encoding does.
            let at = u32::try_from(params.len()).expect("params");
            if !target_lends {
                if let Some(portion) = borrowed {
                    copied.push((at, crate::rt::counted_of_portion(input, m, t, portion)?));
                }
            } else if env.function_input(t).transfer
                && let Some(portion) = owned
            {
                lent.push((at, crate::rt::counted_of_portion(input, m, t, portion)?));
            }
        }
        params.extend(vs);
    }
    // The context of the value's caller, which holds the value's row.
    let c = u32::try_from(params.len()).expect("params");
    params.push(m.ptr());
    // A suspending target's plain call is its cold constructor, which
    // returns the frame.
    let results = if env.suspends(callee) {
        vec![m.ptr()]
    } else {
        vals(pool, env, ret)?
    };
    let mut f = m.func(
        format!("{}#adapter", (input.path)(item)),
        params.clone(),
        results,
    );
    let mut provs = Vec::new();
    for k in hd_mono::declared_row_keys(pool, env, callee, cargs) {
        provs.push(ctx::ctx_lookup(&mut f, c, ctx::key_id(input, k)));
    }
    // The common function-value ABI lends Copy values and references. A declaration
    // adapter creates the owner only when its target consumes one.
    for (at, counted) in copied {
        counted.emit(&mut f, m, &|f, k| f.get(at + k), true);
    }
    for k in 1..c {
        f.get(k);
    }
    for [d, v] in provs {
        f.get(d);
        f.get(v);
    }
    // The target's own row parameters read their keys from the same
    // context, which passes on.
    if hd_mono::has_row_params(env, callee) {
        f.get(c);
    }
    f.call(sym);
    if borrowed_result {
        // Local references carry lifetime dependencies but no reference count.
        // Bridge only the counts the ordinary result ABI actually owns.
        let counted = crate::rt::counted_of(input, m, ret)?;
        let results = f.results.clone();
        crate::rt::retain_slot_result(&mut f, m, &results, &counted);
    }
    if !lent.is_empty() {
        let out: Vec<u32> = f.results.clone().into_iter().map(|v| f.local(v)).collect();
        for &l in out.iter().rev() {
            f.set(l);
        }
        for (at, counted) in lent {
            counted.emit(&mut f, m, &|f, k| f.get(at + k), false);
        }
        for l in out {
            f.get(l);
        }
    }
    Ok(f)
}

/// The parameter types of instance `key` of `item` at `args`, as its own
/// body's parameter locals have them ([`param_locals`]), substituted: what
/// the callee itself counts by (`count.rs`). An instance without a body of
/// its own has its item's declared parameters.
pub(crate) fn callee_params(
    input: &Input<'_>,
    m: &Module,
    key: hd_base::Hash128,
    item: DefId,
    args: TyList,
) -> Vec<Ty> {
    params_of(input, m.inst(key), item, args)
}

/// [`callee_params`] of the callee whose instance is `inst`, if any.
pub(crate) fn params_of(
    input: &Input<'_>,
    inst: Option<hd_base::InstId>,
    item: DefId,
    args: TyList,
) -> Vec<Ty> {
    let (pool, env) = (input.pool, input.env);
    let t = &input.collected.table;
    if let Some(id) = inst
        && t.sub[id.idx()] == Sub::Body(0)
        && let Some(b) = (input.body)(id)
    {
        return param_locals(b)
            .into_iter()
            .map(|l| b.local_ty[l.idx()])
            .collect();
    }
    env.params(item)
        .unwrap_or_default()
        .into_iter()
        .map(|p| subst(pool, env, item, args, p))
        .collect()
}

/// The parameter locals of the body's own function, in order: those
/// flagged as parameters that belong to no closure.
pub(super) fn param_local_ids(b: &Body) -> impl Iterator<Item = hd_base::LocalId> + '_ {
    let mut in_sub = vec![false; b.local_ty.len()];
    for sub in 1..b.sub_params.len() {
        for &l in b.sub_param_locals(sub) {
            if let Some(x) = in_sub.get_mut(l as usize) {
                *x = true;
            }
        }
    }
    // cost: retain IDs in the existing linear local-column scan.
    // TIR already numbers every local in this u32 domain.
    (0..=u32::MAX)
        .map(hd_base::LocalId::from_raw)
        .take(b.local_ty.len())
        .filter(move |l| b.local_flags[l.idx()] & local_flags::PARAM != 0 && !in_sub[l.idx()])
}

pub(super) fn param_locals(b: &Body) -> Vec<hd_base::LocalId> {
    param_local_ids(b).collect()
}

/// An open Wasm block, for branch depths.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ctl {
    Plain,
    /// The end of a `Loop`, a `Match` or a labelled `Block`.
    Brk(u32),
    /// The head of a `Loop`.
    Cont(u32),
    /// Arm `k` of `Match` `i`: its code follows this block's end.
    Arm(u32, u32),
    /// The body of a function that counts: its end is the one exit.
    Exit,
    /// Inside [`Ctl::Exit`]: exit chain node `k`
    /// ([`hd_tir::ir::Body::exit_tree`]), whose code follows its end.
    ExitNode(u32),
    /// The body of a suspending function with points: its end is the one
    /// Pending exit (`susp::park`).
    Park,
    /// Inside [`Ctl::Park`]: its end is the one exit by cancellation of a
    /// body that counts nothing.
    Gone,
}

/// An enum read in place through a reference ([`Em::lazy_borrow`]): the
/// local holding the referent's address, the enum's offset from it (a
/// payload enum's inside its parent's, [`Em::nested_lazy`]), the local
/// holding its discriminant cell, loaded once, and the reference's type.
#[derive(Clone, Copy)]
struct Lazy {
    at: u32,
    off: u32,
    word: u32,
    ref_ty: Ty,
}

#[derive(Clone)]
pub struct FrameRefs {
    local: LocalId,
    pub plan: crate::frame_referents::Plan,
    /// One saved pointer per physical reference slot; zero means it was inactive
    /// when constructed, independent of later parameter-tag mutations.
    pub held: Vec<u32>,
    pub conditional: Vec<bool>,
    /// Layout gives simultaneously live fields distinct physical indices;
    /// logical leaves in disjoint enum arms can share one physical value.
    /// They share its saved owner slot, keeping frame size proportional to
    /// the parameter's physical representation, not its variant count.
    pub slots: Vec<usize>,
}

impl FrameRefs {
    pub fn new(local: LocalId, plan: crate::frame_referents::Plan, f: &mut Func) -> Self {
        let mut index = HashMap::default();
        let mut held = Vec::new();
        let mut conditional = Vec::new();
        let mut slots = Vec::with_capacity(plan.refs.len());
        for leaf in &plan.refs {
            let slot = *index.entry(leaf.value).or_insert_with(|| {
                let slot = held.len();
                held.push(f.local(f.ptr()));
                conditional.push(false);
                slot
            });
            conditional[slot] |= leaf.guard.is_some();
            slots.push(slot);
        }
        Self {
            local,
            plan,
            held,
            conditional,
            slots,
        }
    }
}

/// The lent portions of a function-value argument that transfers its
/// `Drop` ownership: each parameter it carries, at its first value, with
/// its type and the portion its caller keeps counting
/// (`hd_layout::shims::input_portions`).
type Carried = Vec<(u32, Ty, hd_layout::shims::Portion)>;

/// A move or drop of a part of a value in a block: its position in the
/// block and the part's projection ([`Em::own_drop_rest`]).
type TakenPart = (u32, Vec<hd_tir::ir::Proj>);
/// A lent `*T` read, the local its loan's check loaded the pointer into,
/// and the memory the pointer lies in ([`Em::lent_read`]).
type LentRead = (u32, u32, Option<(u32, u32)>);

struct Em<'i, 'a, 'm> {
    input: &'i Input<'a>,
    m: &'m mut Module,
    b: &'i Body,
    parameter_positions: HashMap<usize, usize>,
    recursive_bindings: std::sync::Arc<hd_tir::own::RecursiveBindings>,
    /// The instructions the emitter types otherwise than the body does:
    /// a promoted argument, or a builtin's operand read through its
    /// reference, as its referent. Every other instruction's type is the
    /// instance body's own (`Body::ty`): it substitutes nothing.
    retyped: HashMap<u32, Ty>,
    item: DefId,
    origin_root: u32,
    calls: &'i HashMap<u32, Target>,
    f: Func,
    /// Where each inlined frame (callee, instruction, parent anchor) sits
    /// in [`Func::inlined`]: [`Em::frame_anchor`] asks it once per anchored
    /// instruction, so a scan of the list and a path string per question
    /// made a body with n inlined calls cost O(n^2) time and bytes (#1914).
    /// Cleared with each new function.
    frame_index: HashMap<(DefId, u32, u32), u32>,
    /// [`Em::frame_anchor`]'s answer per body anchor, so each anchor's
    /// chain of inlined parents is walked once per function, not once per
    /// instruction that carries it. Cleared with each new function.
    frame_of: HashMap<u32, (u32, u32)>,
    /// Each computed instruction's locals.
    vals: HashMap<u32, Vec<u32>>,
    /// Per owned argument value: whether a callback has taken its native
    /// components, leaving only the lent thin-reference counts to release.
    input_transferred: HashMap<u32, (u32, Carried)>,
    /// The short-loan origins (`emit/loan.rs`).
    short_origins: hd_base::HashSet<u32>,
    /// The values that hold a short loan: a copy of one for a consumer
    /// takes no count either.
    short_holders: hd_base::HashSet<u32>,
    /// Each TIR local's locals.
    locals: HashMap<usize, Vec<u32>>,
    /// The TIR locals some `Store` writes. Only such a local can hold a
    /// count at a release emitted before its first store, in a loop.
    stored_locals: std::sync::Arc<[bool]>,
    /// The providers in scope: each key's data and vtable locals.
    providers: Vec<(Ty, [u32; 2])>,
    /// Checked whole-key provider operand index, built once per call.
    call_provider_pairs: HashMap<u32, HashMap<Ty, u32>>,
    /// Scoped provider locals whose final owner may move to a tail context.
    provider_owners: HashMap<[u32; 2], (u32, u32)>,
    /// Exact tail call for each verified scoped provider candidate.
    provider_transfer_calls: std::sync::Arc<HashMap<(u32, u32), u32>>,
    rows: std::sync::Arc<[u32]>,
    borrow_facts: std::sync::Arc<std::sync::OnceLock<borrow::BorrowFacts>>,
    /// Original scope drops replaced by a selected context entry's owner.
    transferred_providers: hd_base::HashSet<u32>,
    /// The local of the context this body takes, when its row lists an
    /// open row (`ctx.rs`): a key no provider in scope covers is read
    /// from it.
    open_ctx: Option<u32>,
    /// How many of `providers` the body had on entry: those after them
    /// are a `$.with` scope's, which go in front of the open context.
    open_base: usize,
    ctl: control::Stack,
    /// The `Match` instructions whose decision trees are being emitted.
    deciding: Vec<u32>,
    /// The tests an equality chain's walk has visited, each walked once
    /// (`int_switch`).
    int_walked: hd_base::HashSet<u32>,
    /// Comparison to first comparison of this length on the same value.
    text_groups: HashMap<u32, u32>,
    /// First comparison to its length predicate and one or two loaded words.
    /// The first comparison is emitted before any of its reuses.
    text_words: HashMap<u32, [u32; 3]>,
    /// The statement runs on one integer, each by its first test, and
    /// the later tests' instructions, which the run's branch replaces.
    int_runs: HashMap<u32, int_switch::Chain>,
    /// The later tests of those runs, and their reads and compares.
    int_skip: hd_base::HashSet<u32>,
    /// How many `Loop`s the instruction being emitted is inside.
    loops: u32,
    /// Whether the function counts, so that a return goes through its
    /// exit ([`Ctl::Exit`]).
    counting: bool,
    /// The locals of the function's results, at its exit.
    ret: Vec<u32>,
    /// The function's results.
    results: Vec<Val>,
    /// The reads that take no count (`borrow` reads, lent parameters'
    /// reads and references, [`Em::prepare_own_loans`],
    /// the TIR boundary plan): their places are no place's to release.
    loans: hd_base::HashSet<u32>,
    /// The locals the passes store a borrow into, with the stored value
    /// ([`Em::prepare_own_loans`]): they hold no count.
    loan_locals: HashMap<usize, u32>,
    /// The pointer loans the body's holders take (`borrow.rs`).
    borrows: borrow::Borrows,
    /// The instance this body emits, which keys its kept pointer loans.
    inst: InstId,
    /// Each enum type's layout and payload positions ([`Em::flat`]), and
    /// its variants' payload types ([`Em::variant_tys`]), once per body:
    /// a body over a large enum, such as a derived `eq`, reads them once
    /// per payload, and each costs as much as the enum has variants.
    flats: std::cell::RefCell<HashMap<Ty, std::rc::Rc<crate::layout::Flat>>>,
    variant_tys: std::cell::RefCell<HashMap<Ty, std::rc::Rc<Vec<Vec<Ty>>>>>,
    /// What each projection read reads, by its base value's type
    /// ([`Em::projected`]).
    /// Each capture a closure's code copied out of its environment, by
    /// local: the Wasm local holding the environment's address and the
    /// capture's offset there, where a reference to it points
    /// ([`Em::load_captures`]).
    env_caps: HashMap<usize, (u32, u32)>,
    /// Each value that is a local reference to a new object the
    /// reference owns, which its `Drop` releases: a `DefaultCall` whose
    /// body returns one (`hd_mono::Target::Default`'s `owned`), and a
    /// `Ref` of a suspending body's parameter, a copy (`ref.expr.allocate`).
    owned_refs: hd_base::HashSet<u32>,
    /// Each `borrow` read of an enum through a reference that a match
    /// only decides on and binds parts of (#1422 step 12): the referent's
    /// address, and its tag (a nullable enum's address), loaded once at
    /// the read. Each arm's fields load where they are read
    /// ([`Em::lazy_borrow`]).
    lazy: HashMap<u32, Lazy>,
    /// Transparent scalar-wrapper origins, including failed queries, shared
    /// by this body's literals so common chains are examined once.
    scalar_constants: HashMap<u32, Option<u32>>,
    /// Each local kept in memory (`indirect.rs`): a parameter this worker
    /// takes by address, or a local in a slot of the frame block
    /// ([`Em::frame_locals`]). The Wasm local of its address, its offset
    /// there and its layout, shared so a read takes it in O(1).
    mem_locals: HashMap<usize, (u32, u32, std::rc::Rc<crate::layout::Mem>)>,
    /// The frame block on the shadow stack holding the locals kept in
    /// memory: its address local and size. Reserved at entry and given
    /// back at every exit ([`crate::wide::locals_frame`]).
    stack_frame: Option<(u32, u32)>,
    /// Each value stored whole into such a local, a read of another value
    /// kept in memory when [`Em::forwarded`] lets it pass as an address:
    /// the store copies it with one `memory.copy`.
    frame_copies: Vec<u32>,
    /// The borrowed reads of memory a local kept in memory aliases
    /// ([`Em::frame_locals`]): their stores write nothing.
    aliased: hd_base::HashSet<u32>,
    /// Each read of such a local or of a parameter's fields that only
    /// passes on as an address: an argument of a direct call to a worker
    /// or a value copied into a local kept in memory ([`Em::forwarded`]).
    forward: hd_base::HashSet<u32>,
    /// Each such read's value: the address local and the field's offset.
    mem_vals: HashMap<u32, (u32, u32)>,
    /// Each copy read of a value kept by address loaded from memory
    /// ([`Em::place_read`]): where it was read, the address local and the
    /// offset, until its stated `Retain` counts it there ([`Em::own_retain`]).
    copied_from: HashMap<u32, (u32, u32)>,
    /// In a worker that writes its result (`indirect.rs`): the parameter
    /// holding the block's address, and the result's layout.
    sret: Option<(u32, crate::layout::Mem)>,
    /// Each value written in place into that block ([`Em::place_result`]):
    /// the block's address local and the value's offset there.
    placed: HashMap<u32, (u32, u32)>,
    /// Each placed value its emission did write in place.
    written: hd_base::HashSet<u32>,
    /// Each call whose result stays in the block it reserves, for the
    /// next call to take by address ([`Em::kept_results`]).
    keep: hd_base::HashSet<u32>,
    /// Each such result's block, given back after that next call.
    kept_blocks: HashMap<u32, (u32, i32)>,
    /// Adjacent TIR Retains lowered during construction, before the result's
    /// vtable loads. Their statement must not emit the same count again.
    retained_before_result: hd_base::HashSet<u32>,
    /// The locals such a value moves into, whose release releases it.
    owned_locals: hd_base::HashSet<usize>,
    /// Page-table owners saved by each reference-holding parameter, with
    /// a shared predicate plan for conditional enum payloads.
    frame_refs: Vec<FrameRefs>,
    /// The instance's key, which names its static cells' data.
    key: Hash128,
    /// The parameters borrowed from the caller, which the body never
    /// counts ([`crate::layout::Pass::Borrowed`]).
    borrowed: hd_base::HashSet<usize>,
    /// The instructions being emitted, innermost last.
    emitting: Vec<u32>,
    /// The operands whose counts moved into an instruction being emitted,
    /// with that instruction: their locals are zeroed once it has read
    /// them ([`Em::take`]).
    moving: Vec<(u32, u32)>,
    /// Each cell type's flag slots (`drop_flags.rs`), built on first use.
    cell_layouts: std::cell::RefCell<HashMap<Ty, Option<std::rc::Rc<drop_flags::CellLayout>>>>,
    /// The locals this sub-body's flag statements name (`Em::flagged`).
    flagged: Option<hd_base::HashSet<usize>>,
    /// The state machine of a suspending body (`susp.rs`).
    susp: Option<susp::Susp>,
    /// How many `using` dispose suites that wait the instruction being
    /// emitted is inside: their points are shielded (`susp.rs`).
    shield: u32,
    /// The instructions that hold a bang call (`susp::plan`): a cleanup
    /// suite among them runs under the driver, shielded.
    bangs: hd_base::HashSet<u32>,
    /// The locals that closures share, each in a cell, with the store
    /// that declares it (`closure.rs`).
    cells: HashMap<usize, u32>,
    /// The Wasm locals a parameter arrived in, for each one that moved
    /// into its cell: a suspending body's cold constructor makes the cell
    /// from them (`susp::finish`).
    param_vals: HashMap<usize, Vec<u32>>,
    /// The cell locals that live in a slot of the function's frame on the
    /// local stack, not in a counted cell (§23.38), each with its slot's
    /// offset in the frame ([`closure::slot_locals`]).
    slots: HashMap<usize, u32>,
    /// The cell locals in static data (`Storage::Static` rows).
    static_cells: hd_base::HashSet<usize>,
    /// With slots: the local holding the frame's address, and the
    /// frame's size.
    frame: Option<(u32, u32)>,
    /// The offset in `frame` of the one area a call of a closure's own
    /// type writes its value's image to (`Em::call_value`), sized for the
    /// largest: calls in one body never overlap.
    closure_spill: Option<u32>,
    /// Whether a closure's environment lives in `frame`
    /// (`sub_flags::FRAME_ENV`, [`Em::frame_env`]): a call reads it by
    /// address.
    frame_envs: bool,
    /// In a suspending body with slots, which live in its frame object:
    /// the end of their area, where the save area starts; else 0.
    susp_slots: u32,
    /// One reusable caller-local host leaf, after ordinary addressable locals.
    drive_buffer: Option<(u32, u32)>,
    sub_id: u16,
    /// Each branch into an exit chain node: its position in the code and
    /// the node ([`Em::close_exit_tree`]).
    exit_entries: Vec<(usize, usize)>,
    /// One immutable final-body census shared across emitted closures.
    uses: std::sync::Arc<body_facts::UseFacts>,
    /// Primitive comparison results observed only by enum decisions.
    ordering_queries: HashMap<u32, u8>,
    /// The body's value-operand use counts, shared by its emitters
    /// ([`body_facts::BodyFacts::slot_uses`]).
    slot_uses: std::sync::Arc<std::sync::OnceLock<std::sync::Arc<HashMap<u32, u32>>>>,
    /// ([`body_facts::BodyFacts::guards`]).
    guards: std::sync::Arc<std::sync::OnceLock<hd_tir::ir::guard::Guards>>,
    has_guards: bool,
    /// Shared one-exit proof for inlined result wrappers.
    break_counts: std::sync::Arc<[u32]>,
    /// Each local a closure of the body captures, shared.
    captured: std::sync::Arc<hd_base::HashSet<usize>>,
    /// One local-use census shared by parameter and capture loan queries.
    boundary: std::sync::Arc<hd_tir::own::boundary::Boundary>,
    /// The final body's shared block structure.
    topo: std::sync::Arc<hd_tir::ir::Topology>,
    /// By block, then by value, the moves and drops of a part of that
    /// value in the block with their positions, in order: indexed with one
    /// pass over a block when first asked ([`Em::own_drop_rest`]).
    taken: HashMap<u32, HashMap<u32, Vec<TakenPart>>>,
    /// Each instruction whose borrow check walked its place up to a step
    /// and loaded the pointer there, with the local holding it: the
    /// access's own walk, here or where a read is emitted at its use,
    /// resumes there instead of walking the prefix again
    /// ([`Em::borrow_access`], [`Em::walk_place`]). Locals are never
    /// reused, and nothing between writes the place a read is moved over.
    walked_access: HashMap<u32, (usize, u32)>,
    /// A `Read` of a `*T` a call lends, and the local holding the pointer
    /// its loan's check loaded from the place, with the memory it lies in:
    /// the read takes that local instead of walking the place again
    /// ([`Em::borrow_lend_pointer`], [`Em::place_read`]).
    lent_read: Option<LentRead>,
    /// Each `block_on` whose cold call has already had its first drive.
    driven: HashMap<u32, Driven>,
}

/// Results of a fused first drive, with optional host-leaf shadow storage.
struct Driven {
    values: Vec<u32>,
    buffer: Option<u32>,
    complete: bool,
}

/// The site of the count glue of an instruction with no TIR statement for it
/// yet (#1424). The list is closed: a count in any other instruction's glue
/// fails a checked build ([`Func::names_counts`]).
fn glue_site(t: Tag) -> Option<Reason> {
    matches!(
        t,
        Tag::Call
            | Tag::Coerce
            | Tag::DefaultCall
            | Tag::Intrinsic
            | Tag::NewStruct
            | Tag::Read
            | Tag::Ref
            | Tag::RefIdentity
            | Tag::Store
    )
    .then(|| Reason::Conservative(t.name()))
}

impl<'i, 'a, 'm> Em<'i, 'a, 'm> {
    /// A build that checks each count op's reason ([`Func::names_counts`]).
    fn names_counts(&self) -> bool {
        self.m.track_origins
            || cfg!(not(target_arch = "wasm32")) && self.input.runtime.checked.is_some()
    }

    fn annotate_func(&self, f: &mut Func) {
        f.names_counts = self.names_counts();
        if self.m.track_origins {
            f.origins = Some(Vec::new());
            f.set_origin_source_len(self.b.anchor_len());
            f.origin_item = Some((self.input.path)(self.b.item));
            f.origin_root = Some(self.origin_root);
            f.origin_at = f.origin_root;
        }
    }

    fn inherit_origin_source(&mut self, reason: Reason) {
        self.f.reason = Some(reason);
        self.f.names_counts = self.names_counts();
        if self.m.track_origins {
            self.f.origins = Some(Vec::new());
            self.f.set_origin_source_len(self.b.anchor_len());
            self.f.origin_item = Some((self.input.path)(self.b.item));
            self.f.origin_root = Some(self.origin_root);
            self.f.origin_at = self.f.origin_root;
        }
    }

    /// An emitter of `b`, an instance body of `item`, with no function
    /// yet. The emitter lowers instance TIR only
    /// (`docs/future-work/INSTANCE_TIR.md` at 421bcec83, "Passes and emission"): every
    /// type `b` records is its instance's, closed, so it substitutes none.
    fn new(
        input: &'i Input<'a>,
        m: &'m mut Module,
        b: &'i Body,
        item: DefId,
        calls: &'i HashMap<u32, Target>,
        shared: HashMap<usize, u32>,
        (sub, boundary, facts): (
            u16,
            std::sync::Arc<hd_tir::own::boundary::Boundary>,
            &body_facts::BodyFacts,
        ),
    ) -> Self {
        assert!(
            matches!(
                b.phase,
                hd_tir::ir::Phase::Elaborated | hd_tir::ir::Phase::Lowered
            ),
            "the emitter lowers elaborated and lowered bodies only: `{}`",
            (input.path)(item)
        );
        let f = m.func("", vec![], vec![]);
        Em {
            frame_index: HashMap::default(),
            frame_of: HashMap::default(),
            input,
            m,
            b,
            parameter_positions: HashMap::default(),
            recursive_bindings: std::sync::Arc::clone(&facts.recursive),
            retyped: HashMap::default(),
            item,
            origin_root: b.anchor(b.sub_root[0]),
            calls,
            f,
            vals: HashMap::default(),
            input_transferred: HashMap::default(),
            short_origins: hd_base::HashSet::default(),
            short_holders: hd_base::HashSet::default(),
            locals: HashMap::default(),
            stored_locals: std::sync::Arc::clone(&facts.stored_locals),
            providers: Vec::new(),
            call_provider_pairs: HashMap::default(),
            provider_owners: HashMap::default(),
            provider_transfer_calls: std::sync::Arc::clone(&facts.transfers),
            rows: std::sync::Arc::clone(&facts.rows[sub as usize]),
            borrow_facts: std::sync::Arc::clone(&facts.borrow),
            transferred_providers: hd_base::HashSet::default(),
            open_ctx: None,
            open_base: 0,
            ctl: control::Stack::default(),
            deciding: Vec::new(),
            int_walked: hd_base::HashSet::default(),
            text_groups: HashMap::default(),
            text_words: HashMap::default(),
            int_runs: HashMap::default(),
            int_skip: hd_base::HashSet::default(),
            loops: 0,
            counting: false,
            ret: Vec::new(),
            results: Vec::new(),
            loans: hd_base::HashSet::default(),
            loan_locals: HashMap::default(),
            borrows: borrow::Borrows::default(),
            inst: InstId::from_raw(u32::MAX),
            flats: std::cell::RefCell::default(),
            variant_tys: std::cell::RefCell::default(),
            env_caps: HashMap::default(),
            owned_refs: hd_base::HashSet::default(),
            lazy: HashMap::default(),
            scalar_constants: HashMap::default(),
            mem_locals: HashMap::default(),
            stack_frame: None,
            frame_copies: Vec::new(),
            aliased: hd_base::HashSet::default(),
            forward: hd_base::HashSet::default(),
            mem_vals: HashMap::default(),
            copied_from: HashMap::default(),
            sret: None,
            placed: HashMap::default(),
            written: hd_base::HashSet::default(),
            keep: hd_base::HashSet::default(),
            kept_blocks: HashMap::default(),
            retained_before_result: hd_base::HashSet::default(),
            owned_locals: hd_base::HashSet::default(),
            frame_refs: Vec::new(),
            key: Hash128::default(),
            borrowed: hd_base::HashSet::default(),
            emitting: Vec::new(),
            moving: Vec::new(),
            cell_layouts: std::cell::RefCell::default(),
            flagged: None,
            susp: None,
            bangs: hd_base::HashSet::default(),
            shield: 0,
            cells: shared,
            param_vals: HashMap::default(),
            slots: HashMap::default(),
            static_cells: hd_base::HashSet::default(),
            frame: None,
            closure_spill: None,
            frame_envs: false,
            susp_slots: 0,
            drive_buffer: None,
            sub_id: sub,
            exit_entries: Vec::new(),
            boundary,
            uses: std::sync::Arc::clone(&facts.uses),
            ordering_queries: HashMap::default(),
            slot_uses: std::sync::Arc::clone(&facts.slot_uses),
            guards: std::sync::Arc::clone(&facts.guards),
            has_guards: facts.has_guards,
            break_counts: std::sync::Arc::clone(&facts.break_counts),
            captured: std::sync::Arc::clone(&facts.captured),
            topo: std::sync::Arc::clone(&facts.topo),
            taken: HashMap::default(),
            walked_access: HashMap::default(),
            lent_read: None,
            driven: HashMap::default(),
        }
    }
}

impl Em<'_, '_, '_> {
    fn pool(&self) -> &InternPool {
        self.input.pool
    }

    fn env(&self) -> &dyn ProgramEnv {
        self.input.env
    }

    /// Whether integer arithmetic wraps and shift counts are masked: in
    /// the release profile (`types.arith.release`), and in `std.rt`'s
    /// runtime modules, whose arithmetic stays in range by construction
    /// and which only std may use (`module.rt.std-only`).
    fn wraps(&self) -> bool {
        self.input.release() || crate::runtime_item(&(self.input.path)(self.item))
    }

    fn vals(&self, t: Ty) -> StageResult<Vec<Val>> {
        vals(self.input.pool, self.input.env, t)
    }

    fn rec(&self, at: u32) -> Vec<u32> {
        self.b.record(at).to_vec()
    }

    /// The type of value `r`, substituted; `NONE` is the unit value.
    /// What projection read `i` reads ([`shape::Projected`]): by the type
    /// of the value it projects from, a struct's or newtype's field, a
    /// tuple's element, or a payload field. A read through a reference,
    /// `[*%r .k]`, is none.
    fn projected(&self, i: usize) -> shape::Projected {
        use hd_tir::ir::Step;
        let Some((base, step)) = self.b.read_step(i) else {
            return shape::Projected::None;
        };
        let bt = self.ty_of(base);
        match step {
            Step::Field(_) if self.tuple(bt) => shape::Projected::Element,
            Step::Field(_) => shape::Projected::Field,
            Step::DerefField(_) => shape::Projected::None,
            Step::Variant(..) => shape::Projected::Payload,
        }
    }

    /// Whether `t` is a tuple type.
    fn tuple(&self, t: Ty) -> bool {
        matches!(
            self.pool()
                .get(crate::layout::strip_newtype(self.pool(), self.env(), t)),
            TyData::Adt(AdtId::Product { .. }, _)
        )
    }

    /// The value projection read `i` reads from, and what it reads.
    fn projection(&self, i: usize) -> Option<(u32, shape::Projected)> {
        shape::projection(self.b, i, self.projected(i))
    }

    fn ty_of(&self, r: u32) -> Ty {
        if r == NONE {
            return Ty::VOID;
        }
        match Ref(r).as_inst() {
            Some(i) => self.ty(i.0),
            None => self.b.value_ty(r).unwrap_or(Ty::POISON),
        }
    }

    /// The type of instruction `i`: the instance body's, unless the
    /// emitter retyped it ([`Em::retyped`]).
    fn ty(&self, i: u32) -> Ty {
        self.retyped
            .get(&i)
            .copied()
            .unwrap_or(self.b.ty[i as usize])
    }

    /// The position of the first of `items`, a block's, that has type
    /// `never` and is followed by code that reads values, such as a
    /// `panic(..)` used as a call argument. Nothing after it runs, and the
    /// values that code would read, such as the call's other arguments,
    /// were never computed: the block ends there, with that item as its
    /// tail. A `break`, `continue` or `return` ends its path itself, and
    /// drops after an item read no value of it, so both stay as they are.
    fn dead_from(&self, items: &[u32], tail: u32) -> Option<usize> {
        let k = items.iter().position(|&i| {
            !matches!(
                self.b.tags[i as usize],
                Tag::Block | Tag::Break | Tag::Continue | Tag::Return | Tag::Unreachable
            ) && self.diverges(i)
        })?;
        let reads = (tail != NONE && tail != items[k])
            || items[k + 1..].iter().any(|&i| {
                !matches!(
                    self.b.tags[i as usize],
                    Tag::Drop | Tag::LoanEnd | Tag::Release
                )
            });
        reads.then_some(k)
    }

    /// The value block `blk` ends with: its tail, or the item
    /// [`Em::dead_from`] ends it at.
    fn live_tail(&self, blk: u32) -> u32 {
        let [list, tail] = self.b.data[blk as usize];
        let items = self.items(list);
        self.dead_from(&items, tail).map_or(tail, |k| items[k])
    }

    /// The executable instructions of block list `list`: nested blocks run
    /// at their owner; boundary declarations lower outside the lexical list.
    /// In particular they must not create an empty fresh-only segment before
    /// the first suspension point.
    fn items(&self, list: u32) -> Vec<u32> {
        // A lowered body's releases are statements where they stand; an
        // owned body's lower at their value, operation or boundary.
        let lowered = self.b.phase == hd_tir::ir::Phase::Lowered;
        self.rec(list)
            .into_iter()
            .filter(|i| match self.b.tags[*i as usize] {
                Tag::Block => false,
                Tag::Release => lowered,
                _ => !hd_tir::ir::count::boundary(self.b, *i as usize),
            })
            .collect()
    }

    /// Whether value `r` never produces a value: its type is `never`.
    fn diverges(&self, r: u32) -> bool {
        self.pool().get(self.ty_of(r)) == TyData::Never
    }

    /// The arithmetic view of a type: its width, signedness and float kind.
    fn num(&self, t: Ty) -> (u8, bool, bool) {
        let (width, signed, float) = self.num_width(t);
        (width.bits(), signed, float)
    }

    fn num_width(&self, t: Ty) -> (NumWidth, bool, bool) {
        let t = hd_mono::layout::strip_newtype(self.pool(), self.env(), t);
        num_width(self.pool(), t)
    }

    /// Pushes every value of `r`. `NONE` is the unit value, which has none.
    fn push(&mut self, r: u32) -> StageResult<()> {
        if r == NONE {
            return Ok(());
        }
        if Ref(r).as_inst().is_none() {
            return self.konst(r);
        }
        if let Some(owned) = self.param_owned(r).or_else(|| self.no_thread_value(r)) {
            self.f.u32(u32::from(owned));
            return Ok(());
        }
        if self.b.tags[r as usize] == Tag::Intrinsic
            && IntrinsicOp::from_u32(self.b.data[r as usize][0]) == Some(IntrinsicOp::CellFlag)
        {
            return self.cell_flag(
                self.b
                    .cell_flag_place(r as usize)
                    .map_or(NONE, |(_, word)| word),
            );
        }
        for l in self.computed(r) {
            self.f.get(l);
        }
        Ok(())
    }

    /// Whether this instance owns the parameter `ParamOwned` value `r`
    /// names: the whole-program pass does not lend it, and its type here
    /// is an owned one. `None` for any other value.
    pub(super) fn param_owned(&self, r: u32) -> Option<bool> {
        let l = self.b.param_owned(r)? as usize;
        // Lent as its entry says (`own::boundary`): the whole-program pass
        // lends it, and no entry count makes it the body's.
        Some(!self.borrowed.contains(&l))
    }

    /// A build-fixed bool in a program without threads. Threaded programs
    /// retain the existing lowering. The shared census avoids starting a
    /// guard query for ordinary bodies, including their closure sub-bodies.
    pub(super) fn no_thread_value(&self, r: u32) -> Option<bool> {
        if self.m.threads || !self.has_guards {
            return None;
        }
        self.guard_value(r)
    }

    /// The guard value fixed by collection (`module.rt.thread.reachable`).
    pub(super) fn guard_value(&self, r: u32) -> Option<bool> {
        if !self.has_guards {
            return None;
        }
        let env = self.input.env;
        let guards = self.guards.get_or_init(|| {
            hd_tir::ir::guard::Guards::new(self.b, |d| {
                env.intrinsic(d).as_deref() == Some("threads_reachable")
            })
        });
        guards.value(r, self.m.threads)
    }

    #[inline(never)]
    fn name_locals(&mut self) {
        let mut named: Vec<(usize, Vec<u32>)> =
            self.locals.iter().map(|(k, v)| (*k, v.clone())).collect();
        named.sort_stable();
        for (l, ls) in named {
            if let [w] = ls[..] {
                self.f.name_local(w, format!("${l}"));
                continue;
            }
            // A local of several values names each by its field path.
            let paths =
                crate::layout::value_paths(self.input.pool, self.input.env, self.b.local_ty[l]);
            for (k, w) in ls.iter().enumerate() {
                let name = if paths.len() == ls.len() {
                    format!("${l}.{}", paths[k])
                } else {
                    format!("${l}.{k}")
                };
                self.f.name_local(*w, name);
            }
        }
    }

    /// The locals of instruction `r`'s values. Emission follows the body's
    /// order, in which TIR defines each value before its uses.
    fn computed(&self, r: u32) -> Vec<u32> {
        if let Some(ls) = self.vals.get(&r) {
            return ls.clone();
        }
        // A `void` value has no locals, so an instruction of that type
        // that only acts (`ListPush`, `ListReserve`, a `void` intrinsic)
        // records none; a block's value or a coercion still reads it
        // (`let x = if c: xs.push(1) else: ...`, an inferred `void`
        // result's final `xs.push(1)`).
        // ruled out: any other value. TIR's definition-before-use order
        // and slot/store put each live instruction's result locals here.
        assert_eq!(self.ty(r), Ty::VOID);
        Vec::new()
    }

    /// Pushes value `k` of `r`.
    fn comp(&mut self, r: u32, k: usize) -> StageResult<()> {
        if Ref(r).as_inst().is_none() {
            // Callers name a component of the value's layout.
            for op in self.konst_ops(r)?.swap_remove(k) {
                self.f.push(op);
            }
            return Ok(());
        }
        // A build constant is a bool with one component. Its pure call
        // emits no local: every value use materializes the known literal.
        if k == 0
            && let Some(value) = self.no_thread_value(r)
        {
            self.f.u32(u32::from(value));
            return Ok(());
        }
        // Callers name a component of the value's layout.
        let l = self.computed(r)[k];
        self.f.get(l);
        Ok(())
    }

    /// Pushes constant `r`.
    fn konst(&mut self, r: u32) -> StageResult<()> {
        for op in self.konst_ops(r)?.into_iter().flatten() {
            self.f.push(op);
        }
        Ok(())
    }

    /// The value of `r` when it is a constant of one `i64`.
    fn const_i64(&self, r: u32) -> Option<i64> {
        if r == NONE || Ref(r).as_inst().is_some() {
            return None;
        }
        let (ty, bits) = self.b.consts[(r & !Ref::CONST_BIT) as usize];
        matches!(self.vals(ty).ok()?.as_slice(), [Val::I64]).then(|| bits.cast_signed())
    }

    /// The value of `r` when it is a constant of one `i32`.
    fn const_u32(&self, r: u32) -> Option<u32> {
        if r == NONE || Ref(r).as_inst().is_some() {
            return None;
        }
        let (ty, bits) = self.b.consts[(r & !Ref::CONST_BIT) as usize];
        matches!(self.vals(ty).ok()?.as_slice(), [Val::I32]).then(|| low_u32(bits))
    }

    /// Constant `r`'s values, each as the instructions that push it: a
    /// string's bytes are static data, and the string is their address
    /// and length.
    fn konst_ops(&mut self, r: u32) -> StageResult<Vec<Vec<Ins>>> {
        let (ty, bits) = self.b.consts[(r & !Ref::CONST_BIT) as usize];
        let stripped = hd_mono::layout::strip_newtype(self.pool(), self.env(), ty);
        if stripped == Ty::STRING {
            let text = self.b.strings[usize::try_from(bits).expect("string constant")].clone();
            // Every empty string is the one static empty value (§23.7).
            let at = if text.is_empty() {
                crate::module::DataAddr::absolute(crate::module::EMPTY)
            } else {
                self.m.static_bytes(text.as_bytes(), 1)
            };
            self.f.mark_static(at);
            let len = u32::try_from(text.len()).expect("string constant");
            let target = self.f.target;
            let at = if at.data == crate::module::DataId::ABS {
                Ins::Op(crate::module::addr_op(
                    target,
                    I::I32Const(at.offset.cast_signed()),
                ))
            } else {
                Ins::Static(at)
            };
            // A string's length is a `usize`, as its address is.
            return Ok(vec![
                vec![at],
                vec![Ins::Op(crate::module::addr_op(
                    target,
                    I::I32Const(len.cast_signed()),
                ))],
            ]);
        }
        Ok(self
            .scalar_ops(ty, bits)?
            .into_iter()
            .map(|ops| ops.into_iter().map(Ins::Op).collect())
            .collect())
    }

    /// A constant of type `ty` other than a string, with bits `bits`, as
    /// the instructions that push each of its values. Every such constant
    /// is a literal or a count: a primitive scalar, or `void`.
    fn scalar_ops(&self, ty: Ty, bits: u64) -> StageResult<Vec<Vec<I>>> {
        let low = low_u32(bits);
        Ok(match self.vals(ty)?.first() {
            None => vec![],
            Some(Val::I32) => vec![vec![I::I32Const(low.cast_signed())]],
            Some(Val::I64) => vec![vec![I::I64Const(bits.cast_signed())]],
            // A float literal's constant holds its `f64` bits whatever
            // type the literal ends up with (`hd_check`'s literal).
            Some(Val::F32) => {
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "this is the specified f64-to-f32 literal conversion"
                )]
                let value = f64::from_bits(bits) as f32;
                vec![vec![I::F32Const(value.into())]]
            }
            Some(Val::F64) => vec![vec![I::F64Const(wasm_encoder::Ieee64::new(bits))]],
            // ruled out: a vector constant is a `Vector` instruction.
            Some(Val::V128) => {
                return Err(hd_base::NotImplemented::bug(
                    hd_base::Stage::Emit,
                    "a vector scalar",
                ));
            }
        })
    }

    /// The ownership context's layout facts, the ones the link's passes read.
    pub(super) fn cx(&self) -> &dyn hd_tir::own::OwnCx {
        self.input.own_cx
    }

    /// Instruction `i`'s locals, made on first use.
    /// Where branch `i`'s value goes: its arms write it in place when it
    /// is planned there ([`Em::place_result`]), so it is written once they
    /// run; else into its own locals.
    fn branch_value(&mut self, i: u32) -> StageResult<()> {
        if self.placed.contains_key(&i) {
            self.written.insert(i);
        } else {
            self.slot(i)?;
        }
        Ok(())
    }

    fn slot(&mut self, i: u32) -> StageResult<Vec<u32>> {
        if let Some(ls) = self.vals.get(&i) {
            return Ok(ls.clone());
        }
        let vs = self.vals(self.ty(i))?;
        let ls: Vec<u32> = vs.into_iter().map(|v| self.f.local(v)).collect();
        self.vals.insert(i, ls.clone());
        Ok(ls)
    }

    /// Coercion `i` of `a` that keeps its values: a consumed operand's
    /// locals become `i`'s, count and all, with nothing emitted; any other
    /// is copied with a count of its own. In a suspending body the operand
    /// keeps its locals, which a cancelled point's cancel block may release.
    fn same_value(&mut self, i: u32, a: u32) -> StageResult<()> {
        // A counted reference that an instance lends as a local one (a
        // generic body's `*T` to `&T`, which the passes saw consume it): the
        // local reference holds no count. A copy read's count goes at once,
        // since its place keeps the object; any other value's count is the
        // object's own, which the local reference then owns.
        if self.known_address(self.ty_of(a))? && self.local_ref(self.ty(i)) && self.take(a) {
            self.push(a)?;
            self.store(i)?;
            if self.b.tags.get(a as usize) == Some(&Tag::Read) {
                // A borrow took no count to give up.
                if !self.loans.contains(&a)
                    && let Some(&x) = self.vals.get(&i).and_then(|ls| ls.first())
                {
                    self.f.get(x);
                    self.f.helper(Helper::ReleaseKnown);
                }
            } else {
                self.owned_refs.insert(i);
            }
            return Ok(());
        }
        // A local view forwards the count an earlier view owns. A fresh
        // `&dyn` that takes a `*dyn`'s count owns that trait value too,
        // though the local reference type counts nothing (`ref.count.local`).
        let owns = !self.loans.contains(&a)
            && ((self.fat_local_ref(self.ty(i)) && self.counted(self.ty_of(a)))
                || ((self.local_ref(self.ty(i)) || self.fat_local_ref(self.ty(i)))
                    && self.owned_refs.contains(&a)));
        if self.take(a)
            && self.susp.is_none()
            && !self.vals.contains_key(&i)
            && let Some(ls) = self.vals.remove(&a)
        {
            self.vals.insert(i, ls);
            if owns {
                self.owned_refs.insert(i);
            }
            return Ok(());
        }
        let moved = self.moving.contains(&(i, a));
        if owns && moved {
            self.owned_refs.insert(i);
        }
        self.push(a)?;
        self.store(i)
    }

    /// TIR local `l`'s locals, made on first use.
    fn local(&mut self, l: u32) -> StageResult<Vec<u32>> {
        let l = l as usize;
        if let Some(ls) = self.locals.get(&l) {
            return Ok(ls.clone());
        }
        // ruled out: `indirect::params` keeps a parameter by address only
        // when its every use is a read, whole or by fields, or its whole
        // drop, and
        // `Em::frame_locals` a local only when it is stored whole once,
        // read by fields or whole and, a counted one, dropped whole;
        // `Em::mem_read`, `Em::mem_store` and `Em::mem_release` emit those
        // without its locals.
        assert!(
            !self.mem_locals.contains_key(&l),
            "a local kept in memory read as locals"
        );
        // A shared local is its cell's address (`closure.rs`).
        let vs = if self.is_cell(l) {
            vec![self.f.ptr()]
        } else {
            self.vals(self.b.local_ty[l])?
        };
        let ls: Vec<u32> = vs.into_iter().map(|v| self.f.local(v)).collect();
        self.locals.insert(l, ls.clone());
        Ok(ls)
    }

    fn open(&mut self, c: Ctl) {
        self.f.op(Instruction::Block(BlockType::Empty));
        self.ctl.push(c);
    }

    /// Widens the `i32` on the stack to `i64`, as its signedness says.
    fn extend(&mut self, signed: bool) {
        self.f.op(if signed {
            Instruction::I64ExtendI32S
        } else {
            Instruction::I64ExtendI32U
        });
    }

    /// Traps when the divisor on the stack is zero, as an `i64` when `wide`.
    fn zero_check(&mut self, wide: bool) {
        self.f.op(if wide {
            Instruction::I64Eqz
        } else {
            Instruction::I32Eqz
        });
        self.trap_if("integer-division-by-zero: division by zero");
    }

    /// Opens an `if` over the condition on the stack.
    fn open_if(&mut self) {
        self.f.op(Instruction::If(BlockType::Empty));
        self.ctl.push(Ctl::Plain);
    }

    /// Panics with `msg` when the condition on the stack holds.
    fn trap_if(&mut self, msg: &str) {
        self.f.op(Instruction::If(BlockType::Empty));
        self.panic(msg);
        self.f.op(Instruction::End);
    }

    fn close(&mut self) {
        self.ctl.pop();
        self.f.op(Instruction::End);
    }

    /// The one instruction block `blk` holds, when it holds only that and
    /// nothing branches to it.
    fn sole_item(&self, blk: u32) -> Option<u32> {
        if blk == NONE
            || self.b.tags[blk as usize] != Tag::Block
            || self.topo.label_of[blk as usize] != NONE
            || self.range(blk).is_some()
        {
            return None;
        }
        let [list, tail] = self.b.data[blk as usize];
        match self.items(list).as_slice() {
            &[k] if tail == NONE || tail == k => Some(k),
            _ => None,
        }
    }

    /// The arm block `blk` only goes to, in its match's decision.
    fn sole_to_arm(&self, blk: u32) -> Option<u32> {
        let k = self.sole_item(blk)?;
        (self.b.tags[k as usize] == Tag::ToArm).then(|| self.b.data[k as usize][0])
    }

    /// A switch on enum value `a` (#1422 step 11): `SwitchTag` `i` and
    /// the ones its `else` chains to on the same value branch once on the
    /// tag. In a match's decision, two targets that only go to arms are
    /// one `br_if`; a pair of tests plus a default uses direct branches
    /// where possible. Larger decisions use a `br_table` on the tag less the
    /// smallest case (one per window of a span wider than V8 allows,
    /// [`Em::br_tables`]), each target's block after it, its default the
    /// last `else`, or the last case where that `else` is `unreachable`
    /// (the switches cover every tag). False, emitting nothing, for two targets
    /// with other work, a suspending body's switch, or cases too sparse
    /// for a table.
    fn switch_to_arms(&mut self, i: u32, a: u32) -> StageResult<bool> {
        // Nested enums whose switches read this one's cell branch once on
        // it (#1532).
        if let Some(g) = self.cell_group(i, a)? {
            self.cell_switch(i, a, &g)?;
            return Ok(true);
        }
        let Some((chain, other)) = self.switch_chain(i, a) else {
            return Ok(false);
        };
        let cases: Vec<(u32, u32)> = chain.iter().map(|&(c, b, _)| (c, b)).collect();
        let other = other.map(|(b, _)| b);
        let targets = cases.len() + usize::from(other.is_some());
        if targets == 2 {
            return self.switch_two_arms(a, &cases, other);
        }
        if self.ordering_queries.contains_key(&a) {
            // Relations have already been captured at the comparison. A
            // decision tests those bits rather than indexing an enum tag.
            return Ok(false);
        }
        if targets < 2 {
            return Ok(false);
        }
        // The table's index: the tag less the smallest case, or a niche
        // cell less the first niche value, whose entries are the niche's
        // variants and whose default is the untagged one.
        let flat = self.enum_flat(self.ty_of(a))?;
        let Some(cell) = flat.cell() else {
            return Ok(false);
        };
        let (lo, hi) = match cell.enc {
            Enc::Direct => (
                cases.iter().map(|(c, _)| *c).min().unwrap_or(0),
                cases.iter().map(|(c, _)| *c).max().unwrap_or(0),
            ),
            Enc::Niche { first, last, .. } => (first, last),
        };
        let span = u64::from(hi - lo) + 1;
        if span > 2 * targets as u64 {
            return Ok(false);
        }
        let blocks: Vec<u32> = cases.iter().map(|(_, b)| *b).chain(other).collect();
        // A target that only goes to an arm of the match being decided is
        // that arm; any other is a block after the table.
        let m = self.deciding.last().copied();
        let direct: Vec<Option<u32>> = blocks
            .iter()
            .map(|b| m.and_then(|_| self.sole_to_arm(*b)))
            .collect();
        let coded: Vec<usize> = (0..blocks.len()).filter(|&j| direct[j].is_none()).collect();
        // ruled out: more targets than u32 counts; a switch's cases are
        // `u32` tags.
        let n = u32::try_from(coded.len()).expect("a switch's cases fit u32");
        if n > 0 {
            self.open(Ctl::Plain);
        }
        for _ in 0..n {
            self.open(Ctl::Plain);
        }
        let mut label = Vec::with_capacity(blocks.len());
        let mut code_label = 0u32;
        for arm in &direct {
            label.push(if let (Some(arm), Some(m)) = (arm, m) {
                self.depth(Ctl::Arm(m, *arm))
            } else {
                let next = code_label;
                code_label += 1;
                next
            });
        }
        // Where the last `else` is `unreachable`, no other tag reaches
        // the switch: the last case stands for the rest.
        let rest = label[blocks.len() - 1];
        // Each table entry past `lo` with its label, and the default: a
        // direct tag's cases, the rest elsewhere; or each niche value's
        // variant, the untagged one's elsewhere.
        let (entries, default): (Vec<(usize, u32)>, u32) = match cell.enc {
            Enc::Niche { untagged, .. } => {
                // Index once: a dense table has O(cases) entries, and each
                // entry must not search the case list again.
                let by_tag: HashMap<u32, u32> = cases
                    .iter()
                    .zip(&label)
                    .map(|(&(tag, _), &label)| (tag, label))
                    .collect();
                let label_of = |v: u32| by_tag.get(&v).copied().unwrap_or(rest);
                let entries = (lo..=hi)
                    .zip(0usize..)
                    .map(|(v, at)| (at, label_of(v)))
                    .collect();
                (entries, label_of(untagged))
            }
            Enc::Direct => {
                let entries = cases
                    .iter()
                    .zip(&label)
                    .map(|(&(tag, _), &l)| ((tag - lo) as usize, l))
                    .collect();
                (entries, rest)
            }
        };
        self.br_tables(
            (hi - lo) as usize + 1,
            &entries,
            default,
            |em, start, _, _| {
                em.discr_cell(a, cell)?;
                let low = match cell.enc {
                    Enc::Niche {
                        first,
                        last,
                        start: niche,
                        bytes,
                        ..
                    } => {
                        for op in crate::layout::Is::rel(niche, last - first + 1, bytes) {
                            em.f.op(op);
                        }
                        start
                    }
                    Enc::Direct => lo.wrapping_add(start),
                };
                if low != 0 {
                    em.f.u32(low);
                    em.f.op(Instruction::I32Sub);
                }
                Ok(())
            },
        )?;
        for (pos, &j) in (0u32..).zip(&coded) {
            // The block of the `pos`th target with code ends here: its
            // code follows, then the switch's end, `n - 1 - pos` out.
            self.close();
            self.block_into(blocks[j], Some(i))?;
            if !self.diverges(blocks[j]) {
                self.f.op(Instruction::Br(n - 1 - pos));
            }
        }
        if n > 0 {
            self.close();
        }
        Ok(true)
    }

    /// [`Em::switch_to_arms`] of two targets that each only go to an arm
    /// of the match being decided: the tag, one `br_if` to one arm and a
    /// `br` to the other. Case 0 against the rest tests the tag itself.
    fn switch_two_arms(
        &mut self,
        a: u32,
        cases: &[(u32, u32)],
        other: Option<u32>,
    ) -> StageResult<bool> {
        let Some(&m) = self.deciding.last() else {
            return Ok(false);
        };
        let arms: Option<Vec<u32>> = cases
            .iter()
            .map(|(_, b)| *b)
            .chain(other)
            .map(|b| self.sole_to_arm(b))
            .collect();
        let Some(arms) = arms else {
            return Ok(false);
        };
        let case = cases[0].0;
        let flat = self.enum_flat(self.ty_of(a))?;
        let (yes, no) = if self.ordering_queries.contains_key(&a) {
            self.is_variant(a, case)?;
            (arms[0], arms[1])
        } else {
            match flat.test(case) {
                // A cell of 0 for `case`: the cell itself says the other one.
                Test::Read(d, Is::Eq(0)) => {
                    self.discr_cell(a, d)?;
                    (arms[1], arms[0])
                }
                Test::Const(_) | Test::Read(..) => {
                    self.is_variant(a, case)?;
                    (arms[0], arms[1])
                }
            }
        };
        let dy = self.depth(Ctl::Arm(m, yes));
        let dn = self.depth(Ctl::Arm(m, no));
        self.f.op(Instruction::BrIf(dy));
        self.f.op(Instruction::Br(dn));
        Ok(true)
    }

    /// The branch depth of the open block `c`.
    fn depth(&self, c: Ctl) -> u32 {
        let depth = self.ctl.position(c).map(|at| self.ctl.len() - 1 - at);
        // ruled out: block_into, Match, Loop and the common exit open
        // their control target before emitting its nested branches.
        assert!(depth.is_some());
        u32::try_from(depth.as_slice()[0]).expect("depth")
    }

    /// Emits block `blk`'s instructions and stores its tail as `dest`'s
    /// value. Blocks in the list are owned by an instruction, which emits
    /// them.
    fn block_into(&mut self, blk: u32, dest: Option<u32>) -> StageResult<()> {
        if blk == NONE {
            return Ok(());
        }
        self.control(control::Task::Block(blk, dest))
    }

    fn end_block(
        &mut self,
        blk: u32,
        dest: Option<u32>,
        tail: u32,
        labelled: bool,
    ) -> StageResult<()> {
        if tail != NONE
            && let Some(d) = dest
        {
            // Every incoming edge writes the labelled block's join locals.
            // The copy after the label merges Break and fall-through values.
            self.tail_into(tail, if labelled { blk } else { d }, blk)?;
        }
        if labelled {
            self.close();
            if let Some(d) = dest {
                // A break out of the block stored its value in the
                // block's own locals; in an owned body its count moves on.
                if d != blk && self.vals.contains_key(&blk) {
                    let ls = self.slot(blk)?;
                    for l in &ls {
                        self.f.get(*l);
                    }
                    self.store(d)?;
                    self.settle_value(blk);
                }
            }
        }
        Ok(())
    }

    /// Stores value `r`, which instruction or block `user` reads, as
    /// `dest`'s, or ends the path when `r` diverges.
    fn tail_into(&mut self, r: u32, dest: u32, user: u32) -> StageResult<()> {
        // A value with no parts, such as a field-less struct, is computed
        // with no locals; a later read of `dest` pushes nothing.
        if self.vals(self.ty(dest))?.is_empty() && !self.needs_drop(self.ty(dest)) {
            self.slot(dest)?;
            return Ok(());
        }
        if self.diverges(r) {
            self.f.op(Instruction::Unreachable);
            return Ok(());
        }
        if self.placed_tail(r, dest, user)? {
            return Ok(());
        }
        // A break's value moves at its only use; a block's tail, used
        // only as the block's value, moves into it. Any other tail's count
        // is its stated `Retain` (`hd_tir::own::retains`).
        let moved = self.take_from(r, user);
        self.push(r)?;
        self.store(dest)?;
        if moved {
            self.settle_value(r);
        }
        Ok(())
    }

    /// Emits instruction `i`; the operands whose counts it took are zeroed
    /// once it has read them ([`Em::take`]).
    fn inst(&mut self, i: u32) -> StageResult<()> {
        let state = self.begin_inst(i);
        let r = self.inst_body(i);
        self.end_inst(i, state, r)
    }

    fn begin_inst(&mut self, i: u32) -> control::InstState {
        // An instruction with a source position anchors the calls it
        // writes, for a panic's frames (`crates/hd_wasm/DESIGN.md` §15.9);
        // the enclosing anchor holds again after it.
        let outer = self.f.at;
        let origin_outer = self.f.origin_at;
        if self.anchored(i) {
            // The checker's instruction, which the `check` entry the
            // anchor is resolved against numbers (`Body::anchors`).
            let at = self.b.anchor(i);
            if at != NONE {
                let (frame, outer) = self.frame_anchor(at);
                self.f.at = Some(frame);
                self.f.origin_at = Some(outer);
            }
        }
        self.emitting.push(i);
        // A count statement's reason, or the site of this instruction's glue.
        let was = self.f.reason;
        if self.f.names_counts {
            // A copy's stated `Retain` gives its read's reason.
            let copied = match self.b.tags[i as usize] {
                Tag::Retain => self.b.data[i as usize][0],
                _ => i,
            };
            self.f.reason = self
                .uses
                .copy_reasons
                .get(copied as usize)
                .copied()
                .flatten()
                .or_else(|| hd_tir::own::reason(self.b, i as usize))
                .or_else(|| glue_site(self.b.tags[i as usize]));
        }
        control::InstState {
            at: outer,
            origin_at: origin_outer,
            reason: was,
        }
    }

    fn end_inst(
        &mut self,
        i: u32,
        state: control::InstState,
        r: StageResult<()>,
    ) -> StageResult<()> {
        self.emitting.pop();
        self.f.at = state.at;
        self.f.reason = state.reason;
        self.settle(i);
        self.f.origin_at = state.origin_at;
        r
    }

    /// The anchor a call at body anchor `at` writes, and the body's own
    /// anchor it stands in: an inlined copy's instruction is an entry of
    /// the function's [`Func::inlined`] frames, whose parent is the call's.
    fn frame_anchor(&mut self, at: u32) -> (u32, u32) {
        if let Some(&known) = self.frame_of.get(&at) {
            return known;
        }
        let Some((callee, inst, call)) = self.b.inlined_frame(at) else {
            return (at, at);
        };
        let (parent, outer) = self.frame_anchor(call);
        let k = if let Some(&k) = self.frame_index.get(&(callee, inst, parent)) {
            k
        } else {
            let t = &mut self.f.inlined;
            t.push(((self.input.path)(callee), inst, parent));
            // ruled out: a function adds at most one frame per anchored
            // instruction, and a body's instructions are numbered by u32.
            let k = u32::try_from(t.len() - 1).expect("frames");
            self.frame_index.insert((callee, inst, parent), k);
            k
        };
        let answer = (hd_tir::ir::INLINED | k, outer);
        self.frame_of.insert(at, answer);
        answer
    }

    /// Whether instruction `i` has a source position, so it anchors calls.
    fn anchored(&self, i: u32) -> bool {
        self.b
            .syn
            .get(i as usize)
            .is_some_and(|n| *n != hd_base::NodeIdx::NONE)
    }

    fn inst_body(&mut self, i: u32) -> StageResult<()> {
        let [a, bw] = self.b.data[i as usize];
        self.borrow_access(i)?;
        if self.calls.contains_key(&i)
            || matches!(self.b.tags[i as usize], Tag::CallValue | Tag::DefaultCall)
        {
            self.inst_call(i, a, bw)?;
        } else {
            self.inst_tag(i, a, bw)?;
        }
        // A read that took another path leaves the loaded pointer unused.
        self.lent_read = None;
        Ok(())
    }

    /// Emits an instruction that may be an ordinary call while keeping
    /// its temporary argument loans out of non-call emitter frames.
    #[inline(never)]
    fn inst_call(&mut self, i: u32, a: u32, bw: u32) -> StageResult<()> {
        self.inst_tag(i, a, bw)?;
        Ok(())
    }

    fn inst_tag(&mut self, i: u32, a: u32, bw: u32) -> StageResult<()> {
        match self.b.tags[i as usize] {
            Tag::Read | Tag::Store if let Some(p) = self.b.ptr_target(i as usize) => {
                self.ptr_place(i, p)?;
            }
            // A plain local read, `Read [$l]`.
            Tag::Read if let Some(l) = self.b.local_read(i as usize) => {
                self.local_read(i, l)?;
            }
            // A move of a whole value, `Read move [%v]`: its count, and
            // zeros left in its locals.
            Tag::Read
                if bw == hd_tir::ir::ReadMode::Move as u32
                    && let Some(r) = self.b.value_read(i as usize) =>
            {
                // Its `Empty` zeroes the value (`Em::empty_place`).
                self.push(r)?;
                self.store(i)?;
            }
            // A move of a part of a local or a value laid out in its
            // locals; any other part is read as a copy below, and the
            // root's drop releases the rest.
            Tag::Read if bw == hd_tir::ir::ReadMode::Move as u32 && self.own_move_part(i)? => {}
            // A plain read of a top-level binding, `Read [@g]`.
            Tag::Read if let Some(def) = self.b.global_read(i as usize) => {
                self.global_read(i, def)?;
            }
            // A projection read: a field, a tuple element or a payload
            // field of a value.
            Tag::Read if let Some((base, p)) = self.projection(i as usize) => {
                self.projection_read(i, base, p)?;
            }
            // A copy of a whole value, `Read copy [%v]`, which the
            // ownership passes write for a consumer of a value used more
            // than once: one count more.
            Tag::Read if let Some(r) = self.b.value_read(i as usize) => {
                self.push(r)?;
                self.store(i)?;
            }
            // The ownership passes' statements (`count.rs`).
            // A lowered body's counts are its own (`Phase::Lowered`).
            Tag::Retain | Tag::Release if self.b.phase == hd_tir::ir::Phase::Lowered => {
                self.lowered_count(i, a, self.b.tags[i as usize] == Tag::Retain)?;
            }
            Tag::Retain => {
                if CountInfo::read(self.b, i as usize).is_some_and(|c| c.at == CountAt::Value) {
                    self.own_retain(a)?;
                }
            }
            // A cancel block's release of a value (`Body::cancel`), which
            // only its point's cancellation branch lowers. A boundary
            // release, which a loop's entry-test prefix also passes here,
            // lowers at its named entry, exit or operation.
            Tag::Release => {
                let info = CountInfo::read(self.b, i as usize);
                if let Some(c) = info.filter(|c| c.at == CountAt::Value) {
                    self.because(Reason::from_word(c.reason), |em| em.release_value(a))?;
                }
            }
            Tag::LoanBegin => self.loan_begin(i),
            Tag::LoanClose => self.loan_close(i),
            // The counter it names is read where the loan code needs it.
            Tag::OwnLoans => {}
            Tag::LoanEnd => {
                self.own_loan_end(i);
            }
            Tag::Drop => {
                if !self.provider_transferred_drop(i) {
                    self.own_drop(i)?;
                }
            }
            Tag::FlagSet | Tag::FlagClear => self.flag_statement(i)?,
            Tag::Box => self.box_statement(i)?,
            // Places (`emit/refs.rs`).
            Tag::Ref => self.place_ref(i)?,
            Tag::Read => self.place_read(i)?,
            Tag::Store => self.place_store(i)?,
            // The address form is the trait value its block makes.
            Tag::RefDyn => {
                self.block_into(a, Some(i))?;
                if a != NONE {
                    self.own_dyn_value(i, self.b.data[a as usize][1], a);
                }
            }
            Tag::RefIdentity => self.ref_identity(i, a)?,
            // Boolean negation is pure; its operands were already emitted.
            Tag::Prim
                if PrimOp::from_u32(a) == Some(PrimOp::Not)
                    && self.no_thread_value(i).is_some() => {}
            Tag::Prim => self.prim(i, a, bw)?,
            Tag::Vector => self.vector(i, a, bw)?,
            Tag::And | Tag::Or => {
                let or = self.b.tags[i as usize] == Tag::Or;
                if let Some(left) = self.no_thread_value(a) {
                    // The left operand's effects already ran. Emit the
                    // right block only when short-circuiting reaches it.
                    // Otherwise this result is a known literal at its uses.
                    if left != or {
                        self.block_into(bw, Some(i))?;
                    }
                } else {
                    let r = self.slot(i)?[0];
                    self.push(a)?;
                    if or {
                        self.f.op(Instruction::I32Eqz);
                    }
                    self.resume_branch(i, bw);
                    self.open_if();
                    if self.guard_value(a) != Some(or) {
                        self.block_into(bw, Some(i))?;
                    }
                    self.f.op(Instruction::Else);
                    self.f.i32(i32::from(or));
                    self.f.set(r);
                    self.close();
                }
            }
            Tag::Call => {
                let start = self.f.body.len();
                self.call(i, a, bw)?;
                self.mark_tail(i, start);
            }
            Tag::DefaultCall => self.default_call(i, bw)?,
            Tag::Coerce => {
                let kind = self.rec(bw).first().copied().unwrap_or(NONE);
                match kind {
                    k if k == Coercion::Never as u32 => {
                        self.f.op(Instruction::Unreachable);
                        self.slot(i)?;
                    }
                    k if [
                        Coercion::Weaken,
                        Coercion::Variance,
                        Coercion::RowSubsume,
                        Coercion::SuspendFnToCtor,
                        Coercion::Identity,
                    ]
                    .iter()
                    .any(|c| *c as u32 == k) =>
                    {
                        // ruled out: a change of layout. Checking refuses
                        // a variance conversion that changes a
                        // representation (`types.variance.no-insertion`,
                        // `variance-representation-change`); `Weaken` drops
                        // a `mut`, `RowSubsume` and `SuspendFnToCtor` change
                        // only a function type, which is always a code and
                        // an environment address (`layout::mem`), and
                        // `Identity` changes nothing.
                        // A function value's code looks its row up in the
                        // context its caller passes, so a row that changes
                        // changes nothing (`ctx.rs`). The value is the
                        // operand's, which it consumes: it takes the
                        // operand's count, or none of a borrow.
                        self.same_value(i, a)?;
                    }
                    k if k == Coercion::RowAdapt as u32 => self.row_adapt(i, a)?,
                    k if k == Coercion::ClosureToFn as u32 => self.closure_to_fn(i, a)?,
                    k if k == Coercion::WrapSome as u32 => {
                        self.new_variant(i, 1, &[value::Src::Ref(a)])?;
                    }
                    k if [Coercion::Supertrait, Coercion::RefToTraitValue]
                        .iter()
                        .any(|c| *c as u32 == k) =>
                    {
                        self.trait_value(i, a)?;
                    }
                    k if k == Coercion::RefAsProvider as u32 => self.ref_as_provider(i, a)?,
                    k => {
                        // ruled out: body::coerce and dynref emit only the
                        // handled kinds, including reference-based Any conversions.
                        // ProviderAsRef reads back the provider reference.
                        assert_eq!(k, Coercion::ProviderAsRef as u32);
                        self.same_value(i, a)?;
                        self.own_dyn_value(i, a, i);
                    }
                }
            }
            Tag::ProviderGet => {
                let key = Ty(self.rec(a).first().copied().unwrap_or(NONE));
                let [d, v] = self.provider(key);
                self.f.get(d);
                self.f.get(v);
                // The `&dyn` a `$.use` makes of the caller-held provider
                // borrows it.
                if hd_tir::own::provider_view(self.b, i as usize, |t| self.fat_local_ref(t))
                    .is_some()
                {
                    self.loans.insert(i);
                }
                self.store(i)?;
            }
            Tag::If => self.control(control::Task::If(i))?,
            Tag::Loop => {
                self.slot(i)?;
                self.open(Ctl::Brk(i));
                self.f.op(Instruction::Loop(BlockType::Empty));
                self.ctl.push(Ctl::Cont(i));
                self.loops += 1;
                self.block_into(a, None)?;
                self.loops -= 1;
                self.f.op(Instruction::Br(0));
                self.close();
                self.close();
            }
            Tag::Break | Tag::Continue => {
                // A `Label` operand is one of the body's labels.
                let target = self.b.label_inst[a as usize];
                if self.b.tags[i as usize] == Tag::Break {
                    if bw != NONE {
                        self.tail_into(bw, target, i)?;
                    }
                    self.settle(i);
                    let d = self.depth(Ctl::Brk(target));
                    self.f.op(Instruction::Br(d));
                } else {
                    let d = self.depth(Ctl::Cont(target));
                    self.f.op(Instruction::Br(d));
                }
            }
            Tag::Return if bw == hd_tir::ir::return_word::CANCELLED => self.leave_cancelled(i),
            Tag::Return => {
                if a != NONE && self.diverges(a) {
                    self.f.op(Instruction::Unreachable);
                    return Ok(());
                }
                self.ret_value(i, a, bw == hd_tir::ir::return_word::BORROWED)?;
            }
            Tag::Unreachable => self.f.op(Instruction::Unreachable),
            Tag::Scope => {
                if !self.placed.contains_key(&i) {
                    self.slot(i)?;
                }
                self.open(Ctl::Plain);
                // A cleanup suite (`own::scopes`). One that holds a bang
                // call runs under the driver
                // (flow.using.async.not-forbidden), its points shielded
                // (flow.using.async.cancel.shielded), though its calls may
                // all complete at once (#2419); one that holds none is a
                // forbidden context (`req.drive.block-on.indirect`).
                let suite = self.b.is_suite(i);
                let shield = u32::from(suite && self.bangs.contains(&i));
                let forbid = i32::from(suite) - i32::from(shield != 0);
                self.shield += shield;
                self.forbid_by(forbid);
                let r = self.block_into(a, Some(i));
                self.shield -= shield;
                self.forbid_by(-forbid);
                r?;
                self.close();
                if self.placed.contains_key(&i) {
                    self.written.insert(i);
                }
            }
            Tag::Match if self.match_value(i)? => {}
            Tag::Match => {
                let blocks = self.rec(bw);
                let n = u32::try_from(blocks.len() - 1).expect("arms");
                self.branch_value(i)?;
                self.open(Ctl::Brk(i));
                for k in (0..n).rev() {
                    self.open(Ctl::Arm(i, k));
                }
                self.resume_arms(i, &blocks[1..]);
                self.deciding.push(i);
                self.block_into(blocks[0], None)?;
                self.deciding.pop();
                self.f.op(Instruction::Unreachable);
                for arm in &blocks[1..] {
                    self.close();
                    self.block_into(*arm, Some(i))?;
                    let d = self.depth(Ctl::Brk(i));
                    self.f.op(Instruction::Br(d));
                }
                self.close();
            }
            Tag::ToArm => {
                // A `ToArm` sits in its match's decision block.
                let m = *self.deciding.last().expect("a match decision");
                let d = self.depth(Ctl::Arm(m, a));
                self.f.op(Instruction::Br(d));
            }
            Tag::SwitchTag if self.switch_to_arms(i, a)? => {}
            Tag::SwitchInt if self.switch_int_table(i, a)? => {}
            Tag::SwitchTag | Tag::SwitchInt => {
                // Explicit cases precede one default: a scalar switch
                // of one case, or of other than its first cases in order,
                // and an enum decision no table answers.
                let r = self.rec(bw);
                let pairs = r.len() / 2;
                for pair in r[..pairs * 2].as_chunks::<2>().0 {
                    let (case, then) = (pair[0], pair[1]);
                    if self.b.tags[i as usize] == Tag::SwitchTag {
                        self.is_variant(a, case)?;
                    } else {
                        // A Wasm64 `usize` switches as an `i64`.
                        let v = self.vals(self.ty(a))?.first().copied().unwrap_or(Val::I32);
                        self.comp(a, 0)?;
                        self.f.int_const(v, u64::from(case));
                        self.f.op(if v == Val::I64 {
                            Instruction::I64Eq
                        } else {
                            Instruction::I32Eq
                        });
                    }
                    self.resume_branch(i, then);
                    self.open_if();
                    self.block_into(then, Some(i))?;
                    self.f.op(Instruction::Else);
                }
                if let Some(&other) = r.last().filter(|&&other| other != NONE) {
                    self.block_into(other, Some(i))?;
                } else {
                    self.f.op(Instruction::Unreachable);
                }
                for _ in 0..pairs {
                    self.close();
                }
            }
            Tag::NewVariant => {
                let payload: Vec<value::Src> =
                    self.rec(bw).into_iter().map(value::Src::Ref).collect();
                self.new_variant(i, a, &payload)?;
            }
            Tag::Intrinsic => {
                let op = IntrinsicOp::from_u32(a);
                // ruled out: ir::verify rejects an unknown kernel word.
                assert!(op.is_some());
                // TagMap decodes its own plan: cloning the entire encoded
                // table here would allocate a redundant operand vector.
                let args = if op == Some(IntrinsicOp::TagMap) {
                    Vec::new()
                } else {
                    self.rec(bw)
                };
                match op.as_slice()[0] {
                    IntrinsicOp::TagMap => self.tag_map(i)?,
                    IntrinsicOp::StrConcat => self.concat(i, &args)?,
                    IntrinsicOp::StrIndex => {
                        self.str_at(i, args[0], args[1], !IntrinsicOp::in_range(a))?;
                    }
                    IntrinsicOp::StrEq => {
                        if !self.short_literal_eq(i, args[0], args[1])? {
                            self.push(args[0])?;
                            self.push(args[1])?;
                            self.f.helper(Helper::StrEq);
                            self.store(i)?;
                        }
                    }
                    // A constant where it is used ([`Em::param_owned`]).
                    // Read where it is used ([`Em::push`]).
                    IntrinsicOp::ParamOwned | IntrinsicOp::CellFlag => {}
                    IntrinsicOp::Empty => {
                        // The move it follows, past that move's counts.
                        let (blk, pos) = (self.topo.blk[i as usize], self.topo.pos[i as usize]);
                        let list = self.rec(self.b.data[blk as usize][0]);
                        let read = list[..pos as usize].iter().rev().copied().find(|&m| {
                            !matches!(self.b.tags[m as usize], Tag::Retain | Tag::Release)
                        });
                        self.empty_place(self.b.data[read.unwrap_or(i) as usize][0])?;
                    }
                    IntrinsicOp::Item => {
                        // ruled out: call::emit_call emits Tag::Call
                        // for named intrinsics, collected as call targets.
                        assert_ne!(op, Some(IntrinsicOp::Item));
                    }
                }
            }
            Tag::NewStruct if self.placed.contains_key(&i) => {
                let fields = self.rec(bw);
                self.write_in_place(i, &fields)?;
            }
            Tag::NewTuple if self.placed.contains_key(&i) => {
                let members = self.rec(bw);
                self.write_in_place(i, &members)?;
            }
            Tag::NewStruct => self.new_data(i, bw)?,
            Tag::NewTuple => {
                // The rest list, if any, is the last member.
                let mut members = self.rec(bw);
                if a != NONE {
                    members.push(a);
                }
                let tys = crate::layout::tuple_members(
                    self.pool(),
                    crate::layout::strip_newtype(self.pool(), self.env(), self.ty(i)),
                );
                self.new_in_locals(i, &members, &tys)?;
            }
            Tag::Is => self.is(i, a, bw)?,
            Tag::Closure => self.closure(i)?,
            Tag::ItemRef => {
                let Some(Target::Closure(key)) = self.calls.get(&i).cloned() else {
                    unreachable!("collection records each reference's adapter");
                };
                let k = self.m.fn_object(Sym::Inst(key));
                self.f.push(crate::module::Ins::VTable(k));
                self.store(i)?;
            }
            Tag::CallValue => {
                let start = self.f.body.len();
                let args = self.b.call_args(i as usize).to_vec();
                self.call_value(i, a, &args)?;
                self.mark_tail(i, start);
            }
            Tag::Await | Tag::AwaitValue | Tag::AwaitAll => {
                match susp::ready_callee(self.input, self.calls, self.b, i) {
                    Some(t) => self.await_ready(i, t.key, t.item, t.args)?,
                    None if susp::ready_slot(self.input, self.calls, self.b, i) => {
                        self.await_ready_slot(i, a)?;
                    }
                    None => self.point(i, a, bw)?,
                }
            }
            Tag::With => self.with(i, a, bw)?,
            Tag::ContextNew => self.context_new(i, a)?,
            // The condition block's instructions, then its `bool` tail.
            Tag::Guard => {
                let r = self.rec(bw);
                let c = self.f.local(Val::I32);
                self.entered(a, |em| {
                    // Conditions own temporaries like every other block:
                    // resume at the pending statement and run its drops.
                    em.block_into(a, Some(a))?;
                    em.push(a)?;
                    em.f.set(c);
                    Ok(())
                })?;
                self.f.get(c);
                self.resume_branch(i, r[0]);
                self.open_if();
                self.block_into(r[0], None)?;
                self.f.op(Instruction::Else);
                self.block_into(r[1], None)?;
                self.close();
            }
            tag => {
                // ruled out: checked TIR has no Hole/Poison or remaining
                // FlagSet/FlagClear producer. items excludes structural Block instructions;
                // lower a block through its owner even if passed directly.
                // CopyStruct expands before ownership: checked updates target
                // structs and aggregate sources are instruction values, while
                // the constant column holds only scalars/strings/unit.
                assert_eq!(tag, Tag::Block);
                self.block_into(i, None)?;
            }
        }
        Ok(())
    }

    /// `Read [$l]` `i`: local `l`'s values, from its cell or its Wasm
    /// locals, as the read's mode says ([`Em::own_local_read`]).
    fn local_read(&mut self, i: u32, l: hd_base::LocalId) -> StageResult<()> {
        // A whole read of a local kept in memory (`indirect.rs`).
        if self.mem_read(i)? {
            return Ok(());
        }
        self.own_local_read(i, l)
    }

    /// Projection read `i` of `base` ([`shape::Projected`]): a struct's or
    /// newtype's field, a tuple's element, or a field of a payload.
    fn projection_read(&mut self, i: u32, base: u32, p: shape::Projected) -> StageResult<()> {
        use hd_tir::ir::Step;
        // `Em::projected` read `p` off this step.
        match (p, self.b.read_step(i as usize).map(|(_, s)| s)) {
            (shape::Projected::Field, Some(Step::Field(k))) => self.field(i, base, k),
            (shape::Projected::Element, Some(Step::Field(k))) => self.tuple_get(i, base, k),
            (shape::Projected::Payload, Some(Step::Variant(v, k))) => self.payload(i, base, v, k),
            _ => unreachable!("a projection read's step"),
        }
    }

    /// `Read [@def]` `i`: the binding's static slot when a reference
    /// refers to it, else its Wasm globals.
    fn global_read(&mut self, i: u32, def: DefId) -> StageResult<()> {
        if let Some(at) = self.def_slot(def) {
            return self.slot_get(i, at);
        }
        let h = self.def_hash(def);
        // cost: the same scalar load sequence, retaining storage ids.
        for (k, v) in (0u32..=u32::MAX).zip(self.vals(self.ty(i))?) {
            self.f.global_get(Global::Storage(h, k, v));
        }
        self.store(i)
    }

    /// The storage hash of top-level binding `def`, named for development
    /// tools when they track origins.
    fn def_hash(&mut self, def: DefId) -> hd_base::Hash128 {
        let h = self.env().path_hash(def);
        if self.m.track_origins {
            let path = (self.input.path)(def);
            self.m.edit(Edit::StorageName(h, path, false));
        }
        h
    }

    /// Marks the code of call `i`, which began at `start`, a tail call
    /// when the IR marked it (`Body::tail_calls`): its last call, of an
    /// instance or through the table. A state machine's calls stay plain.
    /// The link decides whether it jumps (`crate::tail`).
    fn mark_tail(&mut self, i: u32, start: usize) {
        if self.susp.is_some() || self.b.tail_calls.binary_search(&i).is_err() {
            return;
        }
        let Some(k) = (start..self.f.body.len()).rev().find(|&k| {
            matches!(
                self.f.body[k],
                Ins::Call(..) | Ins::Count(..) | Ins::CallIndirect(..)
            )
        }) else {
            return;
        };
        let instance = match self.f.body[k] {
            Ins::Call(id, _) => matches!(&*self.f.symbol(id), Sym::Inst(_)),
            Ins::Count(..) => false,
            _ => true,
        };
        if let Ins::Call(_, site) | Ins::CallIndirect(_, site) = &mut self.f.body[k]
            && instance
        {
            site.tail = true;
        }
    }

    /// `$.with(K=v, ...):` (`req.with.*`): each pair's evaluated value is
    /// the nearest provider of its key inside the trailing block. The
    /// enclosing bindings are restored after emitting that block.
    fn with(&mut self, i: u32, rec: u32, body: u32) -> StageResult<()> {
        let pairs = self.rec(rec);
        let mut pushed = 0;
        for (operand, c) in (0_u32..).zip(pairs.chunks(2)) {
            let key = Ty(c[0]);
            // A spread context's providers, key by key.
            if matches!(self.pool().get(key), TyData::Context(_)) {
                pushed += self.push_context(c[1], key)?;
                continue;
            }
            // Else a trait (`hd_check`'s `key_node`, `unknown-trait`).
            let ls = [self.f.local(self.f.ptr()), self.f.local(self.f.ptr())];
            for (k, l) in ls.iter().enumerate() {
                self.comp(c[1], k)?;
                self.f.set(*l);
            }
            if self
                .operation_count(i, Tag::Release, CountPart::Operand(operand))
                .is_some()
                && let Some(&call) = self.provider_transfer_calls.get(&(i, operand))
            {
                self.provider_owners.insert(ls, (c[1], call));
            }
            self.providers.push((key, ls));
            pushed += 1;
        }
        self.slot(i)?;
        self.open(Ctl::Plain);
        let r = self.block_into(body, Some(i));
        self.close();
        self.providers.truncate(self.providers.len() - pushed);
        r
    }

    /// The direct cold call and its fused fresh start have one ABI.
    /// A resumed child ignores its parameter operands.
    fn push_cold_args(
        &mut self,
        i: u32,
        args: &[u32],
        item: DefId,
        targs: TyList,
        child: Option<u32>,
    ) -> StageResult<()> {
        let params = self.env().params(item).unwrap_or_default();
        // ruled out: direct check_args fills every declared parameter,
        // including defaults and the separate fields of a tuple spread,
        // and a vararg collects into its one parameter. Unknown tuple
        // arity uses CallValue and its borrowed ABI.
        assert_eq!(params.len(), args.len(), "a direct cold call's arguments");
        for (operand, (&r, ty)) in (0_u32..).zip(args.iter().zip(params)) {
            let ty = subst(self.pool(), self.env(), item, targs, ty);
            let transfers = self.env().cold_transfers(item, ty);
            self.push_cold_operand(i, operand, r, transfers, child)?;
        }
        Ok(())
    }

    fn push_cold_operand(
        &mut self,
        i: u32,
        operand: u32,
        r: u32,
        transfers: bool,
        child: Option<u32>,
    ) -> StageResult<()> {
        if transfers {
            if self.take(r) || Ref(r).as_inst().is_none() || !self.cx().tracked(self.ty_of(r)) {
                self.push(r)?;
            } else {
                // ruled out: ownership states a copy for every counted
                // cold operand that cannot move at this call.
                let reason = self.operation_count(i, Tag::Retain, CountPart::Operand(operand));
                assert!(reason.is_some(), "a cold operand copy must be stated");
                self.because(reason.as_slice()[0], |em| em.push_cold_copy(r, child))?;
            }
        } else if crate::layout::holds_drop(self.pool(), self.env(), self.ty_of(r)) {
            let src = self.consumed(r)?;
            self.push_src(&src)?;
        } else {
            self.push(r)?;
        }
        Ok(())
    }

    fn push_cold_copy(&mut self, r: u32, child: Option<u32>) -> StageResult<()> {
        let Some(child) = child else {
            let copy = self.retain_ref(r)?;
            return self.push_src(&copy);
        };
        let locals: Vec<_> = self
            .vals(self.ty_of(r))?
            .into_iter()
            .map(|v| self.f.local(v))
            .collect();
        self.f.get(child);
        self.f.op(Instruction::I32Eqz);
        self.f.op(Instruction::If(BlockType::Empty));
        let copy = self.retain_ref(r)?;
        self.push_src(&copy)?;
        for &l in locals.iter().rev() {
            self.f.set(l);
        }
        self.f.op(Instruction::End);
        for l in locals {
            self.f.get(l);
        }
        Ok(())
    }

    /// The parameter types of plain callee `item` at `args`, instance
    /// `key`, by which it takes its arguments (`layout::Pass`).
    /// Suspending calls use their separate cold convention.
    pub(super) fn param_tys(
        &self,
        key: hd_base::Hash128,
        item: DefId,
        args: TyList,
    ) -> Option<Vec<Ty>> {
        if self.env().suspends(item) {
            return None;
        }
        Some(callee_params(self.input, self.m, key, item, args))
    }

    /// How an instance that receives the parameters in `lends` lent (a
    /// call's `CallTarget::lends`) takes its parameter `k`, of type `t`:
    /// [`Em::pass`], but borrowed where it is lent.
    pub(super) fn pass_at(&self, lends: u64, k: usize, t: Ty) -> Pass {
        let mode = self.env().parameter_mode(t, false).with_lends(lends, k);
        crate::layout::pass_mode(self.pool(), self.env(), true, t, mode)
    }

    /// None selects a function-value input; Some selects a declaration
    /// and its release-summary lending mask.
    fn argument_pass(&self, lends: Option<u64>, k: usize, t: Ty) -> Pass {
        match lends {
            Some(lends) => self.pass_at(lends, k, t),
            None => crate::layout::pass_mode(
                self.pool(),
                self.env(),
                true,
                t,
                self.env().function_input(t).mode,
            ),
        }
    }

    /// Pushes a call's arguments `args` for a callee with parameters of
    /// types `params` (`None`: the borrowed cold convention, with
    /// existing Drop transfers). Each argument the callee owns
    /// moves in at its only use ([`Em::take`]) or takes a count of its own;
    /// a borrowed one is lent. Arguments spread from a tuple do not line up
    /// with the parameters one to one: each owned parameter's values then
    /// take a count, wherever they come from.
    /// Pushes argument `k`, `r`, of call `i` for parameter type `t`.
    pub(super) fn push_arg(
        &mut self,
        i: u32,
        k: u32,
        r: u32,
        t: Ty,
        lends: Option<u64>,
    ) -> StageResult<()> {
        match self.arg_src(i, k, r, t, lends)? {
            Some(s) => self.push_src(&s),
            None => self.push(r),
        }
    }

    /// Argument `k`, `r`, of call `i` as the callee takes it: for an owned
    /// parameter, moved in or a copy with counts of its own; none for a
    /// borrowed one, which passes `r` as it is.
    pub(super) fn arg_src(
        &mut self,
        i: u32,
        k: u32,
        r: u32,
        t: Ty,
        lends: Option<u64>,
    ) -> StageResult<Option<value::Src>> {
        // A local function's default call lends the earlier arguments its
        // closure views (`fn.default.earlier-borrows`).
        let lent = self.b.lends_arg(i as usize, k);
        if lent || !matches!(self.argument_pass(lends, k as usize, t), Pass::Owned) {
            return Ok(None);
        }
        let s = if let Some(reason) = self.operation_count(i, Tag::Retain, CountPart::Operand(k)) {
            // A stated borrowed read has no count to move;
            // this owned ABI parameter takes its copy.
            self.because(reason, |em| em.retain_ref(r))?
        } else {
            self.consumed(r)?
        };
        Ok(Some(s))
    }

    /// `first` resolves the crossing helper's leading `u64`; every other
    /// argument retains its original ABI index and ownership operation.
    pub(super) fn push_args(
        &mut self,
        i: u32,
        args: &[u32],
        params: Option<&[Ty]>,
        lends: Option<u64>,
        first: Option<u64>,
    ) -> StageResult<()> {
        let offset = u32::from(first.is_some());
        if let Some(bits) = first {
            self.f.op(Instruction::I64Const(bits.cast_signed()));
        }
        // ruled out: only CrossingNumber supplies `first`; its declared
        // leading u64 is one scalar argument and one scalar parameter.
        let args = &args[offset as usize..];
        let params = params.map(|params| &params[offset as usize..]);
        let Some(params) = params else {
            for r in args {
                if crate::layout::holds_drop(self.pool(), self.env(), self.ty_of(*r)) {
                    let src = self.consumed(*r)?;
                    self.push_src(&src)?;
                } else {
                    self.push(*r)?;
                }
            }
            return Ok(());
        };
        if params.len() == args.len() {
            // cost: retain original u32 ordinals in the existing argument walk.
            for (k, (r, t)) in (offset..=u32::MAX).zip(args.iter().zip(params)) {
                self.push_arg(i, k, *r, *t, lends)?;
            }
            return Ok(());
        }
        // ruled out: a per-component retain for a spread. Function inputs
        // that Copy borrow; an owning spread transfers native components
        // and own::arguments states its borrowed count-carrier release.
        // Direct/default calls already have one argument per parameter.
        let mut given = 0;
        for r in args {
            given += self.vals(self.ty_of(*r))?.len();
        }
        let mut wanted = 0;
        for t in params {
            wanted += self.vals(*t)?.len();
        }
        // ruled out: check_args rejects missing/surplus spread components.
        assert_eq!(
            wanted,
            given,
            "{} %{i}: params={params:?}, args={args:?}",
            (self.input.path)(self.b.item)
        );
        for r in args {
            self.push(*r)?;
        }
        Ok(())
    }

    /// Stores a call's results as `i`'s, or ends the path when its result
    /// is `never`.
    fn call_results(&mut self, i: u32, ret: Ty) -> StageResult<()> {
        // ruled out: mono::Cx::classify erases only representation-equal
        // arguments; each call result retains its concrete ABI layout.
        assert_eq!(self.vals(ret)?, self.vals(self.ty(i))?);
        if self.pool().get(self.ty(i)) == TyData::Never {
            self.f.op(Instruction::Unreachable);
            return Ok(());
        }
        // A function returns its result with a count for the caller. One
        // the checker typed as a local reference (`ref.convert.lend`, as
        // `let r: &mut T = make()`) owns the object that count keeps; a
        // `&dyn` owns the trait value.
        if self.known_address(ret)? && self.local_ref(self.ty(i))
            || self.counted(ret) && self.fat_local_ref(self.ty(i))
        {
            self.owned_refs.insert(i);
        }
        self.store(i)
    }

    /// Call `i` of instance `ct` at `args`.
    fn call_instance(
        &mut self,
        i: u32,
        ct: &hd_mono::CallTarget,
        args: &[u32],
        first: Option<u64>,
    ) -> StageResult<()> {
        let suspends = self.env().suspends(ct.item);
        if suspends && let Some(on) = crate::drive::block_on_of(self.b, &self.topo, self.calls, i) {
            return self.call_known_drive(i, ct, args, on);
        }
        let mut worker = None;
        let mut dest = None;
        if suspends {
            self.push_cold_args(i, args, ct.item, ct.args, None)?;
        } else {
            let params = self.param_tys(ct.key, ct.item, ct.args);
            let lends = ct.lends | promote::promoted_params(self.input, self.m, ct.key);
            let abi = self.worker_abi(ct.key, args.len(), params.as_deref());
            if let (Some(abi), Some(params)) = (abi, params.as_deref()) {
                // The result's block, reserved before the arguments' so
                // the two give back in order.
                dest = abi.ret.as_ref().map(|mem| self.result_dest(i, mem));
                worker = Some(self.push_worker_args(i, args, params, lends, &abi.params)?);
            } else {
                self.push_args(i, args, params.as_deref(), Some(lends), first)?;
            }
        }
        let c = self.push_call_providers(i, ct.item, ct.args)?;
        if let Some(d) = &dest {
            self.push_dest(d);
        }
        // A frame that only awaits in this body, whose
        // reference arguments' locals outlive it, takes no
        // count of their objects (#1355).
        let lent = suspends
            && args.iter().any(|&v| {
                self.b.tags.get(v as usize) == Some(&Tag::Ref)
                    && self.b.data[v as usize][1] & hd_tir::ir::ref_word::LENT != 0
            });
        self.f.call(if lent {
            Sym::Part(ct.key, Part::Lent)
        } else if worker.is_some() {
            Sym::Part(ct.key, Part::Indirect)
        } else {
            Sym::Inst(ct.key)
        });
        if let Some(block) = worker {
            self.release_block(block);
        }
        let written = dest.is_some_and(|d| self.dest_written(i, d));
        self.release_kept(i, args);
        if written {
            self.release_call_ctx(i, c);
            return Ok(());
        }
        // A suspending callee called cold returns its frame.
        let ret = if suspends { self.ty(i) } else { ct.ret };
        self.call_results(i, ret)?;
        self.release_call_ctx(i, c);
        Ok(())
    }

    fn call(&mut self, i: u32, a: u32, _bw: u32) -> StageResult<()> {
        let args = self.b.call_args(i as usize).to_vec();
        let target = self.calls.get(&i).cloned();
        match target {
            Some(Target::CrossingNumber { call, number }) => {
                self.call_instance(i, &call, &args, Some(number))
            }
            Some(Target::Call(ct)) => match &ct.kind {
                TargetKind::Instance => self.call_instance(i, &ct, &args, None),
                TargetKind::Intrinsic(key) if key == "type_id_of" => self.type_id_of(i, ct.args),
                TargetKind::Intrinsic(key)
                    if matches!(
                        key.as_str(),
                        "downcast_ref" | "downcast_mut" | "downcast_ref_proven"
                    ) =>
                {
                    self.downcast(i, ct.args, args[0], key == "downcast_ref_proven")
                }
                TargetKind::Intrinsic(key) if matches!(key.as_str(), "ptr_ref" | "ptr_mut") => {
                    self.ptr_ref(i, &args)
                }
                TargetKind::Intrinsic(key) if key.starts_with("ptr_") => {
                    self.ptr(i, key, ct.args, &args)
                }
                TargetKind::Intrinsic(key) => self.intrinsic(i, key, &args),
                TargetKind::Builtin {
                    self_ty,
                    op: Some(op),
                } => self.builtin(i, ct.item, *op, *self_ty, &args),
                // ruled out: checked primitive declarations carry an operation in
                // CallAttrs, which mono threads into their builtin call target.
                TargetKind::Builtin { op: None, .. } => Err(hd_base::NotImplemented::bug(
                    hd_base::Stage::Emit,
                    "a builtin call without a declared operation",
                )),
            },
            target => {
                // ruled out: mono::Cx::scan records every direct/trait call
                // as Call or Dyn (map specializations are handled above).
                assert!(matches!(target, Some(Target::Dyn)));
                self.call_dyn(i, a, &args)
            }
        }
    }

    /// A trait method call at a trait-value receiver `args[0]`: an
    /// indirect call through the slot of the receiver's vtable that the
    /// method's position in the trait names.
    fn call_dyn(&mut self, i: u32, a: u32, args: &[u32]) -> StageResult<()> {
        let ty = self.ty(i);
        if let Some(on) = self.drive_target(i, a) {
            return self.call_drive(i, a, args, on);
        }
        self.push_dyn(i, a, args, Some(ty), None)?;
        self.call_results(i, ty)?;
        // A method that returns a `*dyn` gives its count to the caller; one
        // the checker typed as a `&dyn` owns that trait value, as a direct
        // call's does ([`Em::call_results`]).
        if self.fat_local_ref(ty)
            && let Some(Callee::TraitMethod { method, .. }) = Callee::from_words(self.b.record(a))
            && let Some(ret) = self.env().ret(method)
            && matches!(
                self.kind(ret),
                crate::layout::Kind::Ref {
                    fat: true,
                    whole: true,
                    ..
                }
            )
        {
            self.owned_refs.insert(i);
        }
        Ok(())
    }

    /// The `block_on` that drives cold dynamic call `i` at once through
    /// the method's drive slot (§23.39), if one does.
    fn drive_target(&self, i: u32, a: u32) -> Option<u32> {
        let (trait_, method) = crate::drive::callee(self.b, a)?;
        if !self.m.blocking_driven.contains(&method)
            || !crate::drive::drivable(self.env(), trait_, method)
        {
            return None;
        }
        crate::drive::block_on_of(self.b, &self.topo, self.calls, i)
    }

    /// Cold dynamic call `i`, which `block_on` `on` drives at once
    /// (§23.39): the forbidden-context check `on` would make, then the
    /// drive slot. The call's value is the frame, 0 when the call is done;
    /// its results wait in locals for `on`.
    fn call_drive(&mut self, i: u32, a: u32, args: &[u32], on: u32) -> StageResult<()> {
        let inner = self.susp_inner(self.ty(i));
        let res: Vec<u32> = self.vals(inner)?.iter().map(|v| self.f.local(*v)).collect();
        self.f.helper(Helper::ForbidCheck);
        let buffer = self.blocking_buffer(args)?;
        self.push_dyn(i, a, args, None, Some((inner, Some(buffer))))?;
        for l in res.iter().rev() {
            self.f.set(*l);
        }
        self.driven.insert(
            on,
            Driven {
                values: res,
                buffer: Some(buffer),
                complete: false,
            },
        );
        self.store(i)
    }

    /// A known cold call driven immediately starts with the body's fresh
    /// path, as a bang call does. A frame is made only if that path waits.
    fn call_known_drive(
        &mut self,
        i: u32,
        target: &hd_mono::CallTarget,
        args: &[u32],
        on: u32,
    ) -> StageResult<()> {
        let inner = self.susp_inner(self.ty(i));
        let values: Vec<u32> = self.vals(inner)?.iter().map(|v| self.f.local(*v)).collect();
        let frame = self.f.local(self.f.ptr());
        // Cold construction's argument loans end before block_on polls.
        // Keep that boundary when the first poll is fused here: the closes
        // between the call and its `block_on` run now (their own place
        // then finds nothing held); otherwise aliases used by tasks inside
        // the drive see a spurious live loan.
        let blk = self.topo.blk[i as usize];
        if blk != NONE {
            let b = self.b;
            let members = b.record(b.data[blk as usize][0]);
            let from = self.topo.pos[i as usize] as usize + 1;
            for &x in members.iter().skip(from).take_while(|&&x| x != on) {
                if self.b.tags[x as usize] == Tag::LoanClose {
                    self.loan_close(x);
                }
            }
        }
        // The check belongs to block_on even when its first drive is
        // emitted at the earlier construction site.
        let (at, origin) = (self.f.at, self.f.origin_at);
        if self.anchored(on) {
            let (frame, outer) = self.frame_anchor(self.b.anchor(on));
            self.f.at = Some(frame);
            self.f.origin_at = Some(outer);
        }
        self.f.helper(Helper::ForbidCheck);
        self.f.at = at;
        self.f.origin_at = origin;
        let complete = self.input.ready.contains(&target.key);
        if !complete {
            self.f.addr_const(0);
        }
        self.push_cold_args(i, args, target.item, target.args, None)?;
        let context = self.push_call_providers(i, target.item, target.args)?;
        self.f.call(Sym::Part(target.key, Part::Body));
        if complete {
            self.f.addr_const(0);
        }
        self.f.set(frame);
        for value in values.iter().rev() {
            self.f.set(*value);
        }
        self.release_call_ctx(i, context);
        // A body that completes at once (#2419) never hands back a frame.
        self.driven.insert(
            on,
            Driven {
                values,
                buffer: None,
                complete,
            },
        );
        self.f.get(frame);
        self.store(i)
    }

    /// Reserve a leaf in the running Wasm invocation's shadow frame. A synchronous
    /// drive cannot suspend that invocation, so later calls may reuse this storage.
    fn blocking_buffer(&mut self, args: &[u32]) -> StageResult<u32> {
        let mut values = 0;
        for arg in args.iter().skip(1) {
            values += self.vals(self.ty_of(*arg))?.len();
        }
        let capacity =
            (crate::module::HEADER + crate::task::host_frame_capacity(values)).next_multiple_of(8);
        let (mut base, size) = self.frame.unwrap_or((NONE, 0));
        let (offset, previous) = self.drive_buffer.unwrap_or((size, 0));
        let capacity = previous.max(capacity);
        if base == NONE {
            base = self.f.local(self.f.ptr());
        }
        self.frame = Some((base, offset + capacity));
        self.drive_buffer = Some((offset, capacity));
        let buffer = self.f.local(self.f.ptr());
        self.f.get(base);
        self.f.addr_add(offset + crate::module::HEADER);
        self.f.set(buffer);
        Ok(buffer)
    }

    /// Pushes a dynamic call's results, of type `result`, or its cold frame
    /// when `result` is `None`: callee record `a` dispatched through its
    /// receiver's vtable with `args`, the receiver first.
    fn push_dyn(
        &mut self,
        i: u32,
        a: u32,
        args: &[u32],
        result: Option<Ty>,
        drive: Option<(Ty, Option<u32>)>,
    ) -> StageResult<()> {
        let Some(Callee::TraitMethod {
            trait_,
            method,
            targs,
            ..
        }) = Callee::from_words(self.b.record(a))
        else {
            unreachable!("collection dispatches only a trait method dynamically");
        };
        // The trait value's arguments as this instance has them.
        let targs: Vec<Ty> = self.pool().list_items(targs).to_vec();
        let targs = self.pool().list(&targs);
        let takes_ctx = ctx::slot_ctx(self.pool(), self.env(), method);
        let results = match (result, drive) {
            // The drive slot (§23.39): the frame or 0, then the results.
            (_, Some((t, _))) => [vec![self.f.ptr()], self.vals(t)?].concat(),
            (Some(t), _) => self.vals(t)?,
            (None, _) => vec![self.f.ptr()],
        };
        let slot = match drive {
            Some((_, buffer)) => {
                crate::drive::index(self.input, self.m, trait_, method, buffer.is_some()) as usize
            }
            // Collection dispatches only a method with a slot, and this
            // call keeps it (`Collected::slots`).
            None => (self.input.collected.slots(self.env(), trait_))
                .iter()
                .position(|m| *m == method)
                .expect("a dynamically dispatched method has a slot"),
        };
        // A dynamically dispatched method takes `self`: an associated
        // function is unavailable through a trait value
        // (trait.dyn.member.assoc-function), so no bound at one holds
        // (trait.dyn.bound.reference).
        let (recv, rest) = (args[0], &args[1..]);
        let receiver_ty = self.ty_of(recv);
        let value_ty = self.dyn_value_ty(receiver_ty);
        let (payload, owned) = if value_ty == receiver_ty {
            (None, false)
        } else {
            let (target, ls, loaded) = self.read_dyn_value(recv)?;
            if loaded {
                let reason = self.operation_count(i, Tag::Retain, CountPart::DynamicReceiver);
                // ruled out: ownership states the temporary count for a
                // dynamic receiver loaded through a thin reference.
                assert!(reason.is_some(), "a loaded receiver must state its retain");
                self.because(reason.as_slice()[0], |em| em.retain_locals(&ls, target))?;
            }
            (Some(ls), loaded)
        };
        let mut params = vec![self.f.ptr()];
        if let Some(value) = &payload {
            self.f.get(value[0]);
        } else {
            self.comp(recv, 0)?;
        }
        let declared = self.env().params(method).unwrap_or_default();
        let slot_args = self
            .pool()
            .list(&[&[value_ty], self.pool().list_items(targs)].concat());
        for (operand, &r) in (1_u32..).zip(rest) {
            params.extend(self.vals(self.ty_of(r))?);
            let transfers = self.env().suspends(method)
                && declared.get(operand as usize).is_some_and(|&ty| {
                    let ty = subst(self.pool(), self.env(), method, slot_args, ty);
                    self.env().cold_transfers(method, ty)
                });
            self.push_cold_operand(i, operand, r, transfers, None)?;
        }
        let c = if takes_ctx {
            params.push(self.f.ptr());
            self.push_dyn_ctx(i, method, targs)?
        } else {
            None
        };
        if let Some((_, Some(buffer))) = drive {
            self.f.get(buffer);
            params.push(self.f.ptr());
        }
        let steps = self.dyn_steps(value_ty, trait_, targs)?;
        if let Some(value) = &payload {
            self.f.get(value[1]);
        } else {
            self.comp(recv, 1)?;
        }
        for at in steps {
            self.f.vtable_step(at);
        }
        self.f.op(Instruction::I32Load(mem(
            HEAP,
            4 * u64::try_from(slot).expect("slot"),
            2,
        )));
        self.f.call_indirect(params, results.clone());
        if let Some(value) = payload
            && owned
        {
            let reason = self.operation_count(i, Tag::Release, CountPart::DynamicReceiver);
            // ruled out: ownership pairs the loaded receiver's retain with
            // its last-use release at the same operation.
            assert!(reason.is_some(), "a loaded receiver must state its release");
            self.because(reason.as_slice()[0], |em| {
                em.f.get(value[0]);
                em.f.helper(Helper::ReleaseRef);
            });
        }
        self.release_call_ctx(i, c);
        Ok(())
    }

    /// An omitted argument: its default body's instance, called with the
    /// earlier arguments, or a constant default inlined.
    fn default_call(&mut self, i: u32, _bw: u32) -> StageResult<()> {
        let target = self.calls.get(&i).cloned();
        // A default body that is one constant, as a literal's.
        if let Some(Target::ConstDefault(bits)) = target {
            for op in self.scalar_ops(self.ty(i), bits)?.into_iter().flatten() {
                self.f.op(op);
            }
            return self.store(i);
        }
        let target = match target {
            Some(Target::Default {
                call,
                bracket,
                owned,
            }) => Some((call, bracket, owned)),
            _ => None,
        };
        // ruled out: mono::Cx::scan records every DefaultCall as a scalar
        // ConstDefault or its default body's actual instance and flags.
        assert!(target.is_some());
        let (call, bracket, owned) = target.as_slice()[0].clone();
        let args = self.b.call_args(i as usize).to_vec();
        let params = self.param_tys(call.key, call.item, call.args);
        self.push_args(i, &args, params.as_deref(), Some(call.lends), None)?;
        let c = self.push_call_providers(i, call.item, call.args)?;
        if bracket {
            self.forbid_by(1);
        }
        self.f.call(Sym::Inst(call.key));
        if bracket {
            self.forbid_by(-1);
        }
        self.call_results(i, call.ret)?;
        self.release_call_ctx(i, c);
        if owned {
            self.owned_refs.insert(i);
        }
        Ok(())
    }

    fn forbid_by(&mut self, by: i32) {
        if by == 0 {
            return;
        }
        self.f.global_get(Global::Forbid);
        self.f.i32(by);
        self.f.op(Instruction::I32Add);
        self.f.global_set(Global::Forbid);
    }

    /// `return a` (`Return` `i`): its value, with a count for the caller
    /// when the function counts, in the result locals, then out by the
    /// function's one exit, through its exit chain ([`Em::exit_depth`]).
    fn ret_value(&mut self, i: u32, a: u32, borrowed: bool) -> StageResult<()> {
        // A worker that writes its result stores it in its caller's block
        // and returns nothing (`indirect.rs`).
        if let Some((base, mem)) = self.sret.clone()
            && a != NONE
        {
            self.store_result(a, base, &mem, Some(borrowed))?;
            return self.ret_value(i, NONE, borrowed);
        }
        if !self.counting {
            if a != NONE {
                self.push(a)?;
            }
            self.ready_frame();
            self.f.op(Instruction::Return);
            return Ok(());
        }
        if self.ret.len() != self.results.len() {
            self.ret = self.results.iter().map(|v| self.f.local(*v)).collect();
        }
        if a != NONE && !self.results.is_empty() {
            // The value moves out at its only use, or took its count for
            // the caller before the exit set (`hd_tir::own::elaborate`).
            let moved = !borrowed && self.take(a);
            self.push(a)?;
            for l in self.ret.clone().iter().rev() {
                self.f.set(*l);
            }
            if moved {
                self.settle_value(a);
            }
        }
        self.exit_branch(i);
        Ok(())
    }

    /// The branch of way out `i` of a body that counts: to the node of the
    /// exit chain it enters, noted, else to the one exit.
    pub(super) fn exit_branch(&mut self, i: u32) {
        let k = self.b.exits.binary_search_by_key(&i, |r| r.0);
        let node = k.ok().map(|k| self.b.exits[k].1);
        let d = self.depth(node.map_or(Ctl::Exit, Ctl::ExitNode));
        if let Some(node) = node {
            self.exit_entries.push((self.f.body.len(), node as usize));
        }
        self.f.op(Instruction::Br(d));
    }

    /// Opens a block per node of the sub-body's exit chains
    /// ([`hd_tir::ir::Body::exit_tree`]) inside its one exit, the oldest
    /// outermost, so a way out branches to its node's end. Returns them.
    fn open_exit_tree(&mut self) -> std::ops::Range<usize> {
        let tree = &self.b.exit_tree;
        let sub = u32::from(self.sub_id);
        let start = tree.partition_point(|n| n[0] < sub);
        let nodes = start..start + tree[start..].partition_point(|n| n[0] == sub);
        for k in nodes.clone() {
            self.open(Ctl::ExitNode(hd_tir::ir::u32_of(k)));
        }
        nodes
    }

    /// The end of the body inside the chain blocks `nodes`: past them to
    /// the one exit, then each node's code after its block's end, the
    /// youngest first, falling through to the node it runs next or
    /// branching there. A way in whose node writes nothing (a lent
    /// parameter's release) branches on to the first that does, or to the
    /// one exit, past blocks then nothing branches to; with every node
    /// empty the normal path falls through their ends. O(the nodes' code
    /// and ways in).
    fn close_exit_tree(&mut self, nodes: std::ops::Range<usize>) -> StageResult<()> {
        if nodes.is_empty() {
            return Ok(());
        }
        let skip = self.f.body.len();
        let d = self.depth(Ctl::Exit);
        self.f.op(Instruction::Br(d));
        let mut empty = vec![false; nodes.end];
        for k in nodes.clone().rev() {
            self.close();
            let [_, blk, next] = self.b.exit_tree[k];
            let from = self.f.body.len();
            self.block_into(blk, None)?;
            empty[k] = self.f.body.len() == from;
            let falls = if k == nodes.start {
                next == NONE
            } else {
                next as usize == k - 1
            };
            if !falls {
                let to = if next == NONE {
                    Ctl::Exit
                } else {
                    Ctl::ExitNode(next)
                };
                let d = self.depth(to);
                self.f.op(Instruction::Br(d));
            }
        }
        // Per node, how many blocks out the first node on its way that
        // writes code ends: node j's block is k - j out of node k's, the
        // one exit's one past the oldest. A node runs only earlier ones.
        let mut out = vec![0; nodes.end];
        for k in nodes.clone() {
            let next = self.b.exit_tree[k][2];
            out[k] = if !empty[k] {
                0
            } else if next == NONE {
                hd_tir::ir::u32_of(k - nodes.start + 1)
            } else {
                hd_tir::ir::u32_of(k - next as usize) + out[next as usize]
            };
        }
        for &(at, k) in &self.exit_entries {
            if let Ins::Op(Instruction::Br(d)) = &mut self.f.body[at] {
                *d += out[k];
            }
        }
        self.exit_entries.clear();
        if empty[nodes.clone()].iter().all(|&e| e) {
            for k in (skip..self.f.body.len()).rev() {
                if matches!(self.f.body[k], Ins::Op(Instruction::Br(_))) {
                    self.f.remove(k);
                }
            }
        }
        Ok(())
    }

    fn intrinsic(&mut self, i: u32, key: &str, args: &[u32]) -> StageResult<()> {
        match key {
            "descriptor_glue_mask" => {
                self.f.u32(GLUE);
                self.store(i)
            }
            // `panic(message)`: the `explicit-panic` report.
            "panic_message" => {
                self.push(args[0])?;
                self.f.helper(Helper::PanicStr);
                Ok(())
            }
            // std's `panic_with(category, message)`.
            "panic" => {
                self.push(args[0])?;
                self.push(args[1])?;
                self.f.helper(Helper::PanicWith);
                Ok(())
            }
            // Explicit wrapping arithmetic uses the native operation even
            // in checked builds, with the usual sub-word canonical form.
            "int_wrapping_add" | "int_wrapping_sub" | "int_wrapping_mul" => {
                // `N < Integer`, which only the integer types implement
                // (`trait.sealed.integer`), here and in each kernel below.
                let (bits, signed, _) = self.num(self.ty_of(args[0]));
                let op = match key {
                    "int_wrapping_add" => PrimOp::Add,
                    "int_wrapping_sub" => PrimOp::Sub,
                    _ => PrimOp::Mul,
                };
                self.wrapping(op, args, bits, signed)?;
                self.store(i)
            }
            "int_widening_mul" => self.widening_mul(i, args),
            // Bounds need no operand or bit loop: the result's type fixes
            // their width and signedness, including 32-bit `usize`.
            "int_min" | "int_max" => {
                let (width, signed, _) = self.num_width(self.ty_of(i));
                let value = width.integer_bound(signed, key == "int_min");
                if width == NumWidth::W64 {
                    self.f.op(I::I64Const(value.cast_signed()));
                } else {
                    let [a, b, c, d, ..] = value.to_le_bytes();
                    self.f.i32(i32::from_le_bytes([a, b, c, d]));
                }
                self.store(i)
            }
            // Count only the declared width, not a narrow signed value's
            // sign extension; every public count result is `u32`.
            "int_count_ones" | "int_leading_zeros" | "int_trailing_zeros" => {
                let (bits, signed, _) = self.num(self.ty_of(args[0]));
                self.push(args[0])?;
                let ones = key == "int_count_ones";
                let trailing = key == "int_trailing_zeros";
                if bits == 64 {
                    self.f.op(if ones {
                        I::I64Popcnt
                    } else if trailing {
                        I::I64Ctz
                    } else {
                        I::I64Clz
                    });
                    self.f.op(I::I32WrapI64);
                } else {
                    if bits < 32 && trailing {
                        // The sentinel makes zero count to its declared
                        // width; high sign bits cannot affect trailing zeros.
                        self.f.i32(1i32 << bits);
                        self.f.op(I::I32Or);
                    } else if bits < 32 && signed {
                        self.f.i32(width_mask(bits));
                        self.f.op(I::I32And);
                    }
                    self.f.op(if ones {
                        I::I32Popcnt
                    } else if trailing {
                        I::I32Ctz
                    } else {
                        I::I32Clz
                    });
                    if !ones && !trailing && bits < 32 {
                        self.f.i32(i32::from(32 - bits));
                        self.f.op(I::I32Sub);
                    }
                }
                self.store(i)
            }
            // Rotates always mask their count, in checked builds too
            // (std-num.rotate.count-modulo, std-num.rotate.no-panic).
            "int_rotate_left" | "int_rotate_right" => {
                let (bits, signed, _) = self.num(self.ty_of(args[0]));
                let left = key == "int_rotate_left";
                self.push(args[0])?;
                if bits >= 32 {
                    self.push(args[1])?;
                    if bits == 64 {
                        self.f.op(I::I64ExtendI32U);
                    }
                    self.f.op(match (bits == 64, left) {
                        (true, true) => I::I64Rotl,
                        (true, false) => I::I64Rotr,
                        (false, true) => I::I32Rotl,
                        (false, false) => I::I32Rotr,
                    });
                } else {
                    // Wasm rotates at 32 bits or above. Borrow the low
                    // declared bits, use two logical masked shifts, then
                    // restore the narrow result's canonical signedness.
                    let value = self.f.local(Val::I32);
                    let count = self.f.local(Val::I32);
                    self.f.i32(width_mask(bits));
                    self.f.op(I::I32And);
                    self.f.set(value);
                    self.push(args[1])?;
                    self.f.i32(i32::from(bits) - 1);
                    self.f.op(I::I32And);
                    self.f.set(count);
                    self.f.get(value);
                    self.f.get(count);
                    self.f.op(if left { I::I32Shl } else { I::I32ShrU });
                    self.f.get(value);
                    self.f.i32(i32::from(bits));
                    self.f.get(count);
                    self.f.op(I::I32Sub);
                    self.f.i32(i32::from(bits) - 1);
                    self.f.op(I::I32And);
                    self.f.op(if left { I::I32ShrU } else { I::I32Shl });
                    self.f.op(I::I32Or);
                    self.wrap_to(bits, signed);
                }
                self.store(i)
            }
            // The allocation-free integer writer, shared by both std forms.
            "format_int" => {
                let t = self.ty_of(args[0]);
                let (bits, signed, _) = self.num(t);
                self.push(args[0])?;
                if bits < 64 {
                    self.extend(signed);
                }
                self.push(args[1])?;
                self.f.helper(Helper::FmtInt { signed });
                self.store(i)
            }
            "block_on" => self.block_on(i, args[0]),
            // `cancel!`'s cleanup frame over the task, a `Suspend[bool]`
            // that starts or continues the task's one cleanup and waits it
            // out (`crates/hd_wasm/DESIGN.md` §14.6).
            "task_cleanup_frame" => {
                self.comp(args[0], 0)?;
                self.f.helper(Helper::CleanupCold);
                self.store(i)
            }
            // A suspension that never completes, for std's `timeout!`.
            "task_pending_frame" => {
                let results = self.vals(self.susp_inner(self.ty_of(i)))?;
                self.f.helper(Helper::PendingCold { results });
                self.store(i)
            }
            // A wait cell for std's channels (§14.4, "Wait cells"): a
            // new cell, a frame that waits for its next signal, and the
            // signal, which hd code sends.
            "task_wait_cell" => {
                self.f.helper(Helper::WaitCell);
                self.store(i)
            }
            "task_wait_frame" => {
                self.comp(args[0], 0)?;
                self.f.helper(Helper::WaitCold);
                self.store(i)
            }
            // Installs the hook that the drivers run when every task
            // waits (§14.4, "Idle hook"), for std's `ManualClock`.
            "task_idle_hook" => {
                self.comp(args[0], 0)?;
                self.f.helper(Helper::IdleHook);
                Ok(())
            }
            "task_wait_signal" => {
                self.comp(args[0], 0)?;
                self.f.helper(Helper::WaitSignal);
                Ok(())
            }
            // `module.rt.thread.spawn`: the code and environment of `run`
            // go to the block's third and fourth words, `work`'s to its
            // sixth and seventh, and the host starts
            // a thread whose instance runs `hd.thread` on the block.
            // `module.rt.thread.reachable`: a whole-program constant.
            // Without threads, direct guard calls are materialized by
            // push/comp at their uses, like ParamOwned. Other calls retain
            // their existing result storage.
            "threads_reachable" => {
                if self.no_thread_value(i).is_some() {
                    Ok(())
                } else {
                    // A value reached through an indirect adapter may not
                    // be a direct guard call in this body. Keep its result.
                    self.f.i32(i32::from(self.m.threads));
                    self.store(i)
                }
            }
            // `module.rt.thread.held`: the instance's held-locks word, a
            // Wasm global of its own that the host reads at a stop.
            "held_locks_add" => {
                self.f.global_get(crate::module::Global::HeldLocks);
                self.push(args[0])?;
                self.f.op(I::I32Add);
                self.f.global_set(crate::module::Global::HeldLocks);
                Ok(())
            }
            // `module.rt.thread.running`: a host leaf frame (`task.rs`)
            // whose `hd:rt` `thread_watch` waits, off this thread, for the
            // word at the address, a thread block's state word or an
            // `AsyncMutex` waiter's, to change from `seen`.
            "task_thread_frame" => {
                self.f.addr_const(0);
                self.push(args[0])?;
                self.push(args[1])?;
                self.f.helper(crate::task::thread_watch(self.m.ptr()));
                self.store(i)
            }
            // `std-remote.steps.run.named`: a host leaf frame whose `hd:rt`
            // `step` runs the frame in a new step instance.
            "task_step_frame" => {
                let answer = self.susp_inner(self.ty_of(i));
                let bytes = self.ty_of(args[0]);
                let leaf = crate::boundary::step_leaf(self.input, self.m, bytes, answer)?;
                self.f.addr_const(0);
                // A Drop value moves into the leaf (`boundary::step_leaf`).
                if crate::layout::holds_drop(self.pool(), self.env(), bytes) {
                    let src = self.consumed(args[0])?;
                    self.push_src(&src)?;
                } else {
                    self.push(args[0])?;
                }
                self.f.helper(leaf);
                self.store(i)
            }
            // The first key whose provider in the open context is not
            // the running root's own (`std-remote.steps.run.providers`).
            "step_foreign" => {
                match self.open_ctx {
                    Some(c) => self.f.get(c),
                    None => self.f.addr_const(0),
                }
                self.f.helper(Helper::StepForeign);
                self.store(i)
            }
            // How this instance's host runs a step: in place, in an
            // instance of its own (a durable run's), or not at all, in
            // a step instance (`std-durable.step-do`).
            "step_mode" => {
                self.f.call(Sym::Import(Import::new(
                    "hd:rt",
                    "step_mode",
                    &[],
                    &[Val::I32],
                )));
                self.store(i)
            }
            "thread_spawn" => {
                // Closure objects are addresses (`rt::ThreadBlock`).
                let b = crate::rt::ThreadBlock::of(self.m);
                for (arg, offset) in [(1, b.run), (2, b.work)] {
                    self.push(args[0])?;
                    self.comp(args[arg], 0)?;
                    self.f.addr_store(offset);
                }
                self.push(args[0])?;
                self.f.call(Sym::Import(Import::new(
                    "hd:rt",
                    "thread_spawn",
                    &[self.m.ptr()],
                    &[Val::I32],
                )));
                self.store(i)
            }
            // `race!`'s frame over its list of tasks (§14.5).
            "task_race_frame" => {
                let inner = self.susp_inner(self.ty_of(i));
                let results = self.vals(inner)?;
                let counted = crate::rt::counted_of(self.input, self.m, inner)?;
                // `(&mut tasks, base, len)`, as `task_all_frame`'s.
                self.frame_tasks(args)?;
                self.f.helper(Helper::Race {
                    part: 0,
                    results,
                    counted,
                });
                self.store(i)
            }
            "task_all_frame" => self.all_frame(i, args),
            // `Suspend[T].abandon`: the task's own cancel with the
            // `abandon()` depth raised (§14.6, "Abandoning"). An abandon
            // that did something may have ended a cleanup that parties
            // wait on with no wake: the driver polls again.
            "task_abandon" => {
                self.f.helper(Helper::CancellationRoot);
                let [s, before] = self.f.locals([self.f.ptr(), Val::I32]);
                self.comp(args[0], 0)?;
                self.f.set(s);
                self.f.get(s);
                self.f
                    .op(Instruction::I32Load(mem(HEAP, crate::task::F_FLAGS, 2)));
                self.f.set(before);
                crate::task::abandon_by(&mut self.f, 1);
                self.f.get(s);
                self.f.get(s);
                self.f
                    .op(Instruction::I32Load(mem(HEAP, crate::task::F_CANCEL, 2)));
                self.f.call_indirect(vec![self.f.ptr()], vec![]);
                crate::task::abandon_by(&mut self.f, -1);
                self.f.get(s);
                self.f
                    .op(Instruction::I32Load(mem(HEAP, crate::task::F_FLAGS, 2)));
                self.f.get(before);
                self.f.op(Instruction::I32Ne);
                self.f.op(Instruction::If(BlockType::Empty));
                self.f.i32(1);
                self.f.global_set(Global::Rewake);
                self.f.op(Instruction::End);
                Ok(())
            }
            // std's per-map seed: the next of the run's sequence.
            "map_hash_seed" => {
                self.f.helper(Helper::MapSeed);
                self.store(i)
            }
            "path_is_windows" => {
                self.f.helper(Helper::PathIsWindows);
                self.store(i)
            }
            // A line to the host's standard error (an entry's error
            // report, `dbg`) or standard output (the REPL's value line),
            // through the runtime, which needs no `Console`.
            "entry_write" | "dbg_write" | "repl_write" => {
                let stream = if matches!(key, "entry_write" | "dbg_write") {
                    "stderr"
                } else {
                    "stdout"
                };
                let out = Sym::Import(crate::module::Import::new(
                    "hd:rt",
                    stream,
                    &[Val::I32],
                    &[],
                ));
                self.push(args[0])?;
                self.f.helper(Helper::ToBuf);
                self.f.call(out.clone());
                let nl = self.m.static_bytes(b"\n", 1);
                self.f.static_addr(nl);
                self.f.addr_const(1);
                self.f.helper(Helper::ToBuf);
                self.f.call(out);
                Ok(())
            }
            "bytes_len" => {
                self.comp(args[0], 1)?;
                self.store(i)
            }
            "bytes_at" => {
                let checked = !self.b.call_check_cleared(i as usize);
                self.str_at(i, args[0], args[1], checked)
            }
            "bytes_slice" => {
                let checked = !self.b.call_check_cleared(i as usize);
                self.str_slice(i, args[0], args[1], args[2], checked)
            }
            // A SIMD128 scan in place of the hd reference body (#428).
            // A constant set gets a scan of its own (`scan::set_index_code`).
            "bytes_index_set" => {
                self.comp(args[0], 0)?;
                self.comp(args[0], 1)?;
                self.comp(args[1], 0)?;
                let words = [2, 3, 4, 5].map(|k| self.const_i64(args[k]).map(i64::cast_unsigned));
                let set = if let [Some(a), Some(b), Some(c), Some(d)] = words {
                    Some([a, b, c, d])
                } else {
                    for arg in &args[2..6] {
                        self.comp(*arg, 0)?;
                    }
                    None
                };
                self.f.helper(Helper::BytesIndexSet(set));
                self.store(i)
            }
            "bytes_index_pair" => {
                self.comp(args[0], 0)?;
                self.comp(args[0], 1)?;
                for arg in &args[1..5] {
                    self.comp(*arg, 0)?;
                }
                self.f.helper(Helper::BytesIndexPair);
                self.store(i)
            }
            "bytes_index" => {
                self.comp(args[0], 0)?;
                self.comp(args[0], 1)?;
                self.comp(args[1], 0)?;
                self.comp(args[2], 0)?;
                self.f.helper(Helper::BytesIndex);
                self.store(i)
            }
            "bytes_mismatch" => {
                self.comp(args[0], 0)?;
                self.comp(args[0], 1)?;
                self.comp(args[1], 0)?;
                self.comp(args[1], 1)?;
                self.f.helper(Helper::BytesMismatch);
                self.store(i)
            }
            // A `char` is its scalar value at run time.
            "char_scalar" => {
                self.comp(args[0], 0)?;
                self.store(i)
            }
            "char_from_scalar" => self.char_from_scalar(i, args[0]),
            // The list's count goes to the helper, which takes over an
            // unshared buffer: the moved-in argument's, else one of its own.
            // ruled out: another form. Lowering checks each std declaration
            // against the intrinsic table (`hd_resolve::intrinsics`), whose
            // three `string_from_bytes` shapes differ in arity: `(List)`,
            // `(Buffer, usize)` and `(string, usize, usize)`.
            "string_from_bytes" if args.len() == 3 => {
                // The caller owns initialized room from new_string. Keep its
                // allocation and replace only the exposed byte length.
                let moved = self.take(args[0]);
                self.comp(args[0], 0)?;
                if !moved {
                    self.comp(args[0], 0)?;
                    self.f.helper(Helper::RetainKnown);
                }
                self.push(args[1])?;
                self.f.addr(I::I32Add);
                self.push(args[2])?;
                self.store(i)
            }
            "string_from_bytes" => {
                // Rooms already belong to the allocation ledger in checked
                // builds too. Move that same allocation into the string.
                self.take(args[0]);
                self.comp(args[0], 0)?;
                self.push(args[1])?;
                self.store(i)
            }
            // The bit casts keep every bit, a NaN's sign and payload too.
            "f64_to_bits" | "f64_from_bits" | "f32_to_bits" | "f32_from_bits" => {
                self.comp(args[0], 0)?;
                self.f.op(match key {
                    "f64_to_bits" => I::I64ReinterpretF64,
                    "f64_from_bits" => I::F64ReinterpretI64,
                    "f32_to_bits" => I::I32ReinterpretF32,
                    _ => I::F32ReinterpretI32,
                });
                self.store(i)
            }
            "count_retain" | "count_release" => {
                self.count_primitive(args[0], key == "count_retain")
            }
            key if crate::intrinsic_boundary(key) == Some(crate::IntrinsicBoundary::Host) => {
                self.host_prim(i, key, args)
            }
            key if key.starts_with("mem_") => self.memory(i, key, args),
            // ruled out: every other key is lowered before emission.
            // Checking lowers each call and function value of `box`,
            // `identity_of`, `Fn.call` and `FnMut.call_mut`
            // (`hd_check` `Ck::lowered_call`), and each `facts_of`, `join`
            // and `it` call, and refuses those three as values (`fnref.rs`);
            // collection gives `debug_texts` and `dbg_printer` their generated body
            // (`hd_mono` `dbg_target`) and a map probe its key's probe
            // (`Target::MapKey`); `call` above takes the `ptr_`,
            // `downcast_` and `type_id_of` keys first.
            other => unreachable!("ruled out: the intrinsic `{other}` is lowered before emission"),
        }
    }

    /// A source call of `std.rt.alloc.retain_value` or `release_value`
    /// (`retain`): one count more or less on each counted reference of
    /// `arg`, through the count code a value's copy and drop use
    /// ([`Em::count_locals`]): for a struct, a call of `T`'s generated
    /// count shim. The argument is lent, as a shim's is, and stays its
    /// holder's. A function value's body calls this too. Static data has
    /// no count.
    /// O(1) code per call site; each type's shim is made once per run.
    fn count_primitive(&mut self, arg: u32, retain: bool) -> StageResult<()> {
        if Ref(arg).as_inst().is_none() {
            return Ok(());
        }
        // ruled out: an argument moved into the call. The passes lend each
        // parameter of an intrinsic outside `OWNING_INTRINSICS`
        // (`hd_driver` `Env::declared_pass`), so the call never consumes it.
        let (ls, t) = (self.computed(arg), self.ty_of(arg));
        self.count_locals(&ls, t, retain)
    }

    /// `std.rt.memory`'s intrinsics on the heap, memory 0
    /// (`module.rt.memory.*`): each is one instruction. A load or a store
    /// is little-endian and takes any address; `grow` reads Wasm's `-1` as
    /// `.None`; `copy` is `memory.copy`, which allows overlap. A string's
    /// bytes are its address, and a new string of no bytes the static
    /// empty one (`module.rt.string.*`).
    fn memory(&mut self, i: u32, key: &str, args: &[u32]) -> StageResult<()> {
        if matches!(key, "mem_copy" | "mem_fill") {
            for &arg in args {
                self.push(arg)?;
            }
            self.f.push(if key == "mem_copy" {
                crate::bulk::copy(HEAP, HEAP)
            } else {
                crate::bulk::fill(HEAP)
            });
            return self.store(i);
        }
        let op = match key {
            // A string's bytes, and the place a shared reference refers
            // to, are the address word.
            "mem_string_bytes" | "mem_ref_address" => {
                self.comp(args[0], 0)?;
                return self.store(i);
            }
            "mem_new_string" => {
                let s = self.f.local(self.f.ptr());
                self.f.addr_const(u64::from(crate::module::EMPTY));
                self.f.set(s);
                self.push(args[0])?;
                self.f.addr_nonzero();
                self.f.op(I::If(BlockType::Empty));
                self.push(args[0])?;
                self.f.helper(Helper::Str);
                self.f.set(s);
                self.f.op(I::End);
                self.f.get(s);
                self.push(args[0])?;
                return self.store(i);
            }
            "mem_pages" => I::MemorySize(HEAP),
            "mem_grow" => {
                self.push(args[0])?;
                self.f.op(I::MemoryGrow(HEAP));
                let before = self.f.local(self.f.ptr());
                self.f.set(before);
                self.f.get(before);
                self.f.addr_all_ones();
                self.f.addr(I::I32Ne);
                self.f.get(before);
                return self.store(i);
            }
            "mem_load_u8" => I::I32Load8U(mem(HEAP, 0, 0)),
            "mem_load_u16" => I::I32Load16U(mem(HEAP, 0, 1)),
            "mem_load_u32" => I::I32Load(mem(HEAP, 0, 2)),
            "mem_load_u64" => I::I64Load(mem(HEAP, 0, 3)),
            "mem_store_u8" => I::I32Store8(mem(HEAP, 0, 0)),
            "mem_store_u16" => I::I32Store16(mem(HEAP, 0, 1)),
            "mem_store_u32" => I::I32Store(mem(HEAP, 0, 2)),
            // `module.rt.memory.atomic`: sequentially consistent, as every
            // Wasm atomic is; a misaligned address traps.
            "mem_atomic_load_u32" => I::I32AtomicLoad(mem(HEAP, 0, 2)),
            "mem_atomic_store_u32" => I::I32AtomicStore(mem(HEAP, 0, 2)),
            "mem_atomic_add_u32" => I::I32AtomicRmwAdd(mem(HEAP, 0, 2)),
            "mem_atomic_sub_u32" => I::I32AtomicRmwSub(mem(HEAP, 0, 2)),
            "mem_atomic_cmpxchg_u32" => I::I32AtomicRmwCmpxchg(mem(HEAP, 0, 2)),
            "mem_atomic_swap_u32" => I::I32AtomicRmwXchg(mem(HEAP, 0, 2)),
            "mem_atomic_and_u32" => I::I32AtomicRmwAnd(mem(HEAP, 0, 2)),
            "mem_atomic_or_u32" => I::I32AtomicRmwOr(mem(HEAP, 0, 2)),
            "mem_atomic_xor_u32" => I::I32AtomicRmwXor(mem(HEAP, 0, 2)),
            "mem_atomic_load_u64" => I::I64AtomicLoad(mem(HEAP, 0, 3)),
            "mem_atomic_store_u64" => I::I64AtomicStore(mem(HEAP, 0, 3)),
            "mem_atomic_add_u64" => I::I64AtomicRmwAdd(mem(HEAP, 0, 3)),
            "mem_atomic_sub_u64" => I::I64AtomicRmwSub(mem(HEAP, 0, 3)),
            "mem_atomic_cmpxchg_u64" => I::I64AtomicRmwCmpxchg(mem(HEAP, 0, 3)),
            "mem_atomic_swap_u64" => I::I64AtomicRmwXchg(mem(HEAP, 0, 3)),
            "mem_atomic_and_u64" => I::I64AtomicRmwAnd(mem(HEAP, 0, 3)),
            "mem_atomic_or_u64" => I::I64AtomicRmwOr(mem(HEAP, 0, 3)),
            "mem_atomic_xor_u64" => I::I64AtomicRmwXor(mem(HEAP, 0, 3)),
            "mem_atomic_fence" => I::AtomicFence,
            // `module.rt.memory.atomic.wait`: a wait traps on a heap no
            // thread shares, and a notify there wakes none.
            "mem_atomic_wait_u32" => I::MemoryAtomicWait32(mem(HEAP, 0, 2)),
            "mem_atomic_notify" => I::MemoryAtomicNotify(mem(HEAP, 0, 2)),
            // ruled out: any other key. The intrinsic table
            // (`hd_resolve::intrinsics`) has no `mem_` key but the ones above.
            _ => I::I64Store(mem(HEAP, 0, 3)),
        };
        for a in args {
            self.push(*a)?;
        }
        self.f.op(op);
        self.store(i)
    }

    /// `std.rt.memory`'s typed intrinsics on the heap (`module.rt.ptr.*`).
    /// A `Ptr[T]` is its address, and a `T` there has the layout of a
    /// list's element of `T`, so `size_of` and `align_of` are that size
    /// and alignment, `needs_drop` whether counting a `T` does anything
    /// (`hd_layout::counted`), and `offset` one multiply and add.
    fn ptr(&mut self, i: u32, key: &str, targs: TyList, args: &[u32]) -> StageResult<()> {
        // Each is a method of `impl[T] Ptr[T]`, or `size_of[T]`,
        // `align_of[T]` or `needs_drop[T]`.
        let targs = self.pool().list_items(targs);
        let t = targs[targs.len() - 1];
        let m = crate::layout::mem(self.pool(), self.env(), t)?;
        if key == "ptr_offset" {
            self.push(args[0])?;
            self.push(args[1])?;
            self.f.addr_const(u64::from(m.size));
            self.f.addr(I::I32Mul);
            self.f.addr(I::I32Add);
        } else if key == "ptr_align_of" {
            self.f.addr_const(u64::from(m.align));
        } else if key == "ptr_needs_drop" {
            let counted = crate::layout::counted(self.pool(), self.env(), t);
            self.f.u32(u32::from(counted));
        } else {
            self.f.addr_const(u64::from(m.size));
        }
        self.store(i)
    }

    /// `Ptr[T].as_ref` and `as_mut` (`module.rt.ptr.as-ref`): the
    /// reference is the pointer's address. A count of it reaches the
    /// block that holds the place, which a buffer's room keeps from its
    /// last count (`std.rt.memory`).
    fn ptr_ref(&mut self, i: u32, args: &[u32]) -> StageResult<()> {
        // `as_ref(self)` and `as_mut(self)`.
        self.comp(args[0], 0)?;
        self.store(i)
    }

    /// A `Read` or a `Store` of the place `[ptr %p]`, the `T` at the
    /// address of pointer `p`, laid out as above. A read loads its leaves:
    /// a `move` takes the heap's count, a `copy` one more, a `borrow`
    /// none. A store writes its value as an element store does and drops
    /// nothing there (`module.rt.ptr.write.over`).
    fn ptr_place(&mut self, i: u32, p: u32) -> StageResult<()> {
        let w = self.b.data[i as usize][1];
        let store = self.b.tags[i as usize] == Tag::Store;
        let t = if store { self.ty_of(w) } else { self.ty(i) };
        let m = crate::layout::mem(self.pool(), self.env(), t)?;
        let at = self.f.local(self.f.ptr());
        self.comp(p, 0)?;
        self.f.set(at);
        if !store {
            self.f.push_leaves(at, &m.leaves);
            return self.store(i);
        }
        let s = self.retain_src(&value::Src::Ref(w), t)?;
        self.write_new(value::Dst::Mem(at, 0, &m.leaves), &s)
    }

    /// `T` of a task intrinsic's `Ptr[T]` argument.
    pub(super) fn ptr_target(&self, t: Ty) -> StageResult<Ty> {
        match self.pool().get(t) {
            TyData::Adt(_, args) if !self.pool().list_items(args).is_empty() => {
                Ok(self.pool().list_items(args)[0])
            }
            _ => Err(hd_base::NotImplemented::bug(
                hd_base::Stage::Emit,
                "a task intrinsic's pointer argument is no `Ptr[T]`",
            )),
        }
    }

    /// The result type `T` of a `Suspend[T]`: each caller's type is the
    /// cold call's, `block_on`'s operand's, or a task intrinsic's, which
    /// checking types `Suspend[T]`.
    pub(super) fn susp_inner(&self, t: Ty) -> Ty {
        let TyData::Adt(_, args) = self.pool().get(t) else {
            unreachable!("a suspension is a `Suspend[T]`");
        };
        self.pool().list_items(args)[0]
    }

    /// `block_on(s)` (`req.drive.block-on.*`): polls the suspension's frame
    /// through its poll slot, and while it is pending waits in the host
    /// (`hd:rt.block`), then gives `.Completed(value)`, or `.Cancelled` or
    /// `.Abandoned` once a cancelled suspension's cleanup has ended.
    fn block_on(&mut self, i: u32, s: u32) -> StageResult<()> {
        let result = self.vals(self.susp_inner(self.ty_of(s)))?;
        // Through a drive slot (§23.39), the cold call made the
        // forbidden-context check and the first poll, and left its results
        // in locals: `frame` is 0 when it is done.
        let fused = self.driven.remove(&i);
        if let Some(driven) = &fused
            && driven.complete
        {
            self.slot(i)?;
            return self.variant(i, 0, &[value::Src::Locals(driven.values.clone())], true);
        }
        if fused.is_none() {
            self.f.helper(Helper::ForbidCheck);
        }
        let [frame, ready, flags, seen] =
            self.f.locals([self.f.ptr(), Val::I32, Val::I32, Val::I32]);
        let tmp: Vec<u32> = match &fused {
            Some(driven) => driven.values.clone(),
            None => result.iter().map(|v| self.f.local(*v)).collect(),
        };
        self.comp(s, 0)?;
        self.f.set(frame);
        self.f.i32(0);
        self.f.set(seen);
        // Poll; when Pending, wait in the host and take its wakes. A
        // cancelled suspension never completes: each poll continues its
        // cleanup, and the drive ends once that has ended
        // (`req.drive.block-on.cancelled`). An abandon in the drive may
        // have ended a cleanup that a party waits on with no wake, and the
        // completions a host wait hands over may be an outer driver's,
        // which no later wait repeats: poll again, and hand the request on
        // to the outer driver. After a drive the loop polls last.
        let poll = |em: &mut Self| {
            em.f.get(frame);
            em.f.get(frame);
            em.f.op(Instruction::I32Load(mem(HEAP, crate::task::F_POLL, 2)));
            let p = em.f.ptr();
            em.f.call_indirect(vec![p], [vec![Val::I32], result.clone()].concat());
            for l in tmp.iter().rev() {
                em.f.set(*l);
            }
            em.f.set(ready);
        };
        if fused.is_some() {
            self.f.get(frame);
            self.f.addr(Instruction::I32Eqz);
            self.f.set(ready);
        }
        self.f.op(Instruction::Block(BlockType::Empty));
        self.f.op(Instruction::Loop(BlockType::Empty));
        if fused.is_none() {
            poll(self);
        }
        self.f.get(ready);
        self.f.op(Instruction::BrIf(1));
        self.f.helper(Helper::CanCancel);
        self.f.op(Instruction::If(BlockType::Empty));
        self.f.get(frame);
        self.f
            .op(Instruction::I32Load(mem(HEAP, crate::task::F_FLAGS, 2)));
        self.f.set(flags);
        self.f.get(flags);
        self.f.i32(crate::task::CANCELLED | crate::task::UNWINDING);
        self.f.op(Instruction::I32And);
        self.f.i32(crate::task::CANCELLED);
        self.f.op(Instruction::I32Eq);
        self.f.op(Instruction::BrIf(2));
        self.f.op(Instruction::End);
        self.f.global_get(Global::Rewake);
        self.f.op(Instruction::If(BlockType::Empty));
        self.f.i32(0);
        self.f.global_set(Global::Rewake);
        if fused.is_some() {
            self.f.op(Instruction::Else);
        } else {
            self.f.i32(1);
            self.f.set(seen);
            self.f.op(Instruction::Br(1));
            self.f.op(Instruction::End);
        }
        // The host's `block`, after the idle hook when one is installed
        // (§14.4, "Idle hook").
        self.f.helper(Helper::IdleBlock);
        self.f.helper(Helper::WakeMark);
        if fused.is_some() {
            self.f.op(Instruction::End);
        }
        self.f.i32(1);
        self.f.set(seen);
        if fused.is_some() {
            poll(self);
        }
        self.f.op(Instruction::Br(0));
        self.f.op(Instruction::End);
        self.f.op(Instruction::End);
        self.f.get(seen);
        self.f.global_get(Global::Rewake);
        self.f.op(Instruction::I32Or);
        self.f.global_set(Global::Rewake);
        // `.Completed(value)`, which counts its own copy of the poll's
        // result; or how the cleanup ended: `.Abandoned` when the frame
        // carries `ABANDONED`, else `.Cancelled`.
        self.slot(i)?;
        self.f.helper(Helper::CanCancel);
        self.open_if();
        self.f.get(ready);
        self.open_if();
        self.variant(i, 0, &[value::Src::Locals(tmp.clone())], true)?;
        self.f.op(Instruction::Else);
        self.f.get(flags);
        self.f.i32(crate::task::ABANDONED);
        self.f.op(Instruction::I32And);
        self.open_if();
        self.new_variant(i, 2, &[])?;
        self.f.op(Instruction::Else);
        self.new_variant(i, 1, &[])?;
        self.close();
        self.close();
        self.f.op(Instruction::Else);
        self.variant(i, 0, &[value::Src::Locals(tmp.clone())], true)?;
        self.close();
        if let Some(buffer) = fused.and_then(|driven| driven.buffer) {
            self.f.get(frame);
            self.f.get(buffer);
            self.f.addr(Instruction::I32Eq);
            self.f.op(Instruction::If(BlockType::Empty));
            let drop = self.f.local(Val::I32);
            self.f.get(frame);
            self.f.op(Instruction::I32Load(mem(
                HEAP,
                crate::task::borrowed_drop(self.f.target),
                2,
            )));
            self.f.op(Instruction::LocalTee(drop));
            self.f.i32(0);
            self.f.op(Instruction::I32GeS);
            self.f.op(Instruction::If(BlockType::Empty));
            // Static shadow storage has no automatic descriptor drop. Clear the
            // callback before invoking it, so every terminal outcome drops once.
            self.f.get(frame);
            self.f.i32(-1);
            self.f.op(Instruction::I32Store(mem(
                HEAP,
                crate::task::borrowed_drop(self.f.target),
                2,
            )));
            self.f.get(frame);
            self.f.get(drop);
            let p = self.f.ptr();
            self.f.call_indirect(vec![p], vec![]);
            self.f.op(Instruction::End);
            self.f.op(Instruction::End);
        }
        Ok(())
    }

    /// A body-less method of a primitive's std impl at `self_ty`
    /// (`expr.op.std.intrinsic-method`, `expr.ord.std.intrinsic`).
    /// Load each distinct shared input once, after argument evaluation.
    /// Promotion may already have passed the value in place of an address.
    fn builtin(
        &mut self,
        i: u32,
        def: hd_base::DefId,
        op: BuiltinOp,
        self_ty: Ty,
        args: &[u32],
    ) -> StageResult<()> {
        // Runtime type dispatch uses the receiver's metadata directly.
        if op == BuiltinOp::RuntimeType {
            return self.runtime_type(i, self_ty, args[0]);
        }
        let mut saved: Vec<(u32, Option<Vec<u32>>, Ty)> = Vec::new();
        // ruled out: mono selects a bodyless declaration with a checked
        // signature. Never silently interpret an address as its referent.
        let reads = self.env().builtin_reads(def).ok_or_else(|| {
            hd_base::NotImplemented::bug(
                hd_base::Stage::Emit,
                "a builtin call without its operand signature",
            )
        })?;
        for (k, &a) in args.iter().take(64).enumerate() {
            if reads & (1 << k) == 0 {
                continue;
            }
            let Some(_) = Ref(a).as_inst() else {
                continue;
            };
            let Some((target, false)) = self.cx().reference(self.ty_of(a)) else {
                continue;
            };
            if saved.iter().any(|(b, ..)| *b == a) {
                continue;
            }
            let layout = self.ref_layout(target)?;
            let addr = self.f.local(self.f.ptr());
            self.comp(a, 0)?;
            self.f.set(addr);
            let loaded = crate::rt::ref_load(&mut self.f, self.m, addr, &layout);
            let old = self.vals.insert(a, loaded);
            let ty = self.ty(a);
            self.retyped.insert(a, target);
            saved.push((a, old, ty));
        }
        let done = self.builtin_values(i, op, self_ty, args);
        for (a, old, t) in saved {
            self.retyped.insert(a, t);
            match old {
                Some(ls) => self.vals.insert(a, ls),
                None => self.vals.remove(&a),
            };
        }
        done
    }

    /// [`Em::builtin`] on operand values: the operator's lowering or an
    /// `Ordering`.
    fn builtin_values(
        &mut self,
        i: u32,
        builtin: BuiltinOp,
        self_ty: Ty,
        args: &[u32],
    ) -> StageResult<()> {
        let t = hd_mono::layout::strip_newtype(self.pool(), self.env(), self_ty);
        let prim = matches!(self.pool().get(t), TyData::Prim(_));
        let op = match builtin {
            BuiltinOp::Add => Some(PrimOp::Add),
            BuiltinOp::Sub => Some(PrimOp::Sub),
            BuiltinOp::Mul => Some(PrimOp::Mul),
            BuiltinOp::Div => Some(PrimOp::Div),
            BuiltinOp::Rem => Some(PrimOp::Rem),
            BuiltinOp::Neg => Some(PrimOp::Neg),
            BuiltinOp::BitAnd => Some(PrimOp::BitAnd),
            BuiltinOp::BitOr => Some(PrimOp::BitOr),
            BuiltinOp::BitXor => Some(PrimOp::BitXor),
            BuiltinOp::Not => Some(PrimOp::Not),
            BuiltinOp::Shl => Some(PrimOp::Shl),
            BuiltinOp::Shr => Some(PrimOp::Shr),
            BuiltinOp::Eq => Some(PrimOp::Eq),
            _ => None,
        };
        if prim && let Some(op) = op {
            self.prim_value(op, args, self.ty(i))?;
            return self.store(i);
        }
        let (_, _, float) = self.num(t);
        if prim
            && float
            && let Some([op32, op64]) = float_unary(builtin)
        {
            self.comp(args[0], 0)?;
            self.f.op(if self.vals(t)? == [Val::F32] {
                op32
            } else {
                op64
            });
            return self.store(i);
        }
        // ruled out: mono::Cx::builtin_target and the body-less primitive
        // std declarations select only operators, runtime_type, float
        // unary methods, comparisons or copysign. Earlier cases returned.
        if builtin == BuiltinOp::Copysign && prim && float {
            self.comp(args[0], 0)?;
            self.comp(args[1], 0)?;
            self.f.op(if self.vals(t)? == [Val::F32] {
                I::F32Copysign
            } else {
                I::F64Copysign
            });
            self.store(i)
        } else if prim && matches!(builtin, BuiltinOp::Cmp | BuiltinOp::PartialCmp) {
            self.ordering(i, args, builtin == BuiltinOp::PartialCmp, float)
        } else {
            Err(hd_base::NotImplemented::bug(
                hd_base::Stage::Emit,
                "a primitive builtin operation at a non-primitive self type",
            ))
        }
    }

    /// `cmp` or `partial_cmp` of two numbers or characters: `>` minus
    /// `<`, plus one, as an `Ordering` (`Less`, `Equal`, `Greater`), which
    /// `partial_cmp` wraps in `.Some`, or `.None` when a float operand is
    /// NaN (`expr.ord.unordered`).
    fn ordering(&mut self, i: u32, args: &[u32], partial: bool, float: bool) -> StageResult<()> {
        if !partial && self.queried_ordering(i, args)? {
            return Ok(());
        }
        let ops = [args[0], args[1]];
        let tag = self.f.local(Val::I32);
        self.f.i32(1);
        self.prim_value(PrimOp::Gt, &ops, Ty::BOOL)?;
        self.f.op(I::I32Add);
        self.prim_value(PrimOp::Lt, &ops, Ty::BOOL)?;
        self.f.op(I::I32Sub);
        self.f.set(tag);
        if !partial {
            self.f.get(tag);
            return self.store(i);
        }
        // `.Some(ordering)`, whose one payload leaf is the ordering's
        // tag, or, for a NaN operand, `.None`.
        // `partial_cmp`'s result, an `Ordering?`.
        let layout = self.enum_flat(self.ty(i))?;
        let some = crate::layout::variant_steps(&layout, 1);
        let none = crate::layout::variant_steps(&layout, 0);
        let ordered = if float {
            let some = self.f.local(Val::I32);
            self.prim_value(PrimOp::Eq, &[ops[0], ops[0]], Ty::BOOL)?;
            self.prim_value(PrimOp::Eq, &[ops[1], ops[1]], Ty::BOOL)?;
            self.f.op(I::I32And);
            self.f.set(some);
            Some(some)
        } else {
            None
        };
        let mut leaf = |em: &mut Self, _: usize, _: usize| {
            em.f.get(tag);
            Ok(())
        };
        let values = &layout.mem.leaves;
        for (c, (s, n)) in some.iter().zip(&none).enumerate() {
            let s = crate::layout::value_or_zero(values, c, s.as_ref());
            self.run_steps(&s, &mut leaf)?;
            if let Some(ordered) = ordered {
                let n = crate::layout::value_or_zero(values, c, n.as_ref());
                self.run_steps(&n, &mut leaf)?;
                self.f.get(ordered);
                self.f.op(I::Select);
            }
        }
        self.store(i)
    }

    fn panic(&mut self, msg: &str) {
        self.f.helper(Helper::Panic(msg.to_owned()));
    }

    fn prim(&mut self, i: u32, word: u32, rec: u32) -> StageResult<()> {
        // ruled out: the checker writes a `PrimOp` word, and the proofs
        // only set its NONNEG and EXACT bits, which `from_u32` masks off.
        let op = PrimOp::from_u32(word).ok_or_else(|| {
            hd_base::NotImplemented::bug(hd_base::Stage::Emit, "a Prim without an operator")
        })?;
        let ops = self.rec(rec);
        if let Some(&x) = ops.first()
            && hd_layout::vector_shape(self.pool(), self.env(), self.ty_of(x)).is_some()
        {
            return self.vector_prim(i, op, &ops);
        }
        if op == PrimOp::Select {
            self.select_value(&ops, self.ty(i))?;
        } else {
            self.prim_value_of(op, &ops, self.ty(i), word)?;
        }
        self.store(i)
    }

    /// Pushes scalar `select(c, x, y)` of type `ty` (`hd_opt::select`):
    /// `c` itself, zero-extended, where `x` and `y` are an integer's 1
    /// and 0 (`InstCombine`'s `select c, 1, 0` to `zext c`), `c == 0` where
    /// they are 0 and 1, else Wasm's `select`, a conditional move.
    fn select_value(&mut self, ops: &[u32], ty: Ty) -> StageResult<()> {
        let &[c, x, y] = ops else {
            return Err(hd_base::NotImplemented::bug(
                hd_base::Stage::Emit,
                "a select without three operands",
            ));
        };
        let vals = self.vals(ty)?;
        let wide = vals.as_slice() == [Val::I64];
        let konst = |r| {
            if wide {
                self.const_i64(r)
            } else {
                self.const_u32(r).map(i64::from)
            }
        };
        let negate = match (konst(x), konst(y)) {
            (Some(1), Some(0)) => false,
            (Some(0), Some(1)) => true,
            _ => {
                for r in [x, y, c] {
                    self.comp(r, 0)?;
                }
                self.f.op(I::Select);
                return Ok(());
            }
        };
        self.comp(c, 0)?;
        if negate {
            self.f.op(I::I32Eqz);
        }
        if wide {
            self.f.op(I::I64ExtendI32U);
        }
        Ok(())
    }

    /// Pushes the value of operator `op` on `ops`, whose result has type
    /// `ty`: the `Prim` instruction and the intrinsic methods of the
    /// primitives' operator and comparison impls
    /// (`expr.op.std.intrinsic-method`) share it.
    fn prim_value(&mut self, op: PrimOp, ops: &[u32], ty: Ty) -> StageResult<()> {
        self.prim_value_of(op, ops, ty, 0)
    }

    /// [`Self::prim_value`] of a `Prim` whose operator word `word` may
    /// carry a proof: operands that are nonnegative ([`PrimOp::NONNEG`]),
    /// or a result exact in its type ([`PrimOp::EXACT`]).
    fn prim_value_of(&mut self, op: PrimOp, ops: &[u32], ty: Ty, word: u32) -> StageResult<()> {
        let nonneg = PrimOp::nonneg(word);
        let t0 = ops.first().map_or(Ty::I32, |r| self.ty_of(*r));
        let (bits, signed, float) = self.num(t0);
        let v0 = self.vals(t0)?;
        // ruled out: expr::primitive_left and builtin_target restrict
        // primitive operators to one scalar leaf (newtypes are stripped).
        assert_eq!(v0.len(), 1);
        let v = v0[0];
        let wide = v == Val::I64;
        if float && op != PrimOp::Conv {
            return self.float_value(op, ops, v);
        }
        match op {
            PrimOp::Add | PrimOp::Sub | PrimOp::Mul | PrimOp::Neg if self.wraps() => {
                self.wrapping(op, ops, bits, signed)?;
            }
            // A proven result is in range: the native operation is exact,
            // and a sub-word one is already in canonical form.
            PrimOp::Add | PrimOp::Sub | PrimOp::Mul | PrimOp::Neg if PrimOp::exact(word) => {
                self.native(op, ops, bits)?;
            }
            PrimOp::Add | PrimOp::Sub | PrimOp::Mul | PrimOp::Div | PrimOp::Rem | PrimOp::Neg => {
                self.checked(op, ops, bits, signed, nonneg)?;
            }
            PrimOp::Pow => self.int_pow(ops, bits, signed)?,
            PrimOp::Eq | PrimOp::Ne | PrimOp::Lt | PrimOp::Le | PrimOp::Gt | PrimOp::Ge => {
                for r in ops {
                    self.comp(*r, 0)?;
                }
                self.f.op(match (op, wide, signed) {
                    (PrimOp::Eq, false, _) => I::I32Eq,
                    (PrimOp::Ne, false, _) => I::I32Ne,
                    (PrimOp::Lt, false, true) => I::I32LtS,
                    (PrimOp::Lt, false, false) => I::I32LtU,
                    (PrimOp::Le, false, true) => I::I32LeS,
                    (PrimOp::Le, false, false) => I::I32LeU,
                    (PrimOp::Gt, false, true) => I::I32GtS,
                    (PrimOp::Gt, false, false) => I::I32GtU,
                    (PrimOp::Ge, false, true) => I::I32GeS,
                    (PrimOp::Ge, false, false) => I::I32GeU,
                    (PrimOp::Eq, true, _) => I::I64Eq,
                    (PrimOp::Ne, true, _) => I::I64Ne,
                    (PrimOp::Lt, true, true) => I::I64LtS,
                    (PrimOp::Lt, true, false) => I::I64LtU,
                    (PrimOp::Le, true, true) => I::I64LeS,
                    (PrimOp::Le, true, false) => I::I64LeU,
                    (PrimOp::Gt, true, true) => I::I64GtS,
                    (PrimOp::Gt, true, false) => I::I64GtU,
                    (PrimOp::Ge, true, true) => I::I64GeS,
                    _ => I::I64GeU,
                });
            }
            PrimOp::And | PrimOp::BitAnd | PrimOp::Or | PrimOp::BitOr | PrimOp::BitXor => {
                for r in ops {
                    self.comp(*r, 0)?;
                }
                self.f.op(match (op, wide) {
                    (PrimOp::And | PrimOp::BitAnd, false) => I::I32And,
                    (PrimOp::And | PrimOp::BitAnd, true) => I::I64And,
                    (PrimOp::Or | PrimOp::BitOr, false) => I::I32Or,
                    (PrimOp::Or | PrimOp::BitOr, true) => I::I64Or,
                    (_, false) => I::I32Xor,
                    (_, true) => I::I64Xor,
                });
            }
            // Bits shifted past a sub-word width are dropped, as at 32 and
            // 64 bits, so the result is brought back to canonical form.
            PrimOp::Shl => {
                self.shift(ops, bits, wide)?;
                if wide {
                    self.f.op(Instruction::I64Shl);
                } else {
                    self.f.op(Instruction::I32Shl);
                    self.wrap_to(bits, signed);
                }
            }
            PrimOp::Shr => {
                self.shift(ops, bits, wide)?;
                self.f.op(match (wide, signed) {
                    (false, true) => Instruction::I32ShrS,
                    (false, false) => Instruction::I32ShrU,
                    (true, true) => Instruction::I64ShrS,
                    (true, false) => Instruction::I64ShrU,
                });
            }
            PrimOp::Not => {
                self.comp(ops[0], 0)?;
                let stripped = hd_mono::layout::strip_newtype(self.pool(), self.env(), t0);
                if stripped == Ty::BOOL {
                    self.f.op(Instruction::I32Eqz);
                } else if wide {
                    self.f.op(Instruction::I64Const(-1));
                    self.f.op(Instruction::I64Xor);
                } else {
                    // A sign-extended value stays so under `~`; a
                    // zero-extended one flips only its own bits.
                    self.f.i32(if signed || bits >= 32 {
                        -1
                    } else {
                        width_mask(bits)
                    });
                    self.f.op(Instruction::I32Xor);
                }
            }
            PrimOp::Conv => self.convert(ops[0], v, (signed, float), ty)?,
            // ruled out: the checker writes these on `std.simd` vectors
            // alone, and `Em::prim` lowers a scalar `Select` itself.
            PrimOp::Min | PrimOp::Max | PrimOp::SatAdd | PrimOp::SatSub | PrimOp::Select => {
                return Err(hd_base::NotImplemented::bug(
                    hd_base::Stage::Emit,
                    "a lane-wise operator on a scalar",
                ));
            }
        }
        Ok(())
    }

    /// A shift's count: any unsigned type (`expr.shift.count-unsigned`),
    /// below the shifted value's width in a checked build
    /// (`types.arith.shift-count.debug`) and masked to it in a release
    /// build (`types.arith.shift-count.release`), brought to the value's
    /// width. Pushes the value, then the count.
    fn shift(&mut self, ops: &[u32], bits: u8, wide: bool) -> StageResult<()> {
        self.comp(ops[0], 0)?;
        // An unsigned integer, one value.
        let cv = self.vals(self.ty_of(ops[1]))?[0];
        let n = self.f.local(cv);
        self.comp(ops[1], 0)?;
        self.f.set(n);
        self.f.get(n);
        let c64 = cv == Val::I64;
        if self.wraps() {
            if bits < 32 {
                if c64 {
                    self.f.op(Instruction::I64Const(i64::from(bits) - 1));
                    self.f.op(Instruction::I64And);
                } else {
                    self.f.i32(i32::from(bits) - 1);
                    self.f.op(Instruction::I32And);
                }
            }
        } else {
            if c64 {
                self.f.op(Instruction::I64Const(i64::from(bits)));
                self.f.op(Instruction::I64GeU);
            } else {
                self.f.i32(i32::from(bits));
                self.f.op(Instruction::I32GeU);
            }
            self.trap_if("invalid-shift: shift count out of range");
            self.f.get(n);
        }
        // Equal-width counts already have the required representation.
        if c64 != wide {
            self.f.op(if wide {
                Instruction::I64ExtendI32U
            } else {
                Instruction::I32WrapI64
            });
        }
        Ok(())
    }

    /// A numeric cast of `op` from layout `from` to type `ty`
    /// (`types.cast.*`); no cast panics (`types.cast.no-panic`).
    fn convert(
        &mut self,
        op: u32,
        from: Val,
        (signed, float): (bool, bool),
        ty: Ty,
    ) -> StageResult<()> {
        // A number, one value.
        let to = self.vals(ty)?[0];
        let (tbits, tsigned, tfloat) = self.num(ty);
        self.comp(op, 0)?;
        match (from, to) {
            (Val::I32, Val::I64) => self.extend(signed),
            (Val::I64, Val::I32) => self.f.op(I::I32WrapI64),
            (Val::I32, Val::F32) => self.f.op(if signed {
                I::F32ConvertI32S
            } else {
                I::F32ConvertI32U
            }),
            (Val::I64, Val::F32) => self.f.op(if signed {
                I::F32ConvertI64S
            } else {
                I::F32ConvertI64U
            }),
            (Val::I32, Val::F64) => self.f.op(if signed {
                I::F64ConvertI32S
            } else {
                I::F64ConvertI32U
            }),
            (Val::I64, Val::F64) => self.f.op(if signed {
                I::F64ConvertI64S
            } else {
                I::F64ConvertI64U
            }),
            (Val::F32, Val::F64) => self.f.op(I::F64PromoteF32),
            (Val::F64, Val::F32) => self.f.op(I::F32DemoteF64),
            (Val::F32 | Val::F64, Val::I32 | Val::I64) => {
                self.float_to_int(from, tbits, tsigned);
            }
            (Val::I32, Val::I32)
            | (Val::I64, Val::I64)
            | (Val::F32, Val::F32)
            | (Val::F64, Val::F64) => {}
            // ruled out: a vector's cast is lane-wise, never a scalar's.
            (Val::V128, _) | (_, Val::V128) => {
                return Err(hd_base::NotImplemented::bug(
                    hd_base::Stage::Emit,
                    "a scalar cast of a vector",
                ));
            }
        }
        // An integer cast keeps the target's low bits (`types.cast.wrap`).
        if !tfloat && !float {
            self.wrap_to(tbits, tsigned);
        }
        Ok(())
    }

    /// Truncates the float on the stack toward zero and saturates it to
    /// the integer type of `bits` and `signed` (`types.cast.saturate`).
    fn float_to_int(&mut self, from: Val, bits: u8, signed: bool) {
        let single = from == Val::F32;
        self.f.op(match (bits, single, signed) {
            (64, true, true) => I::I64TruncSatF32S,
            (64, true, false) => I::I64TruncSatF32U,
            (64, false, true) => I::I64TruncSatF64S,
            (64, false, false) => I::I64TruncSatF64U,
            (32, true, true) => I::I32TruncSatF32S,
            (32, true, false) => I::I32TruncSatF32U,
            (32, false, true) => I::I32TruncSatF64S,
            (32, false, false) => I::I32TruncSatF64U,
            (_, true, _) => I::I32TruncSatF32S,
            (_, false, _) => I::I32TruncSatF64S,
        });
        if bits >= 32 {
            return;
        }
        let (lo, hi) = if signed {
            (-(1i32 << (bits - 1)), (1i32 << (bits - 1)) - 1)
        } else {
            (0, width_mask(bits))
        };
        let v = self.f.local(Val::I32);
        self.f.set(v);
        for (bound, cmp) in [(lo, I::I32LtS), (hi, I::I32GtS)] {
            self.f.i32(bound);
            self.f.get(v);
            self.f.get(v);
            self.f.i32(bound);
            self.f.op(cmp);
            self.f.op(I::Select);
            self.f.set(v);
        }
        self.f.get(v);
    }

    /// The full unsigned product, as Wasm wide arithmetic and Go's
    /// `math/bits.Mul64` compute it. The intrinsic accepts only `u64`.
    /// ruled out: missing operands or other word widths fail the signature table.
    /// cost: O(1), two fixed operand splits and four fixed limb products;
    /// no walk, retry, or input-dependent allocation.
    fn widening_mul(&mut self, i: u32, args: &[u32]) -> StageResult<()> {
        if self.input.features.wide_arithmetic {
            self.push(args[0])?;
            self.push(args[1])?;
            self.f.op(I::I64MulWideU);
            return self.store(i);
        }
        let [a0, a1, b0, b1] = std::array::from_fn(|_| self.f.local(Val::I64));
        let [p00, p01, p10, middle] = std::array::from_fn(|_| self.f.local(Val::I64));
        for (arg, low, high) in [(args[0], a0, a1), (args[1], b0, b1)] {
            self.push(arg)?;
            self.f.op(I::I64Const(0xffff_ffff));
            self.f.op(I::I64And);
            self.f.set(low);
            self.push(arg)?;
            self.f.op(I::I64Const(32));
            self.f.op(I::I64ShrU);
            self.f.set(high);
        }
        for (a, b, product) in [(a0, b0, p00), (a0, b1, p01), (a1, b0, p10)] {
            self.f.get(a);
            self.f.get(b);
            self.f.op(I::I64Mul);
            self.f.set(product);
        }
        self.f.get(p00);
        self.f.op(I::I64Const(32));
        self.f.op(I::I64ShrU);
        for product in [p01, p10] {
            self.f.get(product);
            self.f.op(I::I64Const(0xffff_ffff));
            self.f.op(I::I64And);
            self.f.op(I::I64Add);
        }
        self.f.set(middle);
        self.f.get(middle);
        self.f.op(I::I64Const(32));
        self.f.op(I::I64Shl);
        self.f.get(p00);
        self.f.op(I::I64Const(0xffff_ffff));
        self.f.op(I::I64And);
        self.f.op(I::I64Or);
        self.f.get(a1);
        self.f.get(b1);
        self.f.op(I::I64Mul);
        for product in [p01, p10, middle] {
            self.f.get(product);
            self.f.op(I::I64Const(32));
            self.f.op(I::I64ShrU);
            self.f.op(I::I64Add);
        }
        self.store(i)
    }

    /// Brings an `i32` holding a `bits`-wide integer's low bits back to
    /// canonical form: sign-extended when `signed`, zero-extended otherwise.
    fn wrap_to(&mut self, bits: u8, signed: bool) {
        // Only 8- and 16-bit targets need a repair in an i32.
        if !matches!(bits, 8 | 16) {
            return;
        }
        if signed {
            self.f.op(if bits == 8 {
                Instruction::I32Extend8S
            } else {
                Instruction::I32Extend16S
            });
        } else {
            self.f.i32(width_mask(bits));
            self.f.op(Instruction::I32And);
        }
    }

    /// Float operations and comparisons (`expr.float.basic`): power and
    /// remainder call their ordinary `std.num` implementations because
    /// Wasm has no instructions for them.
    fn float_value(&mut self, op: PrimOp, ops: &[u32], v: Val) -> StageResult<()> {
        let single = v == Val::F32;
        if matches!(op, PrimOp::Pow | PrimOp::Rem) {
            // Power uses its operand width's libm, as the inherent powf does.
            // Only remainder widens: f64's exact significand subtraction also
            // gives the exact f32 remainder before narrowing.
            let widen = single && op == PrimOp::Rem;
            for r in ops {
                self.comp(*r, 0)?;
                if widen {
                    self.f.op(I::F64PromoteF32);
                }
            }
            let key = if op == PrimOp::Pow {
                if single {
                    self.input.float_ops.pow_f32
                } else {
                    self.input.float_ops.pow
                }
            } else {
                self.input.float_ops.rem
            };
            // ruled out: a missing key. Collection follows every floating
            // operator's implicit std call after generic/closure substitution.
            self.f.call(Sym::Inst(required(
                key,
                "collection recorded the floating operator's std implementation",
            )));
            if widen {
                self.f.op(I::F32DemoteF64);
            }
            return Ok(());
        }
        for r in ops {
            self.comp(*r, 0)?;
        }
        self.f.op(match (op, single) {
            (PrimOp::Neg, false) => I::F64Neg,
            (PrimOp::Add, false) => I::F64Add,
            (PrimOp::Sub, false) => I::F64Sub,
            (PrimOp::Mul, false) => I::F64Mul,
            (PrimOp::Div, false) => I::F64Div,
            (PrimOp::Eq, false) => I::F64Eq,
            (PrimOp::Ne, false) => I::F64Ne,
            (PrimOp::Lt, false) => I::F64Lt,
            (PrimOp::Le, false) => I::F64Le,
            (PrimOp::Gt, false) => I::F64Gt,
            (PrimOp::Ge, false) => I::F64Ge,
            (PrimOp::Neg, true) => I::F32Neg,
            (PrimOp::Add, true) => I::F32Add,
            (PrimOp::Sub, true) => I::F32Sub,
            (PrimOp::Mul, true) => I::F32Mul,
            (PrimOp::Div, true) => I::F32Div,
            (PrimOp::Eq, true) => I::F32Eq,
            (PrimOp::Ne, true) => I::F32Ne,
            (PrimOp::Lt, true) => I::F32Lt,
            (PrimOp::Le, true) => I::F32Le,
            (PrimOp::Gt, true) => I::F32Gt,
            (PrimOp::Ge, true) => I::F32Ge,
            // ruled out: `&&`, `||` and `!` on a float, and the bit and
            // shift operators, fail checking: only `bool` and the sealed
            // `Integer` types implement them (`trait.sealed.integer`), and
            // `Conv` and `Pow`/`Rem` are lowered above.
            (
                PrimOp::And
                | PrimOp::Or
                | PrimOp::BitAnd
                | PrimOp::BitOr
                | PrimOp::BitXor
                | PrimOp::Shl
                | PrimOp::Shr
                | PrimOp::Not
                | PrimOp::Conv
                | PrimOp::Rem
                | PrimOp::Pow
                | PrimOp::Min
                | PrimOp::Max
                | PrimOp::SatAdd
                | PrimOp::SatSub
                | PrimOp::Select,
                _,
            ) => unreachable!("ruled out: the operator {op:?} on a float"),
        });
        Ok(())
    }

    /// Release-build `+`, `-`, `*` and unary `-` (`types.arith.release`):
    /// the native operation, brought back to a sub-word type's canonical
    /// form. Division and remainder stay checked (`types.arith.always`).
    fn wrapping(&mut self, op: PrimOp, ops: &[u32], bits: u8, signed: bool) -> StageResult<()> {
        self.native(op, ops, bits)?;
        self.wrap_to(bits, signed);
        Ok(())
    }

    /// `+`, `-`, `*` or unary `-` as the native operation at the operands'
    /// Wasm width, with no overflow test and no repair of a sub-word result.
    fn native(&mut self, op: PrimOp, ops: &[u32], bits: u8) -> StageResult<()> {
        let wide = bits == 64;
        if op == PrimOp::Neg {
            self.f.op(if wide {
                Instruction::I64Const(0)
            } else {
                Instruction::I32Const(0)
            });
            self.comp(ops[0], 0)?;
        } else {
            self.comp(ops[0], 0)?;
            self.comp(ops[1], 0)?;
        }
        self.f.op(match (op, wide) {
            (PrimOp::Add, true) => I::I64Add,
            (PrimOp::Mul, true) => I::I64Mul,
            (_, true) => I::I64Sub,
            (PrimOp::Add, false) => I::I32Add,
            (PrimOp::Mul, false) => I::I32Mul,
            (_, false) => I::I32Sub,
        });
        Ok(())
    }

    /// Checked integer arithmetic (`types.arith.checked`): sub-word widths
    /// compute exactly in `i32` and 32-bit widths in `i64`, each checked
    /// against the type's range; 64-bit widths test the native result.
    fn checked(
        &mut self,
        op: PrimOp,
        ops: &[u32],
        bits: u8,
        signed: bool,
        nonneg: bool,
    ) -> StageResult<()> {
        // An unsigned quotient or remainder is never larger than its
        // dividend, so it needs only the zero check, at its own width; so
        // is a signed one of two operands a proof showed nonnegative
        // (`PrimOp::NONNEG`), whose bits are the unsigned operands'.
        if matches!(op, PrimOp::Div | PrimOp::Rem) && (nonneg || !signed && bits <= 32) {
            return self.unsigned_divide(op, ops, bits == 64, nonneg && bits <= 32);
        }
        // `MIN / -1` is the one signed quotient outside its type
        // (`types.arith.min-division`): any other constant divisor but 0
        // divides at the operands' own width, unchecked.
        if op == PrimOp::Div
            && signed
            && self
                .const_int(ops[1], bits, true)
                .is_some_and(|c| c != 0 && c != -1)
        {
            self.comp(ops[0], 0)?;
            self.comp(ops[1], 0)?;
            self.f.op(if bits == 64 { I::I64DivS } else { I::I32DivS });
            return Ok(());
        }
        // A remainder's magnitude is below its divisor's, so it always
        // fits the operand width (`types.arith.min-remainder`): the native
        // operation at that width, with only the zero check, which a
        // nonzero constant divisor makes unnecessary.
        if op == PrimOp::Rem {
            let wide = bits == 64;
            let nonzero = if wide {
                self.const_i64(ops[1]).is_some_and(|c| c != 0)
            } else {
                self.const_u32(ops[1]).is_some_and(|c| c != 0)
            };
            self.comp(ops[0], 0)?;
            if nonzero {
                self.comp(ops[1], 0)?;
            } else {
                let y = self.f.local(if wide { Val::I64 } else { Val::I32 });
                self.comp(ops[1], 0)?;
                self.f.set(y);
                self.f.get(y);
                self.zero_check(wide);
                self.f.get(y);
            }
            self.f.op(match (wide, signed) {
                (true, true) => I::I64RemS,
                (true, false) => I::I64RemU,
                (false, true) => I::I32RemS,
                (false, false) => I::I32RemU,
            });
            return Ok(());
        }
        if matches!(op, PrimOp::Add | PrimOp::Sub | PrimOp::Mul | PrimOp::Neg)
            && self.checked_by_constant(op, ops, bits, signed)?
        {
            return Ok(());
        }
        let wide = bits == 64;
        let in64 = bits >= 32;
        let exact = if in64 { Val::I64 } else { Val::I32 };
        let (x, y, r) = (
            self.f.local(exact),
            self.f.local(exact),
            self.f.local(exact),
        );
        let (lhs, rhs) = if op == PrimOp::Neg {
            (None, ops[0])
        } else {
            (Some(ops[0]), ops[1])
        };
        for (src, dst) in [(lhs, x), (Some(rhs), y)] {
            match src {
                Some(v) => {
                    self.comp(v, 0)?;
                    if bits == 32 {
                        self.extend(signed);
                    }
                }
                None => self.f.op(if in64 {
                    Instruction::I64Const(0)
                } else {
                    Instruction::I32Const(0)
                }),
            }
            self.f.set(dst);
        }
        if matches!(op, PrimOp::Div | PrimOp::Rem) {
            self.f.get(y);
            self.zero_check(in64);
        }
        // `MIN / -1` overflows in every build (`types.arith.min-division`);
        // at 64 bits it is tested before `i64.div_s`, which would trap.
        if wide && signed && op == PrimOp::Div {
            self.f.get(x);
            self.f.op(Instruction::I64Const(i64::MIN));
            self.f.op(Instruction::I64Eq);
            self.f.get(y);
            self.f.op(Instruction::I64Const(-1));
            self.f.op(Instruction::I64Eq);
            self.f.op(Instruction::I32And);
            self.trap_if("integer-overflow: integer overflow");
        }
        self.f.get(x);
        self.f.get(y);
        self.f.op(match (op, signed, in64) {
            (PrimOp::Add, _, true) => I::I64Add,
            (PrimOp::Sub | PrimOp::Neg, _, true) => I::I64Sub,
            (PrimOp::Mul, _, true) => I::I64Mul,
            (PrimOp::Div, true, true) => I::I64DivS,
            (PrimOp::Div, false, true) => I::I64DivU,
            (PrimOp::Rem, true, true) => I::I64RemS,
            (_, _, true) => I::I64RemU,
            (PrimOp::Add, _, false) => I::I32Add,
            (PrimOp::Sub | PrimOp::Neg, _, false) => I::I32Sub,
            (PrimOp::Mul, _, false) => I::I32Mul,
            (PrimOp::Div, true, false) => I::I32DivS,
            (PrimOp::Div, false, false) => I::I32DivU,
            (PrimOp::Rem, true, false) => I::I32RemS,
            (_, _, false) => I::I32RemU,
        });
        self.f.set(r);
        self.int_overflow(op, bits, signed, (x, y, r));
        self.trap_if("integer-overflow: integer overflow");
        self.f.get(r);
        if bits == 32 {
            self.f.op(I::I32WrapI64);
        }
        Ok(())
    }

    /// An unsigned `/` or `%` at the operands' width (`wide`: 64 bits):
    /// only a divisor that may be zero is checked, a power of two is a
    /// shift or a mask, and where the dividend is below 2^31 (`small`)
    /// and the pipeline asks ([`crate::Input::mul_divide`]), another
    /// constant divisor is a multiply and shift ([`magic31`]).
    fn unsigned_divide(
        &mut self,
        op: PrimOp,
        ops: &[u32],
        wide: bool,
        small: bool,
    ) -> StageResult<()> {
        let div = op == PrimOp::Div;
        let c = if wide {
            self.const_i64(ops[1]).map(i64::cast_unsigned)
        } else {
            self.const_u32(ops[1]).map(u64::from)
        };
        let Some(c) = c.filter(|c| *c != 0) else {
            let y = self.f.local(if wide { Val::I64 } else { Val::I32 });
            self.comp(ops[0], 0)?;
            self.comp(ops[1], 0)?;
            self.f.set(y);
            self.f.get(y);
            self.zero_check(wide);
            self.f.get(y);
            self.f.op(match (div, wide) {
                (true, false) => I::I32DivU,
                (false, false) => I::I32RemU,
                (true, true) => I::I64DivU,
                (false, true) => I::I64RemU,
            });
            return Ok(());
        };
        let konst = |em: &mut Self, v: u64| {
            em.f.op(if wide {
                I::I64Const(v.cast_signed())
            } else {
                I::I32Const(low_u32(v).cast_signed())
            });
        };
        if c.is_power_of_two() {
            self.comp(ops[0], 0)?;
            konst(
                self,
                if div {
                    u64::from(c.trailing_zeros())
                } else {
                    c - 1
                },
            );
            self.f.op(match (div, wide) {
                (true, false) => I::I32ShrU,
                (false, false) => I::I32And,
                (true, true) => I::I64ShrU,
                (false, true) => I::I64And,
            });
            return Ok(());
        }
        if small
            && self.input.mul_divide()
            && let Some((m, shift)) = magic31(low_u32(c))
        {
            let x = self.f.local(Val::I32);
            self.comp(ops[0], 0)?;
            if !div {
                self.f.op(I::LocalTee(x));
                self.f.get(x);
            }
            self.f.op(I::I64ExtendI32U);
            self.f.op(I::I64Const(m.cast_signed()));
            self.f.op(I::I64Mul);
            self.f.op(I::I64Const(i64::from(shift)));
            self.f.op(I::I64ShrU);
            self.f.op(I::I32WrapI64);
            if !div {
                konst(self, c);
                self.f.op(I::I32Mul);
                self.f.op(I::I32Sub);
            }
            return Ok(());
        }
        self.comp(ops[0], 0)?;
        konst(self, c);
        self.f.op(match (div, wide) {
            (true, false) => I::I32DivU,
            (false, false) => I::I32RemU,
            (true, true) => I::I64DivU,
            (false, true) => I::I64RemU,
        });
        Ok(())
    }

    /// Checked `+`, `-`, `*` or unary `-` with a constant operand (unary
    /// `-x` is `0 - x`). The result overflows exactly when the other
    /// operand leaves a range known at compile time, so one range test
    /// before the native operation at the operand's own width checks it,
    /// and the native result is then exact. Emits nothing and returns
    /// false when neither operand is a constant.
    fn checked_by_constant(
        &mut self,
        op: PrimOp,
        ops: &[u32],
        bits: u8,
        signed: bool,
    ) -> StageResult<bool> {
        let (c, var, c_left) = if op == PrimOp::Neg {
            (0, ops[0], true)
        } else {
            match (
                self.const_int(ops[0], bits, signed),
                self.const_int(ops[1], bits, signed),
            ) {
                (_, Some(c)) => (c, ops[0], false),
                (Some(c), None) => (c, ops[1], true),
                (None, None) => return Ok(false),
            }
        };
        let wide = bits == 64;
        let v = self.f.local(if wide { Val::I64 } else { Val::I32 });
        self.comp(var, 0)?;
        self.f.set(v);
        let (min, max) = int_range(bits, signed);
        let (lo, hi) = operand_range(op, c, c_left, (min, max));
        let konst = |em: &mut Self, n: i128| em.f.op(integer_const(n, wide));
        if (lo, hi) != (min, max) {
            self.f.get(v);
            if lo == min {
                konst(self, hi);
                self.f.op(match (signed, wide) {
                    (true, true) => I::I64GtS,
                    (false, true) => I::I64GtU,
                    (true, false) => I::I32GtS,
                    (false, false) => I::I32GtU,
                });
            } else if hi == max {
                konst(self, lo);
                self.f.op(match (signed, wide) {
                    (true, true) => I::I64LtS,
                    (false, true) => I::I64LtU,
                    (true, false) => I::I32LtS,
                    (false, false) => I::I32LtU,
                });
            } else {
                // `lo <= v <= hi` as one unsigned test of `v - lo`.
                konst(self, lo);
                self.f.op(if wide { I::I64Sub } else { I::I32Sub });
                konst(self, hi - lo);
                self.f.op(if wide { I::I64GtU } else { I::I32GtU });
            }
            self.trap_if("integer-overflow: integer overflow");
        }
        if c_left {
            konst(self, c);
            self.f.get(v);
        } else {
            self.f.get(v);
            konst(self, c);
        }
        self.f.op(match (op, wide) {
            (PrimOp::Add, true) => I::I64Add,
            (PrimOp::Mul, true) => I::I64Mul,
            (_, true) => I::I64Sub,
            (PrimOp::Add, false) => I::I32Add,
            (PrimOp::Mul, false) => I::I32Mul,
            (_, false) => I::I32Sub,
        });
        Ok(true)
    }

    /// The value of constant `r` of a `bits`-wide integer type, read from
    /// its low `bits` bits.
    fn const_int(&self, r: u32, bits: u8, signed: bool) -> Option<i128> {
        let raw = if bits == 64 {
            self.const_i64(r)?.cast_unsigned()
        } else {
            u64::from(self.const_u32(r)?)
        };
        let low = raw & (u64::MAX >> (64 - bits));
        Some(if signed && low >> (bits - 1) == 1 {
            i128::from(low) - (1i128 << bits)
        } else {
            i128::from(low)
        })
    }

    /// Whether a computed integer result exceeds its declared width.
    fn int_overflow(&mut self, op: PrimOp, bits: u8, signed: bool, (x, y, r): (u32, u32, u32)) {
        let wide = bits == 64;
        let in64 = bits >= 32;
        if wide {
            self.wide_overflow(op, signed, (x, y, r));
        } else {
            // The exact result against the type's range; an unsigned result
            // below zero reads as a large unsigned value.
            let (lo, hi): (i64, i64) = if signed {
                (-(1i64 << (bits - 1)), (1i64 << (bits - 1)) - 1)
            } else {
                (0, (1i64 << bits) - 1)
            };
            // Sub-word bounds fit i32; 32-bit bounds use i64. Preserve their
            // exact bits with the same typed constant emitter as other bounds.
            let bound = |em: &mut Self, v: i64| em.f.op(integer_const(i128::from(v), in64));
            self.f.get(r);
            bound(self, hi);
            self.f.op(match (signed, in64) {
                (true, true) => I::I64GtS,
                (false, true) => I::I64GtU,
                (true, false) => I::I32GtS,
                (false, false) => I::I32GtU,
            });
            if signed {
                self.f.get(r);
                bound(self, lo);
                self.f.op(if in64 { I::I64LtS } else { I::I32LtS });
                self.f.op(I::I32Or);
            }
        }
    }

    /// Integer power by repeated squaring, checking only products needed
    /// for the result. Exponents use their full unsigned width.
    fn int_pow(&mut self, ops: &[u32], bits: u8, signed: bool) -> StageResult<()> {
        let exact = if bits >= 32 { Val::I64 } else { Val::I32 };
        let (base, acc, product) = (
            self.f.local(exact),
            self.f.local(exact),
            self.f.local(exact),
        );
        let exponent = self.f.local(Val::I64);
        self.comp(ops[0], 0)?;
        if bits == 32 {
            self.extend(signed);
        }
        self.f.set(base);
        self.comp(ops[1], 0)?;
        // ruled out: the exponent's own value class, not an address test.
        // ast-grep-ignore: wasm-address-class
        if self.vals(self.ty_of(ops[1]))? == [Val::I32] {
            self.f.op(I::I64ExtendI32U);
        }
        self.f.set(exponent);
        self.f.op(if exact == Val::I64 {
            I::I64Const(1)
        } else {
            I::I32Const(1)
        });
        self.f.set(acc);
        self.f.op(I::Block(BlockType::Empty));
        self.f.op(I::Loop(BlockType::Empty));
        self.f.get(exponent);
        self.f.op(I::I64Const(1));
        self.f.op(I::I64And);
        self.f.op(I::I64Eqz);
        self.f.op(I::I32Eqz);
        self.f.op(I::If(BlockType::Empty));
        self.pow_mul(bits, signed, (acc, base, product));
        self.f.get(product);
        self.f.set(acc);
        self.f.op(I::End);
        self.f.get(exponent);
        self.f.op(I::I64Const(1));
        self.f.op(I::I64ShrU);
        self.f.set(exponent);
        self.f.get(exponent);
        self.f.op(I::I64Eqz);
        self.f.op(I::BrIf(1));
        self.pow_mul(bits, signed, (base, base, product));
        self.f.get(product);
        self.f.set(base);
        self.f.op(I::Br(0));
        self.f.op(I::End);
        self.f.op(I::End);
        self.f.get(acc);
        if bits == 32 {
            self.f.op(I::I32WrapI64);
        }
        if self.wraps() {
            self.wrap_to(bits, signed);
        }
        Ok(())
    }

    fn pow_mul(&mut self, bits: u8, signed: bool, (x, y, r): (u32, u32, u32)) {
        self.f.get(x);
        self.f.get(y);
        self.f.op(if bits >= 32 { I::I64Mul } else { I::I32Mul });
        self.f.set(r);
        if !self.wraps() {
            self.int_overflow(PrimOp::Mul, bits, signed, (x, y, r));
            self.trap_if("integer-overflow: integer overflow");
        }
    }

    /// Whether the 64-bit `r = x op y` overflowed, as an `i32` on the
    /// stack.
    fn wide_overflow(&mut self, op: PrimOp, signed: bool, (x, y, r): (u32, u32, u32)) {
        match (op, signed) {
            (PrimOp::Add, true) => {
                for i in [I::LocalGet(x), I::LocalGet(r), I::I64Xor] {
                    self.f.op(i);
                }
                for i in [I::LocalGet(y), I::LocalGet(r), I::I64Xor, I::I64And] {
                    self.f.op(i);
                }
                self.f.op(I::I64Const(0));
                self.f.op(I::I64LtS);
            }
            (PrimOp::Sub | PrimOp::Neg, true) => {
                for i in [I::LocalGet(x), I::LocalGet(y), I::I64Xor] {
                    self.f.op(i);
                }
                for i in [I::LocalGet(x), I::LocalGet(r), I::I64Xor, I::I64And] {
                    self.f.op(i);
                }
                self.f.op(I::I64Const(0));
                self.f.op(I::I64LtS);
            }
            (PrimOp::Add, false) => {
                for i in [I::LocalGet(r), I::LocalGet(x), I::I64LtU] {
                    self.f.op(i);
                }
            }
            (PrimOp::Sub | PrimOp::Neg, false) => {
                for i in [I::LocalGet(x), I::LocalGet(y), I::I64LtU] {
                    self.f.op(i);
                }
            }
            // Operands that both fit 32 bits (signed or unsigned, as the
            // type) cannot overflow, and are tested without dividing.
            // Otherwise one operand `d` is outside that range, so neither
            // 0 nor -1, and the product overflowed when `r / d` is not the
            // other operand.
            (PrimOp::Mul, _) => {
                let small = self.f.local(Val::I32);
                let narrow = |em: &mut Self, v: u32| {
                    em.f.get(v);
                    if signed {
                        em.f.op(I::I64Const(1 << 31));
                        em.f.op(I::I64Add);
                    }
                };
                narrow(self, x);
                narrow(self, y);
                self.f.op(I::I64Or);
                self.f.op(I::I64Const(32));
                self.f.op(I::I64ShrU);
                self.f.op(I::I64Eqz);
                self.f
                    .op(I::If(BlockType::Result(wasm_encoder::ValType::I32)));
                self.f.i32(0);
                self.f.op(I::Else);
                narrow(self, x);
                self.f.op(I::I64Const(32));
                self.f.op(I::I64ShrU);
                self.f.op(I::I64Eqz);
                self.f.set(small);
                self.f.get(r);
                for i in [
                    I::LocalGet(y),
                    I::LocalGet(x),
                    I::LocalGet(small),
                    I::Select,
                ] {
                    self.f.op(i);
                }
                self.f.op(if signed { I::I64DivS } else { I::I64DivU });
                for i in [
                    I::LocalGet(x),
                    I::LocalGet(y),
                    I::LocalGet(small),
                    I::Select,
                ] {
                    self.f.op(i);
                }
                self.f.op(I::I64Ne);
                self.f.op(I::End);
            }
            // Division and remainder overflow only at `MIN / -1`, tested
            // before the division.
            _ => self.f.i32(0),
        }
    }
}

/// The low Wasm32 word of a constant's stored bits.
#[must_use]
pub fn low_u32(bits: u64) -> u32 {
    let [a, b, c, d, ..] = bits.to_le_bytes();
    u32::from_le_bytes([a, b, c, d])
}

/// An integer constant, retaining the target word's two's-complement bits.
#[must_use]
pub fn integer_const(value: i128, wide: bool) -> I {
    let [a, b, c, d, e, f, g, h, ..] = value.to_le_bytes();
    if wide {
        I::I64Const(i64::from_le_bytes([a, b, c, d, e, f, g, h]))
    } else {
        I::I32Const(i32::from_le_bytes([a, b, c, d]))
    }
}

/// The smallest and largest value of a `bits`-wide integer type.
#[must_use]
pub const fn int_range(bits: u8, signed: bool) -> (i128, i128) {
    if signed {
        (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
    } else {
        (0, (1i128 << bits) - 1)
    }
}

/// The values of `x` for which `x op c` (`c op x` when `c_left`) stays in
/// the type's range `(min, max)`; `op` is `+`, `-`, `*`, or unary `-`
/// read as `0 - x`. The set is one interval, since each operation is
/// monotonic in `x`.
#[must_use]
pub fn operand_range(op: PrimOp, c: i128, c_left: bool, (min, max): (i128, i128)) -> (i128, i128) {
    let floor = |a: i128, b: i128| {
        let q = a / b;
        if a % b != 0 && (a < 0) != (b < 0) {
            q - 1
        } else {
            q
        }
    };
    let ceil = |a: i128, b: i128| {
        let q = a / b;
        if a % b != 0 && (a < 0) == (b < 0) {
            q + 1
        } else {
            q
        }
    };
    let (lo, hi) = match op {
        PrimOp::Add => (min - c, max - c),
        _ if op != PrimOp::Mul && c_left => (c - max, c - min),
        PrimOp::Sub => (min + c, max + c),
        _ if c == 0 => (min, max),
        _ if c > 0 => (ceil(min, c), floor(max, c)),
        _ => (ceil(max, c), floor(min, c)),
    };
    (lo.max(min), hi.min(max))
}

/// The mask of a sub-word width's bits.
const fn width_mask(bits: u8) -> i32 {
    (1i32 << bits) - 1
}

/// The one-instruction lowering of a float method that takes only its
/// receiver, at `f32` and at `f64`: Wasm's `abs`, `trunc`, `floor`,
/// `ceil`, `nearest` (ties to even) and `sqrt`. `None` for another operation.
fn float_unary(op: BuiltinOp) -> Option<[I; 2]> {
    Some(match op {
        BuiltinOp::Abs => [I::F32Abs, I::F64Abs],
        BuiltinOp::Trunc => [I::F32Trunc, I::F64Trunc],
        BuiltinOp::Floor => [I::F32Floor, I::F64Floor],
        BuiltinOp::Ceil => [I::F32Ceil, I::F64Ceil],
        BuiltinOp::RoundTiesEven => [I::F32Nearest, I::F64Nearest],
        BuiltinOp::Sqrt => [I::F32Sqrt, I::F64Sqrt],
        _ => return None,
    })
}

/// The multiplier `m` and shift `s` with `x / c == (x * m) >> s` for
/// every `x` below 2^31: Granlund and Montgomery's round-up method
/// ("Division by Invariant Integers using Multiplication", 1994, Thm.
/// 4.2) at a 31-bit dividend. The least `s >= 32` with `m = ceil(2^s /
/// c)` and `m * c - 2^s <= 2^(s - 31)` exists below 63 for every `c`
/// from 1 to 2^31, and gives `m <= 2^32`, so the 64-bit product cannot
/// wrap; `None` past 63 would mean a divisor outside that range. A 32-bit
/// dividend needs a 33-bit `m` for some divisors, which is why
/// Cranelift's `i32.rem_u` lowering adds a fixup step.
#[must_use]
pub fn magic31(c: u32) -> Option<(u64, u32)> {
    let c = u128::from(c.max(1));
    (32..64).find_map(|s| {
        let m = (1u128 << s).div_ceil(c);
        (m * c - (1u128 << s) <= 1u128 << (s - 31))
            .then(|| u64::try_from(m).ok().map(|m| (m, s)))
            .flatten()
    })
}
