//! Promoted arguments (§23.40, #1151): a read-only reference to a
//! caller's local that a call takes by value instead. Such a `Ref` is a
//! read of its place, of the referent's type, and its local needs no
//! memory for it.

use crate::Reads as _;
use hd_base::{HashMap, InstId};
use hd_mono::{Sub, Target, TargetKind};
use hd_tir::ir::{Body, Ref, Tag, u32_of};
use hd_tir::own::promote::{Promotion, changed_in_place};

use super::Em;
use crate::Input;
use crate::module::Module;

/// Final instance-TIR records; boundary annotations do not clone a body's
/// instruction columns. Sibling sub-bodies share their one TIR plan.
#[derive(Default)]
pub struct Settled {
    pub bodies: HashMap<InstId, std::sync::Arc<Body>>,
    pub boundaries: HashMap<InstId, Settle>,
}

/// One instance's group of [`settled`]: what settling its body read of
/// other bodies (`crate::recorded`), and its boundary, planned by the
/// first of the group's instances to emit ([`Settle::boundary`]). A link
/// that takes a unit from the store plans no boundary for it.
#[derive(Clone)]
pub struct Settle(std::sync::Arc<Group>);

struct Group {
    item: hd_base::DefId,
    /// The group's first sub-body's instance, whose calls choose its
    /// boundary's inputs.
    root: Option<InstId>,
    reads: crate::SummaryReads,
    boundary: std::sync::OnceLock<(
        std::sync::Arc<hd_tir::own::boundary::Boundary>,
        crate::SummaryReads,
    )>,
}

impl Settle {
    /// The group's boundary over its settled body `b`, planned on first
    /// use; each instance's emission reads what settling and planning
    /// read (`crate::absorb`). One plan per group, as [`settled`] made
    /// eagerly before (#3342).
    pub(crate) fn boundary(
        &self,
        input: &Input<'_>,
        b: &Body,
    ) -> std::sync::Arc<hd_tir::own::boundary::Boundary> {
        let g = &self.0;
        crate::absorb(input, &g.reads);
        let (boundary, reads) = g.boundary.get_or_init(|| {
            crate::recorded(input, || {
                crate::work::boundary_plan();
                plan_group(input, b, g.item, g.root)
            })
        });
        crate::absorb(input, reads);
        std::sync::Arc::clone(boundary)
    }
}

/// Collection facts selecting the TIR boundary pass, shared with generated
/// call bodies. Type ownership and loan decisions belong to that TIR pass.
pub(super) fn boundary_inputs(
    input: &Input<'_>,
    b: &Body,
    calls: &HashMap<u32, Target>,
    item: hd_base::DefId,
    cold: bool,
    lends: u64,
) -> Vec<hd_tir::own::boundary::Input> {
    let mut closures = vec![None; b.sub_root.len()];
    for i in 0..b.len() {
        if b.tags[i] == Tag::Closure {
            closures[b.data[i][0] as usize].get_or_insert(i);
        }
    }
    (0..b.sub_root.len())
        .map(|sub| {
            let closure = closures[sub];
            let suspending = closure.map_or_else(
                || !cold && input.env.suspends(item) && !plain_root(input, b, calls, item),
                |ci| input.own_cx.function_suspends(b.ty[ci]),
            );
            hd_tir::own::boundary::Input {
                sub: hd_tir::ir::u32_of(sub),
                closure,
                suspending,
                by_type: cold || !suspending && (sub != 0 || !input.env.suspends(item)),
                lends: if sub == 0 { lends } else { 0 },
            }
        })
        .collect()
}

/// Whether `item`, of body `b` with call targets `calls`, is an entry
/// root that never waits: a suspending root with no suspension point is
/// plain, as one whose bang calls all complete at once (#2419). A runtime
/// scenario's held root keeps its frame, whose polls it holds.
pub(super) fn plain_root(
    input: &Input<'_>,
    b: &Body,
    calls: &HashMap<u32, Target>,
    item: hd_base::DefId,
) -> bool {
    input.entry.root(item)
        && input.entry.held(item).is_none()
        && super::susp::plan(b, b.sub_root[0], &|i| {
            super::susp::waits(input, calls, b, i)
        })
        .0
        .is_empty()
}

