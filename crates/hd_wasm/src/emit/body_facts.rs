use std::sync::{Arc, OnceLock};

use hd_base::HashMap;
use hd_tir::ir::{Body, Topology};
use hd_tir::own::{OwnCx, Reason};

use hd_base::InstId;

/// Immutable final-body queries, shared across monomorphic instances and
/// closure sub-bodies. A module owns these cells only for this link; bodies
/// cannot be spliced while Input is borrowed by emission. The instance
/// table releases its cell references as emission consumes them.
pub(crate) type BodyFactCell = Arc<OnceLock<(BodyFacts, crate::SummaryReads)>>;

pub(crate) struct BodyFacts {
    pub(super) topo: Arc<Topology>,
    pub(super) recursive: Arc<hd_tir::own::RecursiveBindings>,
    pub(super) uses: Arc<UseFacts>,
    pub(super) borrow: Arc<OnceLock<super::borrow::BorrowFacts>>,
    /// How many times each value is a value operand, counted by the first
    /// emitter that asks (`indirect.rs`), once per body however many
    /// instances and closure sub-bodies it has.
    pub(super) slot_uses: Arc<OnceLock<Arc<HashMap<u32, u32>>>>,
    /// What each `bool` value implies about `threads_reachable()`, made by
    /// the first emitter that asks (`Em::guard_value`).
    pub(super) guards: Arc<OnceLock<hd_tir::ir::guard::Guards>>,
    pub(super) has_guards: bool,
    /// Each local some closure of the body captures.
    pub(super) captured: Arc<hd_base::HashSet<usize>>,
    pub(super) rows: Vec<Arc<[u32]>>,
    /// Call instructions per sub-body, indexed by the existing census.
    /// Predicate discovery visits calls only when a body has no comparison.
    pub(super) calls: Vec<Arc<[u32]>>,
    pub(super) break_counts: Arc<[u32]>,
    pub(super) storage: Vec<Vec<(hd_base::LocalId, hd_tir::ir::Storage)>>,
    pub(super) cell_stores: Arc<[u32]>,
    pub(super) closures: Vec<Option<usize>>,
    pub(super) transfers: Arc<HashMap<(u32, u32), u32>>,
    /// Each local some `Store` writes (`Em::released_locals`).
    pub(super) stored_locals: Arc<[bool]>,
}

/// One census per final body, rather than one per emitted closure.
/// O(instructions + operands), with no instance-type or sub-body state.
pub(super) struct UseFacts {
    pub consumer: Vec<u32>,
    pub copy_reasons: Vec<Option<Reason>>,
    pub value_uses: Vec<u32>,
    pub part_only: Vec<bool>,
    /// Each value the body reads only by parts
    /// (`drop_flags::part_read_only`).
    pub part_read_only: Vec<bool>,
}

impl BodyFacts {
    pub(super) fn new(
        b: &Body,
        cx: &dyn OwnCx,
        origins: bool,
        checked: bool,
        boundary: &hd_tir::own::boundary::Boundary,
        is_guard: impl Fn(hd_base::DefId) -> bool,
    ) -> Self {
        let topo = Arc::new(Topology::new(b));
        let mut rows = vec![Vec::new(); b.sub_root.len()];
        let mut calls = vec![Vec::new(); b.sub_root.len()];
        let mut closures = vec![None; b.sub_root.len()];
        let mut break_counts = vec![0; b.label_inst.len()];
        let mut has_guards = false;
        let mut stored_locals = vec![false; b.local_ty.len()];
        // Cost: the same census, retaining TIR's existing u32 ordinals.
        // The inclusive range covers the full ID domain, without overflow.
        for id in (0..=u32::MAX).take(b.len()) {
            let i = id as usize;
            rows[topo.sub[i] as usize].push(id);
            if b.tags[i] == hd_tir::ir::Tag::Call {
                calls[topo.sub[i] as usize].push(id);
            }
            // Cost: detect build guards in this existing census, once per
            // final body. Scan closure sub-bodies too: the first emitting
            // instance's call-target map may contain only its own sub-body.
            if !has_guards && b.tags[i] == hd_tir::ir::Tag::Call {
                has_guards = matches!(
                    b.callee(i),
                    Some(hd_tir::ir::Callee::Item { def, .. }) if is_guard(def)
                );
            }
            if b.tags[i] == hd_tir::ir::Tag::Break {
                break_counts[b.data[i][0] as usize] += 1;
            }
            if b.tags[i] == hd_tir::ir::Tag::Store
                && let hd_tir::ir::Root::Local(l) = b.view(b.data[i][0]).root
            {
                stored_locals[l as usize] = true;
            }
            if b.tags[i] == hd_tir::ir::Tag::Closure {
                closures[b.data[i][0] as usize].get_or_insert(i);
            }
        }
        let recursive = Arc::clone(&boundary.recursive);
        let mut storage = vec![Vec::new(); b.sub_root.len()];
        for &(sub, local, kind) in &b.storage {
            storage[sub.idx()].push((local, kind));
        }
        let cell_stores = hd_tir::own::declarations(b, &topo.sub).into();
        let transfers = hd_tir::own::scoped_provider_transfers(b, &topo)
            .into_iter()
            .map(|(scope, operand, call)| ((scope, operand), call))
            .collect();
        crate::work::use_facts(b.len());
        Self {
            borrow: Arc::default(),
            slot_uses: Arc::default(),
            guards: Arc::default(),
            has_guards,
            captured: Arc::new(b.cap_local.iter().map(|l| l.idx()).collect()),
            rows: rows.into_iter().map(Arc::from).collect(),
            calls: calls.into_iter().map(Arc::from).collect(),
            break_counts: break_counts.into(),
            closures,
            storage,
            cell_stores,
            transfers: Arc::new(transfers),
            stored_locals: stored_locals.into(),
            recursive,
            uses: Arc::new(UseFacts::new(
                b,
                &topo,
                cx,
                origins,
                checked,
                &boundary.consumers,
            )),
            topo,
        }
    }
}

