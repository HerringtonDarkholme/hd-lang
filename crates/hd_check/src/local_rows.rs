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

/// How a row reaches another: each owner's type arguments, from its
/// parameter `first` on, in place of its row parameters, then less what
/// the `$.with` blocks around the use supply (`minus`).
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct Via {
    pub args: Vec<(DefId, u16, TyList)>,
    pub minus: RowId,
}

impl Via {
    /// `row` through this, less `minus` (this one's, resolved): poison
    /// keys are dropped.
    pub(crate) fn apply(
        &self,
        cx: &crate::body::BodyCx<'_>,
        pool: hd_types::Types<'_>,
        row: &RowData,
        minus: RowId,
    ) -> RowData {
        let mut d = pool.row_data(pool.subst_row(pool.row(row), &|p| {
            let (_, first, args) = self.args.iter().find(|a| a.0 == p.owner)?;
            pool.list_items(*args)
                .get(usize::from(p.index.checked_sub(*first)?))
                .copied()
        }));
        let minus = pool.row_data(minus);
        let masked = crate::rows::KeyIndex::new(cx, pool, &minus.keys);
        d.keys
            .retain(|&k| !pool.has_poison(k) && !masked.supplies(pool, k));
        d.params.retain(|p| !minus.params.contains(p));
        d
    }
}

/// What a proxy row parameter stands for ([`Proxies`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Origin {
    /// A local function group's row parameter, seen through a [`Via`].
    Node(usize),
    /// The row of a callable in the body's own recursive group, read
    /// while open: it is solved with the module's rows.
    Callee(DefId),
}

struct Proxy {
    param: RowParamRef,
    at: NodeIdx,
    source: Option<(Origin, Via)>,
}

/// The body's row parameters that stand for a row known once a group is
/// solved: a local function group's rows and the rows a body reads open
/// in its own recursive group, in one registry. A trial's proxy stands
/// for the same row, so the registry outlives trials.
#[derive(Default)]
pub(crate) struct Proxies {
    nodes: Vec<Proxy>,
    indices: HashMap<RowParamRef, usize>,
    made: HashMap<(usize, Via), usize>,
    reads: usize,
}

impl Proxies {
    /// A row parameter of `item`'s body for `source`. A local row's view
    /// is made once; each open read is its own, with its call's site.
    fn make(
        &mut self,
        cx: &crate::body::BodyCx<'_>,
        item: DefId,
        at: NodeIdx,
        source: Option<(Origin, Via)>,
    ) -> RowParamRef {
        let key = match &source {
            Some((Origin::Node(i), via)) => Some((*i, via.clone())),
            _ => None,
        };
        if let Some(&i) = key.as_ref().and_then(|k| self.made.get(k)) {
            return self.nodes[i].param;
        }
        let i = self.nodes.len();
        // More than 65536 use another owner, rather than truncating an
        // index or imposing a limit on source programs.
        let owner = cx.names.member(
            item,
            hd_intern::PathKind::Hidden,
            &format!("$row-{}", i >> 16),
        );
        let param = RowParamRef {
            owner,
            // ruled out: `i & 0xFFFF` fits a u16.
            index: u16::try_from(i & 0xFFFF).unwrap_or(u16::MAX),
        };
        match key {
            Some(key) => drop(self.made.insert(key, i)),
            None => self.reads += usize::from(source.is_some()),
        }
        self.nodes.push(Proxy { param, at, source });
        self.indices.insert(param, i);
        param
    }

    /// The open reads, for the module's solve ([`crate::results::add_waits`]).
    pub(crate) fn reads(&self) -> impl Iterator<Item = (RowParamRef, crate::results::RowEdge)> {
        self.nodes.iter().filter_map(|n| match &n.source {
            Some((Origin::Callee(callee), via)) => Some((
                n.param,
                crate::results::RowEdge {
                    callee: *callee,
                    via: via.clone(),
                    at: n.at,
                },
            )),
            _ => None,
        })
    }

    fn read(&self, i: usize) -> bool {
        matches!(self.nodes[i].source, Some((Origin::Callee(_), _)))
    }

    /// Whether the body read a row open.
    pub(crate) fn has_reads(&self) -> bool {
        self.reads > 0
    }
}