/// Each instance body whose storage collection's choices change, with
/// them written (`hd_tir::own::settle`): the arguments a call passes to
/// its callee's promoted copy (`hd_tir::own::promote`), each local
/// reference a builtin declaration only
/// reads in a plain root of the optimized pipeline, and the root's locals
/// an await of no known body takes. The instances of a body's sub-bodies
/// settle it together, in one walk; an adapter's call body has no `Ref`.
/// Each group's boundary waits for its first emission
/// ([`Settle::boundary`]), so a warm link plans only the groups whose
/// units it emits. Cost: one walk per group's body.
#[must_use]
pub fn settled(input: &Input<'_>) -> Settled {
    let t = &input.collected.table;
    let masks: HashMap<_, _> = (t.key.iter().zip(&t.defaults))
        .map(|(&k, d)| (k, hd_mono::defaults::promoted_mask(d)))
        .filter(|&(_, m)| m != 0)
        .collect();
    // A second instance of one sub-body starts a group of its own.
    let mut groups = Vec::<(&Body, hd_base::DefId, Vec<Option<InstId>>)>::new();
    let mut at = HashMap::<*const Body, usize>::default();
    for &id in input.order {
        let (Sub::Body(sub), Some(b)) = (t.sub[id.idx()], (input.body)(id)) else {
            continue;
        };
        let g = at.entry(std::ptr::from_ref(b)).or_insert(usize::MAX);
        if groups
            .get(*g)
            .is_none_or(|(_, _, s)| s[usize::from(sub)].is_some())
        {
            *g = groups.len();
            groups.push((b, t.item[id.idx()], vec![None; b.sub_root.len()]));
        }
        groups[*g].2[usize::from(sub)] = Some(id);
    }
    // Each group settles alone, reading only its body and the link's
    // shared facts, so the groups run on the task's threads and their
    // results go in, in group order (rustc's per-codegen-unit map, then a
    // deterministic reduce): the output is the same at any thread count.
    let settled = hd_sched::par_map(&groups, |&(b, item, ref insts)| {
        crate::recorded(input, || settle_group(input, &masks, b, item, insts))
    });
    let mut out = Settled::default();
    for ((_, item, insts), (changed, reads)) in groups.into_iter().zip(settled) {
        let settle = Settle(std::sync::Arc::new(Group {
            item,
            root: insts.first().copied().flatten(),
            reads,
            boundary: std::sync::OnceLock::new(),
        }));
        for id in insts.into_iter().flatten() {
            out.boundaries.insert(id, settle.clone());
            if let Some(body) = &changed {
                out.bodies.insert(id, std::sync::Arc::clone(body));
            }
        }
    }
    out
}

/// One group of [`settled`]: body `b` of `item`, with the instances of
/// its sub-bodies `insts`; its changed body, if any.
fn settle_group(
    input: &Input<'_>,
    masks: &HashMap<hd_base::Hash128, u64>,
    b: &Body,
    item: hd_base::DefId,
    insts: &[Option<InstId>],
) -> Option<std::sync::Arc<Body>> {
    let (pool, env) = (input.pool, input.env);
    let root = insts.first().copied().flatten();
    let none = HashMap::default();
    let calls = root.map_or(&none, |id| &input.collected.calls[id.idx()]);
    let plain = !env.suspends(item) || plain_root(input, b, calls, item);
    let (mut args, mut ops, mut counted) = (Vec::new(), Vec::new(), Vec::new());
    let mut census = None;
    let topo = hd_tir::ir::Topology::new(b);
    for (i, &sub) in topo.sub.iter().enumerate() {
        let (Some(Some(id)), Ok(sub)) = (insts.get(sub as usize), u16::try_from(sub)) else {
            continue;
        };
        let target = match input.collected.calls[id.idx()].get(&hd_tir::ir::u32_of(i)) {
            Some(Target::Call(ct) | Target::CrossingNumber { call: ct, .. }) => Some(ct),
            _ => None,
        };
        let instance = target.filter(|ct| ct.kind == TargetKind::Instance);
        if b.tags[i] == Tag::Await && sub == 0 && instance.is_none() {
            hd_tir::own::operands(b, i, &mut ops);
            counted.resize(b.local_ty.len(), false);
            for l in ops
                .iter()
                .filter_map(|op| super::shape::ref_local(b, op.value as usize))
            {
                counted[l] = true;
            }
        } else if b.tags[i] == Tag::Call
            && let Some(ct) = instance
        {
            // ruled out: collection's promoted_target installs this mask
            // only after promoted_call proves a local Ref. Its operand
            // word is therefore an instruction ID, not a constant.
            let mask = masks.get(&ct.key).copied().unwrap_or(0);
            let ks = b.call_args(i).iter().take(64).enumerate();
            args.extend(
                ks.filter(|&(k, _)| mask & (1 << k) != 0)
                    .map(|(_, &w)| (sub, w)),
            );
        } else if b.tags[i] == Tag::Call
            && let Some(ct) = target.filter(|_| input.promote_args() && sub == 0 && plain)
        {
            // A list change through a local's `&mut` (`Em::list_ref_change`).
            if let TargetKind::Intrinsic(k) = &ct.kind
                && matches!(k.as_str(), "list_truncate" | "list_extend" | "list_room")
            {
                let census = census.get_or_insert_with(|| Promotion::new(b));
                args.extend(changed_in_place(b, i, census).map(|r| (sub, u32_of(r))));
                continue;
            }
            if let TargetKind::Builtin { .. } = ct.kind
                && let Some(reads) = env.builtin_reads(ct.item)
                && reads != 0
            {
                // Share the caller's use census across all sites. One lookup
                // per operand, including repeated uses of the same argument.
                let facts = census.get_or_insert_with(|| Promotion::new(b));
                let eligible = reads & hd_tir::own::promote::promotable_args_in(b, i, facts);
                let refs = b
                    .call_args(i)
                    .iter()
                    .take(64)
                    .enumerate()
                    .filter(|(k, _)| eligible & (1 << k) != 0)
                    .filter_map(|(_, &w)| Ref(w).as_inst());
                args.extend(refs.map(|a| (sub, a.0)).filter(|&(_, a)| {
                    hd_layout::facts::promotable_referent(pool, env, b.ty[a as usize]).is_some()
                }));
            }
        }
    }
    let changed = !(args.is_empty() && counted.is_empty());
    changed
        .then(|| hd_tir::own::settle(b, &args, &counted, input.own_cx))
        .flatten()
        .map(std::sync::Arc::new)
}

