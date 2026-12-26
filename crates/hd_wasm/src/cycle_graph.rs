//! Incremental SCC summaries over fully explored type edges. Interned type
//! shapes have a deterministic structural height, and [`Growth`] says which
//! declarations unfold without end. Both are facts of the type alone, so a
//! type's summary does not depend on which type was asked first.
use hd_base::{DefId, HashMap, HashSet, SliceSort as _};
use hd_types::{AdtId, InternPool, ParamRef, Ty, TyData};

/// Each interned type child/edge is read at most twice, across all roots.
/// Type allocation order and parallel interning do not affect this rank.
#[derive(Default)]
pub struct Ranks {
    done: HashMap<Ty, u32>,
    #[cfg(feature = "testing")]
    pub visits: usize,
}
impl Ranks {
    pub fn get(&mut self, pool: &InternPool, root: Ty) -> u32 {
        #[cfg(feature = "testing")]
        {
            self.visits += 1;
        }
        if let Some(&rank) = self.done.get(&root) {
            return rank;
        }
        let mut work = vec![(root, false)];
        let mut children = Vec::new();
        while let Some((ty, ready)) = work.pop() {
            #[cfg(feature = "testing")]
            {
                self.visits += 1;
            }
            if self.done.contains_key(&ty) {
                continue;
            }
            children.clear();
            pool.types().children(ty, &mut children);
            #[cfg(feature = "testing")]
            {
                self.visits += children.len();
            }
            if ready || children.is_empty() {
                let rank = children
                    .iter()
                    .map(|t| {
                        // ruled out: every argument child completed before
                        // its parent's postorder frame.
                        *crate::emit::required(self.done.get(t), "completed rank child")
                    })
                    .max()
                    .map_or(0, |height| height.saturating_add(1));
                self.done.insert(ty, rank);
            } else {
                work.push((ty, true));
                work.extend(children.iter().rev().map(|&t| (t, false)));
            }
        }
        // ruled out: the immutable type DAG was completed in postorder.
        *crate::emit::required(self.done.get(&root), "completed type rank")
    }
}

/// Which declarations' types can unfold without end, from their declared
/// members alone: .NET's test of recursive generics (ECMA-335 §II.9.2,
/// after Kennedy and Pierce), as the checker tests calls (`selfhost/src/check/grow.hd`). A
/// node is a declaration's parameter `P`; a member that names `E[.., A, ..]`
/// with `P` in `A` gives an edge to that parameter of `E`, which grows when
/// `A` is not `P` itself. The types reached from a declaration are endless
/// exactly when a growing edge lies on a cycle.
///
/// Cost: linear in the members of the declarations reached, each read once,
/// times the parameters a member names.
#[derive(Default)]
pub struct Growth {
    named: HashMap<Ty, Vec<ParamRef>>,
    uses: HashMap<DefId, Uses>,
    walk: hd_base::scc::Online<ParamRef>,
    grows: HashSet<DefId>,
}

/// What one declaration's members do with its parameters.
#[derive(Default)]
struct Uses {
    /// The edges out of its parameters, by parameter.
    edges: Vec<(ParamRef, ParamRef, bool)>,
    /// Whether a member's type is a projection of one (`T.Item`), whose
    /// size only the implementation says.
    projects: bool,
}

impl Uses {
    fn from(&self, p: ParamRef) -> &[(ParamRef, ParamRef, bool)] {
        let start = self.edges.partition_point(|e| e.0.index < p.index);
        let end = self.edges.partition_point(|e| e.0.index <= p.index);
        &self.edges[start..end]
    }
}

impl Growth {
    /// Whether `def` lies on a growing cycle, where `members` gives a
    /// declaration's member types over its own parameters.
    pub fn grows(
        &mut self,
        pool: &InternPool,
        def: DefId,
        members: &dyn Fn(DefId) -> Vec<Ty>,
    ) -> bool {
        let mut roots: Vec<ParamRef> = (self.uses(pool, def, members).edges.iter())
            .map(|e| e.0)
            .collect();
        roots.dedup();
        let mut walk = std::mem::take(&mut self.walk);
        for root in roots {
            walk.visit(root, |event| {
                match event {
                    hd_base::scc::Event::Enter(p, out) => {
                        let uses = self.uses(pool, p.owner, members);
                        out.extend(uses.from(p).iter().map(|e| e.1));
                    }
                    hd_base::scc::Event::Component(cycle, true) => {
                        let inside: HashSet<ParamRef> = cycle.iter().copied().collect();
                        let grown = cycle.iter().any(|p| {
                            let uses = self.uses.get(&p.owner);
                            uses.is_some_and(|u| {
                                u.from(*p).iter().any(|e| e.2 && inside.contains(&e.1))
                            })
                        });
                        if grown {
                            self.grows.extend(cycle.iter().map(|p| p.owner));
                        }
                    }
                    // A parameter alone in no cycle grows nothing.
                    hd_base::scc::Event::Component(_, false)
                    | hd_base::scc::Event::Edge(..)
                    | hd_base::scc::Event::Finish(_) => {}
                }
                true
            });
        }
        self.walk = walk;
        self.grows.contains(&def)
    }

    /// Whether a member of `def` is a projection of a parameter of it.
    pub fn projects(
        &mut self,
        pool: &InternPool,
        def: DefId,
        members: &dyn Fn(DefId) -> Vec<Ty>,
    ) -> bool {
        self.uses(pool, def, members).projects
    }