#[derive(Clone, PartialEq)]
struct CaptureNode {
    sub: u32,
    locals: usize,
    own: Option<LocalId>,
}

/// [`Ck::check_row`] of a callee's row that a written row decides once
/// the group is solved: the row frames from `base` up, as they stood at
/// the call.
#[derive(Clone, PartialEq)]
struct Deferred {
    row: RowId,
    at: NodeIdx,
    base: usize,
    frames: Vec<RowFrame>,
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
    /// The first of the group's proxies ([`Proxies`]).
    first: usize,
    /// The row frames around the group, which outlive it.
    frames: usize,
    /// The diagnostics before the group, which its own reports follow.
    diag_base: usize,
    /// The inference trail before the group: the solutions it made since
    /// may name its rows.
    infer: hd_types::unify::Snapshot,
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
        first: usize,
        (frames, diag_base): (usize, usize),
        infer: hd_types::unify::Snapshot,
    ) -> Self {
        Self {
            first,
            frames,
            diag_base,
            infer,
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
            equations: self.equations.len(),
            captures: self.captures.len(),
            capture_facts: self.capture_facts.len(),
            capture_edges: self.capture_edges.len(),
            deferred: self.deferred.len(),
            uses: self.uses.len(),
        }
    }

    pub(crate) fn rollback(&mut self, mark: Mark) {
        self.equations.truncate(mark.equations);
        for node in self.captures.drain(mark.captures..) {
            self.capture_indices.remove(&node.sub);
        }
        self.capture_facts.truncate(mark.capture_facts);
        self.capture_edges.truncate(mark.capture_edges);
        self.deferred.truncate(mark.deferred);
        self.uses.truncate(mark.uses);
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

    /// The group's least rows ([`least_rows`]), and the sites where a key
    /// grew past the instantiation depth limit. The open reads among its
    /// proxies are the module's.
    fn solve(&self, ck: &mut Ck<'_, '_>) -> StageResult<Solution> {
        let captures = self.solve_captures(ck)?;
        let pool = ck.pool();
        let (cx, infer, fuel, proxies) = (ck.cx, &ck.infer, &mut ck.fuel, &ck.proxies);
        let first = self.first;
        let nodes = &proxies.nodes[first..];
        let edges = (nodes.iter().enumerate()).filter_map(|(i, node)| match node.source {
            Some((Origin::Node(source), _)) => Some((source - first, i, i)),
            _ => None,
        });
        let seeds = (self.equations.iter())
            .map(|&(i, row)| (i - first, None, pool.row_data(infer.resolve_row(pool, row))));
        let mut errors = HashSet::default();
        let rows = least_rows(
            pool,
            nodes.len(),
            seeds,
            edges,
            &|p| {
                let i = *proxies.indices.get(&p)?;
                (i >= first && !proxies.read(i)).then(|| i - first)
            },
            |i, row| {
                let Some((_, via)) = &nodes[i].source else {
                    return row;
                };
                let mut row = via.apply(cx, pool, &row, infer.resolve_row(pool, via.minus));
                row.keys = (row.keys.into_iter())
                    .map(|k| infer.resolve(pool, k))
                    .collect();
                row
            },
            |i, _| {
                errors.insert(nodes[i].at);
            },
            || {
                if fuel.charge(1) {
                    Ok(())
                } else {
                    crate::body::out_of_fuel()
                }
            },
        )?;
        let rows = (nodes.iter().zip(rows))
            .filter(|(node, _)| !matches!(node.source, Some((Origin::Callee(_), _))))
            .map(|(node, row)| (node.param, pool.row(&row)))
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

/// The least rows of a system of row equations, local or the module's
/// (`req.row.omitted.cycle`): each node's row holds its `seeds`, and each
/// edge `(source, target, t)` adds `apply(t, row(source))` to the
/// target's row. A row parameter `node_of` maps is that node's row,
/// joined by an identity edge when it appears. A key an edge adds (a
/// seed's own keys are the body's) nested past the instantiation depth
/// limit is not added: `deep` gets the node and edge.
/// A semi-naive worklist, as a dataflow solver keeps one (rustc's
/// `rustc_mir_dataflow`, LLVM's SCCP): only a node's new facts cross its
/// edges. Cost O((nodes + edges) * K) for K distinct facts, one `charge`
/// per delta an edge carries.
pub(crate) fn least_rows<T: Copy + Eq + std::hash::Hash>(
    pool: hd_types::Types<'_>,
    nodes: usize,
    seeds: impl IntoIterator<Item = (usize, Option<T>, RowData)>,
    edges: impl IntoIterator<Item = (usize, usize, T)>,
    node_of: &dyn Fn(RowParamRef) -> Option<usize>,
    mut apply: impl FnMut(T, RowData) -> RowData,
    mut deep: impl FnMut(usize, Option<T>),
    mut charge: impl FnMut() -> StageResult<()>,
) -> StageResult<Vec<RowData>> {
    let mut rows = vec![RowData::default(); nodes];
    let mut seen: Vec<HashSet<Fact>> = vec![HashSet::default(); nodes];
    let mut readers: Vec<Vec<(usize, Option<T>)>> = vec![Vec::new(); nodes];
    for (source, target, t) in edges {
        readers[source].push((target, Some(t)));
    }
    // A delta for a node, from an edge or a seed: what it adds is sent on
    // to the node's readers.
    let mut queue: VecDeque<_> = (seeds.into_iter())
        .map(|(i, via, row)| (i, via, via.is_some(), row))
        .collect();
    while let Some((i, via, checked, delta)) = queue.pop_front() {
        let mut new = RowData::default();
        for k in delta.keys {
            if checked && crate::results::depth(pool, k, 0) > crate::results::MAX_KEY_DEPTH {
                deep(i, via);
            } else if seen[i].insert(Fact::Key(k)) {
                new.keys.push(k);
            }
        }
        for p in delta.params {
            match node_of(p) {
                Some(source) if !readers[source].contains(&(i, None)) => {
                    readers[source].push((i, None));
                    queue.push_back((i, None, true, rows[source].clone()));
                }
                Some(_) => {}
                None if seen[i].insert(Fact::Param(p)) => new.params.push(p),
                None => {}
            }
        }
        if new.keys.is_empty() && new.params.is_empty() {
            continue;
        }
        rows[i].keys.extend_from_slice(&new.keys);
        rows[i].params.extend_from_slice(&new.params);
        for &(target, t) in &readers[i] {
            charge()?;
            let add = t.map_or_else(|| new.clone(), |t| apply(t, new.clone()));
            queue.push_back((target, t, true, add));
        }
    }
    Ok(rows)
}

impl Ck<'_, '_> {
    /// Opens a group at a named local function when none is open:
    /// whether this declaration is the group's root.
    pub(crate) fn local_rows_open(&mut self) -> bool {
        if self.spec.local_rows.is_some() {
            return false;
        }
        let rows = LocalRows::new(
            self.proxies.nodes.len(),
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
        self.spec.local_rows.as_ref()?;
        Some(self.proxy_row(at, None))
    }

    /// A new proxy row parameter for `source` ([`Proxies`]), as a row.
    pub(crate) fn proxy_row(&mut self, at: NodeIdx, source: Option<(Origin, Via)>) -> RowId {
        let item = self.b.body().item;
        let param = self.proxies.make(self.cx, item, at, source);
        self.pool().row(&RowData {
            keys: Vec::new(),
            params: vec![param],
        })
    }

    pub(crate) fn local_row_equation(&mut self, header: RowId, row: RowId) {
        let params = self.pool().row_data(header).params;
        for p in params {
            if let Some(i) = self.local_proxy(p)
                && let Some(d) = self.spec.local_rows_mut()
            {
                d.equations.push((i, row));
            }
        }
    }

    /// The proxy `p` is when it is a row of the open group.
    fn local_proxy(&self, p: RowParamRef) -> Option<usize> {
        let d = self.spec.local_rows.as_ref()?;
        let i = *self.proxies.indices.get(&p)?;
        (i >= d.first && !self.proxies.read(i)).then_some(i)
    }

    pub(crate) fn local_row_open(&self, row: RowId) -> bool {
        let params = self.pool().row_data(row).params;
        params.iter().any(|p| self.local_proxy(*p).is_some())
    }

    /// Whether `row` is known only once a group is solved: the open local
    /// function group's, or this body's recursive group's.
    pub(crate) fn row_later(&self, row: RowId) -> bool {
        let params = self.pool().row_data(row).params;
        params.iter().any(|p| {
            self.local_proxy(*p).is_some()
                || (self.proxies.indices.get(p)).is_some_and(|&i| self.proxies.read(i))
        })
    }

    /// Records [`Ck::fit_row`] of `got` against `want` when a row known
    /// once a group is solved decides it: whether it waits for the
    /// solution, checked when the body's rows are all solved
    /// ([`crate::results::Wait`]).
    pub(crate) fn defer_fit(
        &mut self,
        got: RowId,
        want: RowId,
        n: NodeRef<'_>,
        what: &str,
    ) -> bool {
        if !self.row_later(got) && !self.row_later(want) {
            return false;
        }
        (self.spec.row_waits_mut()).push(crate::results::Wait::Fit {
            got,
            want,
            at: n.index(),
            what: what.to_owned(),
        });
        true
    }

    /// Records the row comparisons ([`Ck::rows_equal`]) a group's
    /// solution decides for the conversion of `got` to `want` at `n`,
    /// which fits if they hold.
    pub(crate) fn defer_equal(
        &mut self,
        pairs: Vec<(RowId, RowId)>,
        (got, want): (Ty, Ty),
        n: NodeRef<'_>,
        what: &str,
    ) {
        self.spec.row_waits_mut().push(crate::results::Wait::Equal {
            pairs,
            got,
            want,
            at: n.index(),
            what: what.to_owned(),
        });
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
        d.deferred.push(Deferred {
            row,
            at: n.index(),
            base,
            frames: self.rows[base..].to_vec(),
        });
        true
    }

    /// A requirement of the proxy `p` at `n`: the omitted row around it
    /// takes `p` less the keys of the `$.with` blocks between, a proxy of
    /// its own. A written row decides an open read once its callee is
    /// solved (`Wait::Call`), or now if it is solved by then; one around
    /// a local row decides it after the group ([`Ck::defer_row`]).
    pub(crate) fn proxy_requirement(&mut self, p: RowParamRef, n: NodeRef<'_>) -> bool {
        let Some(&i) = self.proxies.indices.get(&p) else {
            return false;
        };
        let (origin, own) = match &self.proxies.nodes[i].source {
            Some((Origin::Callee(c), via)) => (Origin::Callee(*c), via.clone()),
            _ if self.local_proxy(p).is_some() => (
                Origin::Node(i),
                Via {
                    args: Vec::new(),
                    minus: RowId::EMPTY,
                },
            ),
            _ => return false,
        };
        let pool = self.pool();
        let mut mask = RowData::default();
        for f in (0..self.rows.len()).rev() {
            let written = match &self.rows[f] {
                RowFrame::With(row) => {
                    let row = pool.row_data(*row);
                    mask.keys.extend(row.keys);
                    mask.params.extend(row.params);
                    continue;
                }
                RowFrame::Any => return true,
                RowFrame::Inferred { .. } | RowFrame::Closure { written: None, .. } => None,
                // ruled out for a local row: a written row decides it
                // after the group ([`Ck::defer_row`]), before this asks.
                _ if matches!(origin, Origin::Node(_)) => return true,
                RowFrame::Declared(r)
                | RowFrame::Profile { row: r, .. }
                | RowFrame::Closure {
                    written: Some(r), ..
                } => Some(*r),
            };
            let mut minus = pool.row_data(own.minus);
            minus.keys.extend(&mask.keys);
            minus.params.extend(&mask.params);
            let via = Via {
                args: own.args.clone(),
                minus: pool.row(&minus),
            };
            if let Origin::Callee(callee) = origin
                && !matches!(self.rows[f], RowFrame::Inferred { .. })
            {
                let now = (!matches!(self.rows[f], RowFrame::Declared(_)))
                    .then(|| crate::results::row_now(self.cx, callee, RowId::EMPTY))
                    .flatten();
                if let Some(solved) = now {
                    // The frames around the call apply their own keys.
                    let row = own.apply(self.cx, pool, &pool.row_data(solved), own.minus);
                    self.check_row(self.infer.resolve_row(pool, pool.row(&row)), n);
                    return true;
                }
                if let Some(written) = written {
                    // ruled out for a test case: no body calls it, so no
                    // row it reads waits on the bodies being checked.
                    let at = n.index();
                    let edge = crate::results::RowEdge { callee, via, at };
                    let wait = crate::results::Wait::Call { edge, written };
                    self.spec.row_waits_mut().push(wait);
                    return true;
                }
            }
            // An open read here is its own, with this call's site.
            let param = if matches!(origin, Origin::Node(_))
                && mask.keys.is_empty()
                && mask.params.is_empty()
            {
                p
            } else {
                let item = self.b.body().item;
                (self.proxies).make(self.cx, item, n.index(), Some((origin, via)))
            };
            if let RowFrame::Closure { used, .. } | RowFrame::Inferred { used, .. } =
                &mut self.rows[f]
            {
                used.params.push(param);
                self.spec.log_outer(crate::speculative::Outer::RowParam(f));
            }
            return true;
        }
        true
    }

    /// `row` with the solved rows of the body's closed groups in place of
    /// their row parameters.
    pub(crate) fn settle_row(&self, row: RowId) -> RowId {
        let solved = &self.spec.solved_rows;
        if solved.is_empty() {
            return row;
        }
        settle_row(self.pool(), row, &|p| solved.get(&p).copied())
    }

    /// `t` with the solved rows of the body's closed groups in place of
    /// their row parameters, and the captures their solution added in a
    /// closure's own type.
    pub(crate) fn settle_ty(&self, t: Ty) -> Ty {
        let solved = &self.spec.solved_rows;
        let pool = self.pool();
        if solved.is_empty() && self.spec.solved_captures.is_empty() {
            return t;
        }
        let t = settle_ty(pool, t, &|p| solved.get(&p).copied());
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
    fn run_deferred(&mut self, d: Deferred) {
        let n = self.cx.src.parse.tree.node(d.at);
        let row = self.settle_row(d.row);
        let at = d.base.min(self.rows.len());
        let around = self.rows.split_off(at);
        self.rows.extend(d.frames);
        self.check_row(row, n);
        self.rows.truncate(at);
        self.rows.extend(around);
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
        let item = self.b.body().item;
        let (cx, proxies) = (self.cx, std::cell::RefCell::new(&mut self.proxies));
        let open = self.spec.local_rows.as_ref().map(|d| d.first);
        pool.subst(ty, &|p| {
            let p_ref = RowParamRef {
                owner: p.owner,
                index: p.index,
            };
            let mut proxies = proxies.borrow_mut();
            if let Some(&i) = proxies.indices.get(&p_ref)
                && open.is_some_and(|first| i >= first && !proxies.read(i))
            {
                let via = Via {
                    args: vec![(owner, first, args)],
                    minus: RowId::EMPTY,
                };
                let param = proxies.make(cx, item, at, Some((Origin::Node(i), via)));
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

/// `row` with each row parameter `solved` knows in place: a group's
/// solution, or an open read's ([`crate::results::take`]).
pub(crate) fn settle_row(
    pool: hd_types::Types<'_>,
    row: RowId,
    solved: &dyn Fn(RowParamRef) -> Option<RowId>,
) -> RowId {
    if !pool
        .row_data(row)
        .params
        .iter()
        .any(|p| solved(*p).is_some())
    {
        return row;
    }
    pool.subst_row(row, &|p| row_of(pool, p, solved))
}

/// `t` with [`settle_row`] applied to each row in it.
pub(crate) fn settle_ty(
    pool: hd_types::Types<'_>,
    t: Ty,
    solved: &dyn Fn(RowParamRef) -> Option<RowId>,
) -> Ty {
    if !pool.has_param(t) {
        return t;
    }
    pool.subst(t, &|p| row_of(pool, p, solved))
}

fn row_of(
    pool: hd_types::Types<'_>,
    p: hd_types::ParamRef,
    solved: &dyn Fn(RowParamRef) -> Option<RowId>,
) -> Option<Ty> {
    let r = solved(RowParamRef {
        owner: p.owner,
        index: p.index,
    })?;
    Some(pool.intern_ty(&TyData::Row(r)))
}