/// The boundary of settled body `b` of `item`, whose first sub-body's
/// instance is `root`, with its short loans.
fn plan_group(
    input: &Input<'_>,
    b: &Body,
    item: hd_base::DefId,
    root: Option<InstId>,
) -> std::sync::Arc<hd_tir::own::boundary::Boundary> {
    let t = &input.collected.table;
    let none = HashMap::default();
    let calls = root.map_or(&none, |id| &input.collected.calls[id.idx()]);
    let lends = root.map_or(0, |id| {
        t.lent(id) | hd_mono::defaults::promoted_mask(&t.defaults[id.idx()])
    });
    let topo = hd_tir::ir::Topology::new(b);
    let inputs = boundary_inputs(input, b, calls, item, false, lends);
    let mut boundary = hd_tir::own::boundary::plan(
        b,
        &topo,
        input.own_cx,
        &inputs,
        &mut crate::work::loan_queries,
    );
    short_loans(input, b, &topo, &mut boundary);
    std::sync::Arc::new(boundary)
}

/// Each sub-body's short loans (`hd_tir::own::short`), in its rows: one use
/// census for the body, one walk per sub.
pub(super) fn short_loans(
    input: &Input<'_>,
    b: &Body,
    topo: &hd_tir::ir::Topology,
    boundary: &mut hd_tir::own::boundary::Boundary,
) {
    let uses = std::sync::OnceLock::new();
    let mut rows = vec![Vec::new(); b.sub_root.len()];
    for (i, &s) in topo.sub.iter().enumerate() {
        rows[s as usize].push(i);
    }
    for (sub, row) in boundary.subs.iter_mut().enumerate() {
        let cells = b.storage.iter().filter(|r| r.0.idx() == sub);
        let facts = hd_tir::own::short::Facts {
            cx: input.own_cx,
            loans: row.loans.iter().copied().collect(),
            cells: cells.map(|r| r.1.idx()).collect(),
            retyped: row.promoted.iter().copied().collect(),
        };
        row.short = hd_tir::own::short::mark_indexed(b, topo, &facts, &rows[sub], &uses);
    }
}

/// The parameters instance `key`, a promoted copy, takes by value: the
/// mask of its mark (`defaults::promoted`), 0 for any other instance.
/// Both sides of a call read them as lent: the caller passes its local's
/// value with no count, and the copy owns none.
pub(super) fn promoted_params(input: &Input<'_>, m: &Module, key: hd_base::Hash128) -> u64 {
    m.inst(key).map_or(0, |id| {
        hd_mono::defaults::promoted_mask(&input.collected.table.defaults[id.idx()])
    })
}

impl Em<'_, '_, '_> {
    /// Whether `Ref` `i` is a promoted argument (`ref_word::PROMOTED`): a
    /// read of its place's value, typed as its referent.
    pub(super) fn promoted(&self, i: u32) -> bool {
        let i = i as usize;
        self.b.tags[i] == Tag::Ref && self.b.data[i][1] & hd_tir::ir::ref_word::PROMOTED != 0
    }
}
