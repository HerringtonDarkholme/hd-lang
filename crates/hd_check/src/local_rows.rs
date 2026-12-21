//! Local omitted rows are deferred constraints, solved once per group.
//!
//! A named local function written with no `$` clause starts a group, which
//! takes in every omitted row nested in it (`req.row.omitted.closure-row`).
//! The group is checked once. Each omitted row stands for a row parameter
//! of the group, and the check records what each body needs as equations
//! over them, with the substitution and provider-mask edges their uses add.
//! A check an unknown row cannot decide is recorded too. At the group's end
//! a delta worklist solves the equations, the body takes the solution
//! ([`Ck::settle_row`]), and the recorded checks run on the solved rows: a
//! function value's row subsumption, an invariant row's equality, a
//! requirement a written row decides, and the captures each use of a
//! generic local function takes. GHC's OutsideIn(X) and Koka's row
//! inference collect constraints in one traversal and solve them after it
//! the same way. Graph depth does not consume the native stack; each fact
//! crosses each affected edge once.

use std::collections::VecDeque;

use hd_base::{DefId, HashMap, HashSet, LocalId, NodeIdx, SliceSort as _, StageResult};
use hd_syntax::NodeRef;
use hd_tir::ir::SubMark;
use hd_types::{RowData, RowId, RowParamRef, Ty, TyData, TyList};

use crate::body::{Ck, RowFrame};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Transform {
    Identity,
    Subst {
        owner: DefId,
        first: u16,
        args: TyList,
    },
    Mask(RowId),
}

#[derive(Clone, PartialEq)]
struct Node {
    param: RowParamRef,
    at: NodeIdx,
    source: Option<(usize, Transform)>,
}

#[derive(Clone, PartialEq)]
struct CaptureNode {
    sub: u32,
    locals: usize,
    own: Option<LocalId>,
}

/// A check a row of the group decides, run once the group is solved.
#[derive(Clone, PartialEq)]
enum Deferred {
    /// [`Ck::fit_row`] of a function value's row `got` against `want`.
    Fit {
        got: RowId,
        want: RowId,
        at: NodeIdx,
        what: String,
    },
    /// [`Ck::check_row`] of a callee's row that a written row decides: the
    /// row frames from `base` up, as they stood at the call.
    Row {
        row: RowId,
        at: NodeIdx,
        base: usize,
        frames: Vec<RowFrame>,
    },
    /// The rows invariant positions of the conversion `at` of `got` to
    /// `want`, for `what`, compare ([`Ck::rows_equal`]).
    Equal {
        pairs: Vec<(RowId, RowId)>,
        got: Ty,
        want: Ty,
        at: NodeIdx,
        what: String,
    },
}

/// A use of a generic local function inside the group: its captures cross
/// each closure open there that started after they were declared. Each
/// open closure is kept with the body's locals before it and the number
/// of captures it had at the use, where the use's captures go.
#[derive(Clone, PartialEq)]
struct GenericUse {
    sub: u32,
    open: Vec<(SubMark, usize, usize)>,
}

pub(crate) struct LocalRows {
    root: NodeIdx,
    owner: DefId,
    /// The row frames around the group, which outlive it.
    frames: usize,
    /// The diagnostics before the group, which its own reports follow.
    diag_base: usize,
    /// The inference trail before the group: the solutions it made since
    /// may name its rows.
    infer: hd_types::unify::Snapshot,
    nodes: Vec<Node>,
    indices: HashMap<RowParamRef, usize>,
    proxies: HashMap<(usize, Transform), usize>,
    equations: Vec<(usize, RowId)>,
    captures: Vec<CaptureNode>,
    capture_indices: HashMap<u32, usize>,
    capture_facts: Vec<(usize, LocalId)>,
    capture_edges: Vec<(usize, usize)>,
    deferred: Vec<Deferred>,
    uses: Vec<GenericUse>,
}

/// A group's length in each list, which a speculation inside it rolls
/// back to.
#[derive(Clone, Copy)]
pub(crate) struct Mark {
    nodes: usize,
    equations: usize,
    captures: usize,
    capture_facts: usize,
    capture_edges: usize,
    deferred: usize,
    uses: usize,
}