impl UseFacts {
    fn new(
        b: &Body,
        topo: &Topology,
        cx: &dyn OwnCx,
        origins: bool,
        checked: bool,
        consumers: &[u32],
    ) -> Self {
        let mut facts = Self {
            consumer: consumers.to_vec(),
            copy_reasons: Vec::new(),
            value_uses: Vec::new(),
            part_only: Vec::new(),
            part_read_only: Vec::new(),
        };
        let verify = cfg!(not(target_arch = "wasm32")) && checked;
        if origins || verify {
            hd_tir::own::copy_reasons(b, topo, cx, &mut facts.copy_reasons);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if verify {
            // ruled out: final owned bodies satisfy the copy-reason verifier;
            // checked builds retain this existing verification as an invariant.
            let bad = hd_tir::own::check_copy_reasons(b, topo, cx, &facts.copy_reasons);
            assert!(
                bad.is_empty(),
                "the reason verifier rejects a body of item {:?}:\n{}",
                b.item,
                bad.join("\n")
            );
        }
        facts.value_uses.clear();
        facts.value_uses.resize(b.len(), 0);
        facts.part_only.clear();
        facts.part_only.resize(b.len(), true);
        let mut ops = Vec::new();
        for i in 0..b.len() {
            hd_tir::own::operands(b, i, &mut ops);
            let part = super::refs::part_use(b, i);
            for op in &ops {
                if op.role != hd_tir::ir::Role::Dropped {
                    facts.value_uses[op.value as usize] += 1;
                }
                if part != Some(op.value) {
                    facts.part_only[op.value as usize] = false;
                }
            }
        }
        hd_tir::own::drop_flags::part_read_only(b, &mut facts.part_read_only);
        crate::work::use_facts(2 * b.len());
        facts
    }
}

/// Number live bodies once in first-use order. Only this constructor
/// compares addresses. Unit keys, loans and emission use dense indices.
pub(crate) struct BodyGroups<'a> {
    pub(crate) distinct: Vec<&'a Body>,
    number: Vec<usize>,
}

impl<'a> BodyGroups<'a> {
    pub(crate) fn new(
        len: usize,
        order: &[InstId],
        body: impl Fn(InstId) -> Option<&'a Body>,
    ) -> Self {
        let mut at = HashMap::default();
        at.reserve(order.len());
        let mut distinct = Vec::new();
        let mut number = vec![usize::MAX; len];
        for &id in order {
            if let Some(b) = body(id) {
                number[id.idx()] = *at.entry(std::ptr::from_ref(b)).or_insert_with(|| {
                    distinct.push(b);
                    distinct.len() - 1
                });
            }
        }
        Self { distinct, number }
    }

    pub(crate) fn index(&self, id: InstId) -> Option<usize> {
        self.number
            .get(id.idx())
            .copied()
            .filter(|&i| i != usize::MAX)
    }
}

#[test]
fn numbering_reads_each_instance_once_even_with_shared_and_missing_bodies() {
    use hd_tir::ir::BodyKind;
    for depth in [7, 28] {
        let bodies: Vec<_> = (0..depth)
            .map(|i| Body::new(hd_base::DefId::from_raw(i), BodyKind::Fn))
            .collect();
        let ids: Vec<_> = (0..3 * depth).map(InstId::from_raw).collect();
        let reads = std::cell::Cell::new(0);
        let groups = BodyGroups::new(ids.len(), &ids, |id| {
            reads.set(reads.get() + 1);
            (id.idx() % 3 != 2).then(|| &bodies[id.idx() / 3])
        });
        assert_eq!(groups.distinct.len(), bodies.len());
        for &id in &ids {
            assert_eq!(
                groups.index(id),
                (id.idx() % 3 != 2).then_some(id.idx() / 3)
            );
        }
        assert_eq!(reads.get(), ids.len());
    }
}