    fn uses(&mut self, pool: &InternPool, def: DefId, members: &dyn Fn(DefId) -> Vec<Ty>) -> &Uses {
        if !self.uses.contains_key(&def) {
            let mut found = Uses::default();
            let mut work = members(def);
            let mut seen: HashSet<Ty> = HashSet::default();
            while let Some(t) = work.pop() {
                if self.named(pool, t).is_empty() || !seen.insert(t) {
                    continue;
                }
                match pool.get(t) {
                    TyData::Assoc { .. } => found.projects = true,
                    TyData::Ref { inner, .. } => work.push(inner),
                    TyData::Adt(id, args) => {
                        let args = pool.list_items(args);
                        work.extend_from_slice(args);
                        let AdtId::Declared(owner) = id else { continue };
                        for (index, &a) in (0..=u16::MAX).zip(args) {
                            let whole = matches!(pool.get(a), TyData::Param(_));
                            let to = ParamRef { owner, index };
                            let named = self.named(pool, a);
                            found.edges.extend(named.iter().map(|&p| (p, to, !whole)));
                        }
                    }
                    // A function or a trait value is open, and not entered.
                    _ => {}
                }
            }
            found.edges.retain(|e| e.0.owner == def);
            found.edges.sort_stable_by_key(|e| e.0.index);
            self.uses.insert(def, found);
        }
        &self.uses[&def]
    }

    /// The parameters that `t` names, each once.
    fn named(&mut self, pool: &InternPool, t: Ty) -> &[ParamRef] {
        let mut work = vec![(t, false)];
        let mut children = Vec::new();
        while let Some((ty, ready)) = work.pop() {
            if self.named.contains_key(&ty) {
                continue;
            }
            children.clear();
            pool.types().children(ty, &mut children);
            if !ready && !children.is_empty() {
                work.push((ty, true));
                work.extend(children.iter().map(|&t| (t, false)));
                continue;
            }
            let mut out: Vec<ParamRef> = match pool.get(ty) {
                TyData::Param(p) => vec![p],
                _ => Vec::new(),
            };
            for child in &children {
                out.extend(self.named.get(child).into_iter().flatten());
            }
            out.sort_stable_by_key(|p| (p.owner.raw(), p.index));
            out.dedup();
            self.named.insert(ty, out);
        }
        &self.named[&t]
    }
}

#[derive(Clone, Copy, Default)]
pub struct Facts {
    pub value: bool,
    pub object: bool,
    pub recursive: bool,
    pub unknown: bool,
}

pub struct Shape {
    pub parts: Vec<Ty>,
    pub value_open: bool,
    pub object_open: bool,
    /// Whether what it holds unfolds without end: it is not entered, and
    /// counts as open and as able to reach itself.
    pub endless: bool,
}

#[derive(Default)]
pub struct Graph {
    done: HashMap<Ty, Facts>,
    #[cfg(feature = "testing")]
    pub visits: usize,
}

impl Graph {
    /// Each new type/edge is visited once. No native recursion.
    pub fn get(&mut self, root: Ty, mut shape: impl FnMut(Ty) -> Shape) -> Facts {
        #[cfg(feature = "testing")]
        {
            self.visits += 1;
        }
        if let Some(&facts) = self.done.get(&root) {
            return facts;
        }
        let mut nodes = HashMap::default();
        hd_base::scc::Online::default().visit(root, |event| {
            match event {
                hd_base::scc::Event::Enter(ty, out) => {
                    if self.done.contains_key(&ty) {
                        return false;
                    }
                    let mut data = shape(ty);
                    #[cfg(feature = "testing")]
                    {
                        self.visits += 1;
                    }
                    if data.endless {
                        // Unfolding is unknown, never a proof of non-recursion.
                        data.parts.clear();
                        data.value_open = true;
                        data.object_open = true;
                    }
                    out.extend_from_slice(&data.parts);
                    nodes.insert(ty, data);
                }
                hd_base::scc::Event::Edge(_, _) => {
                    #[cfg(feature = "testing")]
                    {
                        self.visits += 1;
                    }
                }
                hd_base::scc::Event::Finish(_) => {
                    #[cfg(feature = "testing")]
                    {
                        self.visits += 1;
                    }
                }
                hd_base::scc::Event::Component(members, cyclic) => {
                    let inside: hd_base::HashSet<Ty> = members.iter().copied().collect();
                    #[cfg(feature = "testing")]
                    {
                        self.visits += members.len();
                    }
                    let mut value = false;
                    let mut unknown = false;
                    for member in members {
                        #[cfg(feature = "testing")]
                        {
                            self.visits += 1;
                        }
                        let data = &nodes[member];
                        value |= data.value_open;
                        unknown |= data.endless;
                        for child in &data.parts {
                            #[cfg(feature = "testing")]
                            {
                                self.visits += 1;
                            }
                            if inside.contains(child) {
                                continue;
                            }
                            // ruled out: an edge leaving a completed SCC reaches
                            // an already completed SCC or an earlier cached query.
                            let facts = crate::emit::required(
                                self.done.get(child),
                                "completed cycle successor",
                            );
                            value |= facts.value;
                            unknown |= facts.unknown;
                        }
                    }
                    for member in members {
                        #[cfg(feature = "testing")]
                        {
                            self.visits += 1;
                        }
                        let data = &nodes[member];
                        let mut object = data.object_open;
                        for child in &data.parts {
                            #[cfg(feature = "testing")]
                            {
                                self.visits += 1;
                            }
                            object |= if inside.contains(child) {
                                value
                            } else {
                                // ruled out: outgoing facts were read in the preceding loop.
                                crate::emit::required(
                                    self.done.get(child),
                                    "completed object successor",
                                )
                                .value
                            };
                        }
                        self.done.insert(
                            *member,
                            Facts {
                                value,
                                object,
                                recursive: cyclic || unknown,
                                unknown,
                            },
                        );
                    }
                }
            }
            true
        });
        // ruled out: the root's DFS frame closed its SCC before the work ended.
        *crate::emit::required(self.done.get(&root), "completed cycle root")
    }
}