/// The solved group: each row parameter's row, the sites whose growing
/// keys the solve capped, and each generic local function's captures, by
/// its sub.
struct Solution {
    rows: Vec<(RowParamRef, RowId)>,
    errors: Vec<NodeIdx>,
    captures: HashMap<u32, Vec<LocalId>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Fact {
    Key(Ty),
    Param(RowParamRef),
}

impl LocalRows {
    pub(crate) fn new(
        root: NodeIdx,
        owner: DefId,
        (frames, diag_base): (usize, usize),
        infer: hd_types::unify::Snapshot,
    ) -> Self {
        Self {
            root,
            owner,
            frames,
            diag_base,
            infer,
            nodes: Vec::new(),
            indices: HashMap::default(),
            proxies: HashMap::default(),
            equations: Vec::new(),
            captures: Vec::new(),
            capture_indices: HashMap::default(),
            capture_facts: Vec::new(),
            capture_edges: Vec::new(),
            deferred: Vec::new(),
            uses: Vec::new(),
        }
    }

    pub(crate) fn mark(&self) -> Mark {
        Mark {
            nodes: self.nodes.len(),
            equations: self.equations.len(),
            captures: self.captures.len(),
            capture_facts: self.capture_facts.len(),
            capture_edges: self.capture_edges.len(),
            deferred: self.deferred.len(),
            uses: self.uses.len(),
        }
    }

    pub(crate) fn rollback(&mut self, mark: Mark) {
        for node in self.nodes.drain(mark.nodes..) {
            self.indices.remove(&node.param);
            if let Some(source) = node.source {
                self.proxies.remove(&source);
            }
        }
        self.equations.truncate(mark.equations);
        for node in self.captures.drain(mark.captures..) {
            self.capture_indices.remove(&node.sub);
        }
        self.capture_facts.truncate(mark.capture_facts);
        self.capture_edges.truncate(mark.capture_edges);
        self.deferred.truncate(mark.deferred);
        self.uses.truncate(mark.uses);
    }

    fn node(
        &mut self,
        cx: &crate::body::BodyCx<'_>,
        at: NodeIdx,
        source: Option<(usize, Transform)>,
    ) -> usize {
        let i = self.nodes.len();
        // More than 65536 equations use another owner, rather than
        // truncating an index or imposing a limit on source programs.
        let owner = cx.names.member(
            self.owner,
            hd_intern::PathKind::Hidden,
            &format!("$local-row-{}-{}", self.root.raw(), i >> 16),
        );
        let param = RowParamRef {
            owner,
            index: self
                .nodes
                .last()
                .map_or(0, |n| n.param.index.wrapping_add(1)),
        };
        self.nodes.push(Node { param, at, source });
        self.indices.insert(param, i);
        i
    }

    fn proxy(
        &mut self,
        cx: &crate::body::BodyCx<'_>,
        source: usize,
        transform: Transform,
        at: NodeIdx,
    ) -> RowParamRef {
        if let Some(&i) = self.proxies.get(&(source, transform)) {
            return self.nodes[i].param;
        }
        let i = self.node(cx, at, Some((source, transform)));
        self.proxies.insert((source, transform), i);
        self.nodes[i].param
    }

    /// Whether `row` names one of the group's rows.
    fn names(&self, pool: hd_types::Types<'_>, row: RowId) -> bool {
        pool.row_data(row)
            .params
            .iter()
            .any(|p| self.indices.contains_key(p))
    }

    /// Captures are another finite union problem. A local predating the
    /// reader's parameters is outside it; locals declared in its body
    /// cannot become its captures. This uses declaration order, so no
    /// search of scopes or previously completed bodies is needed.
    fn solve_captures(&self, ck: &mut Ck<'_, '_>) -> StageResult<HashMap<u32, Vec<LocalId>>> {
        let mut facts = vec![HashSet::default(); self.captures.len()];
        let mut readers = vec![HashSet::default(); self.captures.len()];
        let mut queue = VecDeque::new();
        for &(source, target) in &self.capture_edges {
            readers[source].insert(target);
        }
        for &(i, l) in &self.capture_facts {
            if facts[i].insert(l) {
                queue.push_back((i, l));
            }
        }
        while let Some((source, l)) = queue.pop_front() {
            for &target in &readers[source] {
                ck.charge()?;
                let node = &self.captures[target];
                if (l.idx() < node.locals || node.own == Some(l)) && facts[target].insert(l) {
                    queue.push_back((target, l));
                }
            }
        }
        Ok(self
            .captures
            .iter()
            .zip(facts)
            .map(|(node, facts)| {
                let mut captures: Vec<_> = facts.into_iter().collect();
                // Keep declaration order, independent of the worklist's order.
                captures.sort_stable_by_key(|l| l.raw());
                (node.sub, captures)
            })
            .collect())
    }

    /// Finite-height union propagation. Each distinct fact is queued once
    /// per node, and only that node's readers see it. K is bounded by the
    /// produced row keys (and the existing generic-key depth limit), not
    /// by a retry count. Cost O((nodes + edges) * K), space O(nodes * K).
    fn solve(&self, ck: &mut Ck<'_, '_>) -> StageResult<Solution> {
        let captures = self.solve_captures(ck)?;
        let pool = ck.pool();
        let mut facts = vec![HashSet::default(); self.nodes.len()];
        let mut edges = vec![HashSet::default(); self.nodes.len()];
        let mut queue = VecDeque::new();
        let mut errors = HashSet::default();
        let push = |i: usize,
                    fact: Fact,
                    facts: &mut Vec<HashSet<Fact>>,
                    queue: &mut VecDeque<(usize, Fact)>| {
            if facts[i].insert(fact) {
                queue.push_back((i, fact));
            }
        };
        for (i, node) in self.nodes.iter().enumerate() {
            if let Some((source, transform)) = node.source {
                edges[source].insert((i, transform));
            }
        }
        for &(i, row) in &self.equations {
            let row = pool.row_data(ck.infer.resolve_row(pool, row));
            for k in row.keys {
                push(i, Fact::Key(k), &mut facts, &mut queue);
            }
            for p in row.params {
                if let Some(&source) = self.indices.get(&p) {
                    edges[source].insert((i, Transform::Identity));
                } else {
                    push(i, Fact::Param(p), &mut facts, &mut queue);
                }
            }
        }
        while let Some((source, fact)) = queue.pop_front() {
            // Substitution of a row argument can add an edge while
            // propagating. Copy this node's adjacency, never the graph.
            let readers: Vec<_> = edges[source].iter().copied().collect();
            for (target, transform) in readers {
                ck.charge()?;
                let row = match fact {
                    Fact::Key(k) => RowData {
                        keys: vec![k],
                        params: Vec::new(),
                    },
                    Fact::Param(p) => RowData {
                        keys: Vec::new(),
                        params: vec![p],
                    },
                };
                let mut row = match transform {
                    Transform::Subst { owner, first, args } => {
                        pool.row_data(pool.subst_row(pool.row(&row), &|p| {
                            if p.owner != owner {
                                return None;
                            }
                            pool.list_items(args)
                                .get(usize::from(p.index.checked_sub(first)?))
                                .copied()
                        }))
                    }
                    _ => row,
                };
                if let Transform::Mask(mask) = transform {
                    let mask = pool.row_data(ck.infer.resolve_row(pool, mask));
                    let masked = crate::rows::KeyIndex::new(ck.cx, pool, &mask.keys);
                    row.keys.retain(|&k| !masked.supplies(pool, k));
                    row.params.retain(|p| !mask.params.contains(p));
                }
                for k in row.keys {
                    let k = ck.infer.resolve(pool, k);
                    if crate::results::depth(pool, k, 0) > crate::results::MAX_KEY_DEPTH {
                        errors.insert(self.nodes[target].at);
                    } else {
                        push(target, Fact::Key(k), &mut facts, &mut queue);
                    }
                }
                for p in row.params {
                    if let Some(&dependency) = self.indices.get(&p) {
                        if edges[dependency].insert((target, Transform::Identity)) {
                            for fact in facts[dependency].clone() {
                                push(target, fact, &mut facts, &mut queue);
                            }
                        }
                    } else {
                        push(target, Fact::Param(p), &mut facts, &mut queue);
                    }
                }
            }
        }
        let rows = self
            .nodes
            .iter()
            .zip(&facts)
            .map(|(node, facts)| {
                let mut row = RowData::default();
                for fact in facts {
                    match fact {
                        Fact::Key(k) => row.keys.push(*k),
                        Fact::Param(p) => row.params.push(*p),
                    }
                }
                (node.param, pool.row(&row))
            })
            .collect();
        let mut errors: Vec<_> = errors.into_iter().collect();
        errors.sort_stable_by_key(|n| n.raw());
        Ok(Solution {
            rows,
            errors,
            captures,
        })
    }
}

impl Ck<'_, '_> {
    /// Opens a group at the named local function `at` when none is open:
    /// whether this declaration is the group's root.
    pub(crate) fn local_rows_open(&mut self, at: NodeIdx) -> bool {
        if self.spec.local_rows.is_some() {
            return false;
        }
        let rows = LocalRows::new(
            at,
            self.gen_owner,
            (self.rows.len(), self.diags.code.len()),
            self.infer.snapshot(),
        );
        *self.spec.local_rows_mut() = Some(rows);
        true
    }

    pub(crate) fn local_capture_open(&mut self, sub: u32, locals: usize, own: Option<LocalId>) {
        let parent = self.subs.last().map(|s| s.mark.sub().raw());
        if let Some(d) = self.spec.local_rows_mut() {
            let i = d.captures.len();
            if let Some(parent) = parent.and_then(|s| d.capture_indices.get(&s)) {
                d.capture_edges.push((i, *parent));
            }
            d.captures.push(CaptureNode { sub, locals, own });
            d.capture_indices.insert(sub, i);
        }
    }

    pub(crate) fn local_capture_close(&mut self, sub: u32, caps: &[LocalId]) {
        if let Some(d) = self.spec.local_rows_mut()
            && let Some(&i) = d.capture_indices.get(&sub)
        {
            d.capture_facts.extend(caps.iter().map(|&l| (i, l)));
        }
    }

    /// A use of the generic local function of sub `sub` while its group
    /// is open: its captures, known once the group is solved, cross the
    /// closures open here ([`Ck::finish_local_rows`]). Whether the group
    /// takes the use; a use after the group reads the function's captures.
    pub(crate) fn local_generic_use(&mut self, sub: u32) -> bool {
        let reader = self.subs.last().map(|s| s.mark.sub().raw());
        let open: Vec<_> = (self.subs.iter())
            .map(|s| (s.mark, s.locals, self.b.open_captures(s.mark).len()))
            .collect();
        let Some(d) = self.spec.local_rows_mut() else {
            return false;
        };
        // Record a generic closure's capture dependency, even when its
        // row is pure. Known direct captures are still marked by ordinary
        // reads.
        if let Some(&source) = d.capture_indices.get(&sub)
            && let Some(&target) = reader.and_then(|s| d.capture_indices.get(&s))
        {
            d.capture_edges.push((source, target));
        }
        d.uses.push(GenericUse { sub, open });
        true
    }

    /// The group row parameter a header without a `$` clause stands for.
    /// A lexical group includes every nested omitted row.
    pub(crate) fn local_row_header(&mut self, at: NodeIdx) -> Option<RowId> {
        let pool = self.pool();
        let d = self.spec.local_rows_mut().as_mut()?;
        let i = d.node(self.cx, at, None);
        Some(pool.row(&RowData {
            keys: Vec::new(),
            params: vec![d.nodes[i].param],
        }))
    }

    pub(crate) fn local_row_equation(&mut self, header: RowId, row: RowId) {
        let params = self.pool().row_data(header).params;
        if let Some(d) = self.spec.local_rows_mut() {
            for p in params {
                if let Some(&i) = d.indices.get(&p) {
                    d.equations.push((i, row));
                }
            }
        }
    }

    pub(crate) fn local_row_open(&self, row: RowId) -> bool {
        self.spec
            .local_rows
            .as_ref()
            .is_some_and(|d| d.names(self.pool(), row))
    }

    /// Records [`Ck::fit_row`] of `got` against `want` when a row of the
    /// open group decides it: whether it waits for the group's solution.
    pub(crate) fn defer_fit(
        &mut self,
        got: RowId,
        want: RowId,
        n: NodeRef<'_>,
        what: &str,
    ) -> bool {
        let (at, what) = (n.index(), what.to_owned());
        if self.local_row_open(got) || self.local_row_open(want) {
            if let Some(d) = self.spec.local_rows_mut() {
                d.deferred.push(Deferred::Fit {
                    got,
                    want,
                    at,
                    what,
                });
            }
            return true;
        }
        if !self.names_open_read(got) && !self.names_open_read(want) {
            return false;
        }
        (self.spec.row_waits_mut()).push(crate::results::Wait::Fit {
            got,
            want,
            at,
            what,
        });
        true
    }

    /// Records the row comparisons ([`Ck::rows_equal`]) a row of the open
    /// group decides for the conversion of `got` to `want` at `n`, which
    /// fits if they hold.
    pub(crate) fn defer_equal(
        &mut self,
        pairs: Vec<(RowId, RowId)>,
        (got, want): (Ty, Ty),
        n: NodeRef<'_>,
        what: &str,
    ) {
        let (at, what) = (n.index(), what.to_owned());
        match self.spec.local_rows_mut() {
            Some(d) => d.deferred.push(Deferred::Equal {
                pairs,
                got,
                want,
                at,
                what,
            }),
            None => self.spec.row_waits_mut().push(crate::results::Wait::Equal {
                pairs,
                got,
                want,
                at,
                what,
            }),
        }
    }

    /// Records [`Ck::check_row`] of `row` at `n` when it names a row of the
    /// open group and a written row, a test case's or the top level
    /// decides it: whether it waits for the group's solution. An omitted
    /// row around the call takes the group's rows symbolically instead
    /// ([`Ck::local_row_requirement`]).
    pub(crate) fn defer_row(&mut self, row: RowId, n: NodeRef<'_>) -> bool {
        if !self.local_row_open(row) {
            return false;
        }
        let Some(i) = (0..self.rows.len())
            .rev()
            .find(|&i| !matches!(self.rows[i], RowFrame::With(_)))
        else {
            return false;
        };
        if matches!(
            self.rows[i],
            RowFrame::Closure { written: None, .. } | RowFrame::Inferred { .. }
        ) {
            return false;
        }
        let Some(d) = self.spec.local_rows_mut() else {
            return false;
        };
        // A frame around the group stays, and takes what the check adds
        // to it; one inside the group is gone by then, so it is kept.
        let base = if i < d.frames { i + 1 } else { i };
        d.deferred.push(Deferred::Row {
            row,
            at: n.index(),
            base,
            frames: self.rows[base..].to_vec(),
        });
        true
    }

    /// A symbolic requirement under providers is a dependency with a
    /// mask, taken by the omitted row around it.
    pub(crate) fn local_row_requirement(&mut self, p: RowParamRef, n: NodeRef<'_>) -> bool {
        let Some(d) = &self.spec.local_rows else {
            return false;
        };
        let Some(&source) = d.indices.get(&p) else {
            return false;
        };
        let pool = self.pool();
        let mut mask = RowData::default();
        for i in (0..self.rows.len()).rev() {
            match &self.rows[i] {
                RowFrame::With(row) => {
                    let row = pool.row_data(*row);
                    mask.keys.extend(row.keys);
                    mask.params.extend(row.params);
                }
                RowFrame::Closure { written: None, .. } | RowFrame::Inferred { .. } => {
                    let param = if mask.keys.is_empty() && mask.params.is_empty() {
                        p
                    } else if let Some(d) = self.spec.local_rows_mut() {
                        d.proxy(self.cx, source, Transform::Mask(pool.row(&mask)), n.index())
                    } else {
                        p
                    };
                    if let RowFrame::Closure { used, .. } | RowFrame::Inferred { used, .. } =
                        &mut self.rows[i]
                    {
                        used.params.push(param);
                        self.spec.log_outer(crate::speculative::Outer::RowParam(i));
                    }
                    return true;
                }
                // ruled out: a written row decides it after the group is
                // solved ([`Ck::defer_row`]), before this is asked.
                _ => return true,
            }
        }
        true
    }

    /// `row` with the solved rows of the body's closed groups in place of
    /// their row parameters.
    pub(crate) fn settle_row(&self, row: RowId) -> RowId {
        let solved = &self.spec.solved_rows;
        let pool = self.pool();
        if solved.is_empty()
            || !pool
                .row_data(row)
                .params
                .iter()
                .any(|p| solved.contains_key(p))
        {
            return row;
        }
        pool.subst_row(row, &|p| {
            let r = solved.get(&RowParamRef {
                owner: p.owner,
                index: p.index,
            })?;
            Some(pool.intern_ty(&TyData::Row(*r)))
        })
    }

    /// `t` with the solved rows of the body's closed groups in place of
    /// their row parameters, and the captures their solution added in a
    /// closure's own type.
    pub(crate) fn settle_ty(&self, t: Ty) -> Ty {
        let solved = &self.spec.solved_rows;
        let pool = self.pool();
        let t = if solved.is_empty() || !pool.has_param(t) {
            t
        } else {
            pool.subst(t, &|p| {
                let r = solved.get(&RowParamRef {
                    owner: p.owner,
                    index: p.index,
                })?;
                Some(pool.intern_ty(&TyData::Row(*r)))
            })
        };
        if self.spec.solved_captures.is_empty() || !pool.has_fn(t) {
            return t;
        }
        hd_types::TyMap::ty(&mut SettleCaptures(self), t)
    }

    /// Closes the open group: solves its rows, gives them to the body, and
    /// runs the checks they decide. The solver caps growing keys to remain
    /// finite; those sites are reported unless checking reported the same
    /// use. Cost: the solve, then one step per recorded check and use.
    pub(crate) fn finish_local_rows(&mut self) -> StageResult<()> {
        let Some(d) = self.spec.local_rows_mut().take() else {
            return Ok(());
        };
        let Solution {
            rows,
            errors,
            captures,
        } = d.solve(self)?;
        for (p, row) in rows {
            self.spec.solved_rows_mut().insert(p, row);
        }
        self.settle_bindings(d.infer);
        self.local_generic_captures(&d, &captures);
        for deferred in d.deferred {
            self.run_deferred(deferred);
        }
        if errors.is_empty() {
            return Ok(());
        }
        let mut reported: HashSet<_> = (d.diag_base..self.diags.code.len())
            .filter(|&i| self.diags.code[i] == hd_diag::Code::InstantiationTooDeep)
            .map(|i| {
                let s = self.diags.primary[i];
                (s.file, s.lo, s.hi)
            })
            .collect();
        for at in errors {
            let n = self.cx.src.parse.tree.node(at);
            let span = self.cx.src.span(n);
            if reported.insert((span.file, span.lo, span.hi)) {
                self.err(
                    hd_diag::Code::InstantiationTooDeep,
                    n,
                    crate::results::KEY_TOO_DEEP,
                );
            }
        }
        Ok(())
    }

    /// Each inference variable the group bound to a type naming one of its
    /// rows is rebound to the type with the solved row in its place, so
    /// what the body reads after the group sees concrete rows.
    fn settle_bindings(&mut self, since: hd_types::unify::Snapshot) {
        let pool = self.pool();
        for (v, t) in self.infer.bound_since(since) {
            let s = self.settle_ty(t);
            if s != t {
                self.infer
                    .rebind(pool, pool.intern_ty(&TyData::Infer(v)), s);
            }
        }
    }

    /// The group's generic local functions take their solved captures,
    /// and each of their uses inside the group captures them into the
    /// closures open there, as a use after the group does
    /// ([`Ck::note_capture`]).
    fn local_generic_captures(&mut self, d: &LocalRows, captures: &HashMap<u32, Vec<LocalId>>) {
        let generics: Vec<_> = self
            .spec
            .local_generics
            .iter()
            .filter(|(_, g)| g.caps.is_none() && captures.contains_key(&g.sub))
            .map(|(l, g)| (*l, g.sub))
            .collect();
        for (l, sub) in generics {
            if let Some(mut g) = self.spec.local_generics.get(&l).cloned() {
                g.caps = captures.get(&sub).cloned();
                g.fn_ty = self.settle_ty(self.infer.resolve(self.pool(), g.fn_ty));
                self.spec.local_generics_mut().insert(l, g);
            }
        }
        // Each closure takes a use's captures where it stood at the use,
        // as if they were known then: in use order, before the captures
        // it made after the use.
        let mut late: Vec<(SubMark, Vec<(usize, LocalId)>)> = Vec::new();
        for u in &d.uses {
            let Some(caps) = captures.get(&u.sub) else {
                continue;
            };
            for &l in caps {
                let mut crossed = false;
                for &(mark, locals, at) in &u.open {
                    if l.idx() >= locals {
                        continue;
                    }
                    crossed = true;
                    match late.iter_mut().find(|(m, _)| *m == mark) {
                        Some((_, ls)) => ls.push((at, l)),
                        None => late.push((mark, vec![(at, l)])),
                    }
                }
                self.add_flags(l, hd_tir::ir::local_flags::READ);
                if crossed {
                    self.add_flags(l, hd_tir::ir::local_flags::CAPTURED);
                }
            }
        }
        for (mark, ls) in late {
            self.capture_late(mark, &ls);
        }
    }

    /// Runs a check the group's rows decided, on the solved rows.
    fn run_deferred(&mut self, deferred: Deferred) {
        match deferred {
            Deferred::Fit {
                got,
                want,
                at,
                what,
            } => {
                let n = self.cx.src.parse.tree.node(at);
                let (got, want) = (self.settle_row(got), self.settle_row(want));
                self.fit_row(got, want, n, &what);
            }
            Deferred::Row {
                row,
                at,
                base,
                frames,
            } => {
                let n = self.cx.src.parse.tree.node(at);
                let row = self.settle_row(row);
                let at = base.min(self.rows.len());
                let around = self.rows.split_off(at);
                self.rows.extend(frames);
                self.check_row(row, n);
                self.rows.truncate(at);
                self.rows.extend(around);
            }
            Deferred::Equal {
                pairs,
                got,
                want,
                at,
                what,
            } => {
                let n = self.cx.src.parse.tree.node(at);
                let (got, want) = (self.settle_ty(got), self.settle_ty(want));
                self.row_pairs.get_mut().clear();
                let equal = (pairs.iter())
                    .all(|&(a, b)| self.rows_equal(self.settle_row(a), self.settle_row(b)));
                // Rows the recursive group decides compare once it is solved.
                let later = std::mem::take(self.row_pairs.get_mut());
                if equal && !later.is_empty() {
                    self.defer_equal(later, (got, want), n, &what);
                }
                if equal {
                    return;
                }
                let (want_s, got_s) = self.show_pair(want, got);
                let msg = format!(
                    "in {what}: expected {want_s}, found {got_s}; convert the value explicitly"
                );
                self.err(hd_diag::Code::TypeMismatch, n, &msg);
            }
        }
    }

    /// Instantiate unknown rows lazily: substituting a generic type now
    /// must also substitute facts discovered for its row later.
    pub(crate) fn local_row_inst(
        &mut self,
        ty: Ty,
        owner: DefId,
        first: u16,
        args: &[Ty],
        at: NodeIdx,
    ) -> Ty {
        let pool = self.pool();
        let args = pool.list(args);
        let ty = self.settle_ty(ty);
        let group = std::cell::RefCell::new(self.spec.local_rows_mut());
        pool.subst(ty, &|p| {
            if let Some(d) = &mut **group.borrow_mut()
                && let Some(&source) = d.indices.get(&RowParamRef {
                    owner: p.owner,
                    index: p.index,
                })
            {
                let param = d.proxy(self.cx, source, Transform::Subst { owner, first, args }, at);
                return Some(pool.intern_ty(&TyData::Row(pool.row(&RowData {
                    keys: Vec::new(),
                    params: vec![param],
                }))));
            }
            if p.owner != owner {
                return None;
            }
            pool.list_items(args)
                .get(usize::from(p.index.checked_sub(first)?))
                .copied()
        })
    }
}

/// The captures a group's solution added, in the own types of the
/// closures it added them to (`fn.closure.own-type`).
struct SettleCaptures<'a, 'b, 'cx>(&'a Ck<'b, 'cx>);

impl hd_types::TyMap for SettleCaptures<'_, '_, '_> {
    fn ty(&mut self, t: Ty) -> Ty {
        let pool = self.0.pool();
        if !pool.has_fn(t) {
            return t;
        }
        match pool.get(t) {
            TyData::Closure {
                item,
                sub,
                args,
                sig,
                writes,
                ..
            } if item == self.0.b.body().item
                && let Some(&captures) = self.0.spec.solved_captures.get(&sub) =>
            {
                pool.intern_ty(&TyData::Closure {
                    item,
                    sub,
                    args,
                    sig,
                    captures,
                    writes,
                })
            }
            _ => pool.map_children(t, self),
        }
    }
    fn row(&mut self, r: RowId) -> RowId {
        r
    }
    fn keeps_deps(&self) -> bool {
        true
    }
}
