//! Declaration rules that compare several declarations: module names
//! (`names.module.unique`, `names.tests.unique`), supertrait member names
//! (`trait.super.no-redeclare`, `trait.sealed.member-names`), inherent member names
//! (`trait.inherent.unique-unifying`) and embedded types
//! (`data.struct.embed.struct-only`, `data.embed.depth`, `data.embed.depth.self`). They run once the
//! unit's items are lowered, over every module of the unit; a type
//! or trait from another unit is read from its frozen interface.

use hd_base::SliceSort as _;
use hd_base::{HashMap, HashSet};
use hd_types::AdtId;
use std::borrow::Cow;

use hd_base::{DefId, Span, Symbol};
use hd_diag::{Code, DiagBuf};
use hd_syntax::{NodeRef, SyntaxKind};
use hd_types::TyData;

use super::{Head, ModIn, ModOut, Resolver, member_name};
use crate::header::{HeadKey, Universe};
use crate::iface::{HeadKind, ImplKind, Item, ItemData, Names};
use crate::view::Src;

/// The embedding chain limit of `data.embed.depth`.
const MAX_EMBED_DEPTH: usize = 3;

/// The longest chain length the depth walk counts: the first past the limit.
const EMBED_CAP: usize = MAX_EMBED_DEPTH + 1;

/// The unit's modules with their heads and lowered items.
struct Unit<'a, 't> {
    names: Names<'a>,
    mods: &'a [ModIn<'t>],
    heads: &'a [Vec<Head<'t>>],
    /// Every lowered item of the unit, by definition; the first of a
    /// repeated declaration wins.
    own: HashMap<DefId, &'a Item>,
}

/// Reports the cross-declaration rules of one unit.
pub(super) fn check(
    r: &Resolver<'_, '_>,
    mods: &[ModIn<'_>],
    heads: &[Vec<Head<'_>>],
    out: &[ModOut],
    diags: &mut DiagBuf,
) {
    let mut own = HashMap::default();
    for it in out.iter().flat_map(|m| &m.items) {
        own.entry(it.def).or_insert(it);
    }
    let f = Unit {
        names: r.cx.names,
        mods,
        heads,
        own,
    };
    let item = |d: DefId| -> Option<Cow<'_, Item>> {
        f.own
            .get(&d)
            .map(|i| Cow::Borrowed(*i))
            .or_else(|| r.item(d).map(Cow::Owned))
    };
    f.module_names(diags);
    f.supertrait_members(&item, diags);
    f.impl_sealed_members(&item, diags);
    f.inherent_members(diags);
    f.embedding(&item, diags);
}

impl Unit<'_, '_> {
    /// A module declares each name once, whatever the kind
    /// (`names.module.unique`, `fn.name.no-overloading`), reported on the
    /// later declaration. The items of a `tests:` block are the scope
    /// builder's (`test_scope_of`).
    fn module_names(&self, diags: &mut DiagBuf) {
        for (m, heads) in self.mods.iter().zip(self.heads) {
            let mut seen = HashSet::default();
            for h in heads
                .iter()
                .filter(|h| h.kind != HeadKind::Impl && h.local.is_none() && h.test.is_none())
            {
                if !seen.insert(h.name) {
                    if heads
                        .iter()
                        .filter(|other| other.name == h.name)
                        .any(|other| super::has_cfg(&m.src, other.node))
                    {
                        continue;
                    }
                    let msg = format!(
                        "`{}` is already declared in this module",
                        self.names.text(h.name)
                    );
                    diags.error(Code::DuplicateModuleName, m.src.span(h.node), &msg);
                    continue;
                }
                self.session_redeclared(m, h, diags);
            }
        }
    }

    /// An input of a session declares no name the session holds already
    /// (`cli.repl.redeclare.binding`, `cli.repl.redeclare.type`), reported
    /// on the declaration's name. Shadowing the prelude is not redeclaring.
    fn session_redeclared(&self, m: &ModIn<'_>, h: &Head<'_>, diags: &mut DiagBuf) {
        let Some(session) = &m.session else { return };
        let Some(&row) = session.scope.index.get(&h.name) else {
            return;
        };
        if session.scope.origin[row as usize] == crate::Origin::Prelude {
            return;
        }
        let Some(by) = session.declared_by.get(&h.name) else {
            return;
        };
        let (code, hint) = if h.kind.is_type() || h.kind == HeadKind::Trait {
            (Code::DuplicateType, "give the new one another name")
        } else {
            (
                Code::DuplicateBinding,
                "give it another name, or bind a `let` and assign it",
            )
        };
        let msg = format!(
            "`{}` is already declared by {by}; {hint}",
            self.names.text(h.name)
        );
        let span = super::head_name_span(&m.src, h);
        diags.error(code, span, &msg);
    }

    /// A child trait declares no member named like a member of any of its
    /// transitive supertraits, reported on the child's member.
    fn supertrait_members<'i>(
        &self,
        item: &dyn Fn(DefId) -> Option<Cow<'i, Item>>,
        diags: &mut DiagBuf,
    ) {
        for (m, heads) in self.mods.iter().zip(self.heads) {
            for h in heads.iter().filter(|h| h.kind == HeadKind::Trait) {
                let Some(it) = self.own.get(&h.def) else {
                    continue;
                };
                let ItemData::Trait(t) = &it.data else {
                    continue;
                };
                let inherited = self.inherited_members(item, h.def, &t.supers);
                if inherited.is_empty() {
                    continue;
                }
                for f in Src::child(h.node, SyntaxKind::Block)
                    .into_iter()
                    .flat_map(NodeRef::children)
                    .filter(|c| {
                        matches!(
                            c.kind(),
                            SyntaxKind::FnDecl | SyntaxKind::AssociatedTypeDecl
                        )
                    })
                {
                    let Some(t) = member_name(&m.src, f) else {
                        continue;
                    };
                    let name = m.src.text(t);
                    if let Some(&sealed) = inherited.get(&self.names.syms.intern(name)) {
                        // `trait.sealed.member-names.error`: a sealed
                        // trait's member has its own error code.
                        let (code, msg) = if sealed {
                            (
                                Code::SealedTraitImplementation,
                                format!(
                                    "`{name}` is a member of a sealed supertrait of `{}`, which the compiler supplies",
                                    self.names.text(h.name)
                                ),
                            )
                        } else {
                            (
                                Code::DuplicateTraitMember,
                                format!(
                                    "`{name}` is already a member of a supertrait of `{}`",
                                    self.names.text(h.name)
                                ),
                            )
                        };
                        diags.error(code, m.src.span(f), &msg);
                    }
                }
            }
        }
    }

    /// The member names of the transitive supertraits `supers` of `owner`,
    /// each with whether a sealed trait declares it.
    fn inherited_members<'i>(
        &self,
        item: &dyn Fn(DefId) -> Option<Cow<'i, Item>>,
        owner: DefId,
        supers: &[hd_types::Ty],
    ) -> HashMap<Symbol, bool> {
        let pool = self.names.pool;
        let mut inherited: HashMap<Symbol, bool> = HashMap::default();
        let mut visited = HashSet::from_iter([owner]);
        let mut todo = supers.to_vec();
        while let Some(s) = todo.pop() {
            let Some((def, _)) = pool.trait_value(s) else {
                continue;
            };
            if !visited.insert(def) {
                continue;
            }
            if let Some(sup) = item(def)
                && let ItemData::Trait(st) = &sup.data
            {
                let sealed = self.names.known.is_sealed(def);
                let names = st
                    .methods
                    .iter()
                    .map(|(n, _)| *n)
                    .chain(st.assoc.iter().map(|(n, _)| *n));
                for n in names {
                    *inherited.entry(n).or_default() |= sealed;
                }
                todo.extend(st.supers.iter().copied());
            }
        }
        inherited
    }

    /// An implementation of a trait with a sealed supertrait writes no
    /// member of that sealed trait (`trait.sealed.member-names.impl`),
    /// reported on the member.
    fn impl_sealed_members<'i>(
        &self,
        item: &dyn Fn(DefId) -> Option<Cow<'i, Item>>,
        diags: &mut DiagBuf,
    ) {
        for (m, heads) in self.mods.iter().zip(self.heads) {
            for h in heads.iter().filter(|h| h.kind == HeadKind::Impl) {
                let Some(Item {
                    data:
                        ItemData::Impl {
                            trait_,
                            kind: ImplKind::Written,
                            ..
                        },
                    ..
                }) = self.own.get(&h.def).copied()
                else {
                    continue;
                };
                let Some(tr) = item(*trait_) else {
                    continue;
                };
                let ItemData::Trait(t) = &tr.data else {
                    continue;
                };
                let inherited = self.inherited_members(item, *trait_, &t.supers);
                for f in Src::child(h.node, SyntaxKind::Block)
                    .into_iter()
                    .flat_map(NodeRef::children)
                    .filter(|c| c.kind() == SyntaxKind::FnDecl)
                {
                    let Some(t) = member_name(&m.src, f) else {
                        continue;
                    };
                    let name = m.src.text(t);
                    if inherited.get(&self.names.syms.intern(name)) == Some(&true) {
                        let msg = format!(
                            "`{name}` is a member of a sealed supertrait, which the compiler supplies"
                        );
                        diags.error(Code::SealedTraitImplementation, m.src.span(f), &msg);
                    }
                }
            }
        }
    }

    /// Two inherent members with one name are an error when their
    /// implementations' targets unify, two members of one implementation
    /// included. The later member is reported.
    fn inherent_members(&self, diags: &mut DiagBuf) {
        type Decl = (DefId, Vec<hd_types::Ty>, Span, bool);

        // By member name: each declaration's implementation, target and place.
        let mut by_name: HashMap<String, Vec<Decl>> = HashMap::default();
        let mut order = Vec::new();
        for (m, heads) in self.mods.iter().zip(self.heads) {
            for h in heads.iter().filter(|h| h.kind == HeadKind::Impl) {
                let Some(Item {
                    data:
                        ItemData::Impl {
                            trait_,
                            self_ty,
                            kind: ImplKind::Written,
                            ..
                        },
                    ..
                }) = self.own.get(&h.def).copied()
                else {
                    continue;
                };
                if *trait_ != DefId::NONE {
                    continue;
                }
                // The bound list belongs to the implementation, not to each
                // member. Expand it once; primitive family size is fixed.
                let targets = self.targets(h.def, *self_ty);
                for f in Src::child(h.node, SyntaxKind::Block)
                    .into_iter()
                    .flat_map(NodeRef::children)
                    .filter(|c| c.kind() == SyntaxKind::FnDecl)
                {
                    let Some(t) = member_name(&m.src, f) else {
                        continue;
                    };
                    let name = m.src.text(t).to_owned();
                    if !by_name.contains_key(&name) {
                        order.push(name.clone());
                    }
                    by_name.entry(name).or_default().push((
                        h.def,
                        targets.clone(),
                        m.src.span(f),
                        super::has_cfg(&m.src, f),
                    ));
                }
            }
        }
        let u = Universe {
            names: self.names,
            impls: HashMap::default(),
        };
        // Per name, the earlier members by the head of each target
        // (`Universe::head_key`): only members whose targets share a head,
        // or have none, can unify, so each member is compared with those
        // alone, not with every earlier member of its name (#1929).
        let mut by_head: HashMap<HeadKey, Vec<usize>> = HashMap::default();
        let mut wild: Vec<usize> = Vec::new();
        let mut cands: Vec<usize> = Vec::new();
        for name in order {
            let decls = &by_name[&name];
            by_head.clear();
            wild.clear();
            for (j, (def, tys, span, configured)) in decls.iter().enumerate() {
                cands.clear();
                let keys: Vec<Option<HeadKey>> = tys.iter().map(|&t| u.head_key(t)).collect();
                if keys.iter().any(Option::is_none) {
                    cands.extend(0..j);
                } else {
                    for k in keys.iter().flatten() {
                        cands.extend(by_head.get(k).into_iter().flatten());
                    }
                    cands.extend(&wild);
                    cands.sort_stable();
                    cands.dedup();
                }
                crate::work::member_pairs(cands.len() as u64 + 1);
                let clash =
                    cands
                        .iter()
                        .map(|&i| &decls[i])
                        .any(|(d, ts, _, earlier_configured)| {
                            if d == def && (*configured || *earlier_configured) {
                                return false;
                            }
                            ts.iter().any(|t| {
                                tys.iter().any(|ty| {
                                    let mut sub = HashMap::default();
                                    u.unify(*t, *ty, *d, *def, &mut sub)
                                })
                            })
                        });
                if clash {
                    let msg = format!(
                        "`{name}` is already an inherent member of a type this one unifies with"
                    );
                    diags.error(Code::DuplicateInherentMember, *span, &msg);
                }
                if keys.iter().any(Option::is_none) {
                    wild.push(j);
                } else {
                    for k in keys.into_iter().flatten() {
                        let at = by_head.entry(k).or_default();
                        if at.last() != Some(&j) {
                            at.push(j);
                        }
                    }
                }
            }
        }
    }

    /// The targets an inherent implementation stands for. A target that is a
    /// bare parameter bounded by a trait, as in `impl[N < Integer] N`, is a
    /// numeric family and stands for one implementation per type that
    /// implements the bound (`trait.target.numeric-family.each`), so a
    /// member of it clashes only with a member of one of those types. Any
    /// other target stands for itself.
    ///
    /// The sealed primitive families have a language-defined member set,
    /// independent of which unit declares their trait implementations.
    fn targets(&self, def: DefId, self_ty: hd_types::Ty) -> Vec<hd_types::Ty> {
        let pool = self.names.pool;
        let TyData::Param(p) = pool.get(self_ty) else {
            return vec![self_ty];
        };
        let bound = self
            .own
            .get(&def)
            .filter(|_| p.owner == def)
            .and_then(|imp| imp.generics.get(usize::from(p.index)))
            .and_then(|g| g.sealed_bound(&self.names))
            .map(|(b, ..)| b);
        let Some(bound) = bound else {
            return vec![self_ty];
        };
        let known = self.names.known;
        let integers = bound == known.integer || bound == known.num;
        let floats = bound == known.float || bound == known.num;
        if !integers && !floats {
            return vec![self_ty];
        }
        hd_types::Prim::ALL
            .into_iter()
            .filter(|p| (integers && p.is_integer()) || (floats && p.is_float()))
            .map(hd_types::Ty::prim)
            .collect()
    }

    /// An embedded field names a struct type, generic or not: not an enum, a
    /// newtype, a trait value, a built-in or collection type, a function
    /// type, or a type parameter (`data.struct.embed.struct-only`).
    fn embedded_data_only<'i>(
        &self,
        item: &dyn Fn(DefId) -> Option<Cow<'i, Item>>,
        diags: &mut DiagBuf,
    ) {
        let pool = self.names.pool;
        let known = self.names.known;
        let is_part = |ty| match pool.get(ty) {
            TyData::Adt(AdtId::Declared(def), _) if def.get().is_some() => {
                def != known.list
                    && def != known.map
                    && item(def).is_none_or(|i| i.kind() == Some(HeadKind::Struct))
            }
            _ => false,
        };
        for (m, heads) in self.mods.iter().zip(self.heads) {
            for h in heads.iter().filter(|h| h.kind == HeadKind::Struct) {
                let Some(Item {
                    data: ItemData::Struct(fields, _),
                    ..
                }) = self.own.get(&h.def).copied()
                else {
                    continue;
                };
                let nodes = Src::child(h.node, SyntaxKind::Block)
                    .into_iter()
                    .flat_map(NodeRef::children)
                    .filter(|c| c.kind() == SyntaxKind::EmbeddedField);
                for (f, node) in fields.iter().filter(|f| f.embedded).zip(nodes) {
                    if !pool.has_poison(f.ty) && !is_part(f.ty) {
                        let msg = format!(
                            "`{}` is not a struct, so it cannot be embedded",
                            self.names.text(f.name)
                        );
                        diags.error(Code::EmbeddedNonStruct, m.src.span(node), &msg);
                    }
                }
            }
        }
    }

    /// A struct embeds no chain deeper than three levels, and never
    /// itself: a cycle is reported on its first declared type, in place of
    /// the depth error.
    fn embedding<'i>(&self, item: &dyn Fn(DefId) -> Option<Cow<'i, Item>>, diags: &mut DiagBuf) {
        let pool = self.names.pool;
        // The structs embedded by `d`, by embedded field, in order.
        let parts = |d: DefId| -> Vec<Option<DefId>> {
            let Some(it) = item(d) else {
                return Vec::new();
            };
            let ItemData::Struct(fields, _) = &it.data else {
                return Vec::new();
            };
            fields
                .iter()
                .filter(|f| f.embedded)
                .map(|f| match pool.get(f.ty) {
                    TyData::Adt(AdtId::Declared(def), _)
                        if matches!(item(def).map(|i| i.kind()), Some(Some(HeadKind::Struct))) =>
                    {
                        Some(def)
                    }
                    _ => None,
                })
                .collect()
        };
        // A path of embedded types from `from` to `to`, if any, that stays
        // inside `to`'s strongly connected component: a type outside it
        // cannot reach `to`, so skipping it keeps the path DFS finds. Each
        // stack entry is an arena slot with a link to its parent, so no
        // entry copies its path.
        let reaches = |from: DefId, to: DefId, in_comp: &dyn Fn(DefId) -> bool| {
            let mut seen = HashSet::default();
            let mut arena: Vec<(DefId, usize)> = vec![(from, usize::MAX)];
            let mut stack = vec![0usize];
            while let Some(at) = stack.pop() {
                crate::work::embed_step();
                let last = arena[at].0;
                if last == to {
                    let mut path = Vec::new();
                    let mut cur = at;
                    while cur != usize::MAX {
                        path.push(arena[cur].0);
                        cur = arena[cur].1;
                    }
                    path.reverse();
                    return Some(path);
                }
                if !seen.insert(last) {
                    continue;
                }
                for p in parts(last).into_iter().rev().flatten() {
                    if in_comp(p) {
                        arena.push((p, at));
                        stack.push(arena.len() - 1);
                    }
                }
            }
            None
        };
        self.embedded_data_only(item, diags);
        // The declaration order of every struct of the unit.
        let order: Vec<DefId> = self
            .heads
            .iter()
            .flatten()
            .filter(|h| h.kind == HeadKind::Struct)
            .map(|h| h.def)
            .collect();
        let index: HashMap<DefId, u32> = order
            .iter()
            .enumerate()
            .map(|(i, d)| (*d, hd_base::scc::node(i)))
            .collect();
        let rank = |d: DefId| index.get(&d).map_or(usize::MAX, |i| *i as usize);
        // The embedding graph's components, once: a type is on a cycle
        // exactly when its component is one. Only the unit's own structs
        // can be on a cycle, a dependency never embeds back into the unit.
        let comps = hd_base::scc::sccs(order.len(), |v, out| {
            crate::work::embed_step();
            out.extend(
                parts(order[v as usize])
                    .into_iter()
                    .flatten()
                    .filter_map(|p| index.get(&p).copied()),
            );
        });
        let comp_of = |d: DefId| index.get(&d).map(|i| comps.comp[*i as usize]);
        // The longest embedding chain below a type, capped at the first
        // length past the limit, memoized per type: each type is entered
        // once and each embedded field read once, on an explicit stack. A
        // type on the walk's stack cuts it, as a cycle does.
        let mut depth: HashMap<DefId, (usize, Option<DefId>)> = HashMap::default();
        let mut deepest = |from: DefId| -> Vec<DefId> {
            struct Frame {
                d: DefId,
                kids: Vec<DefId>,
                next: usize,
                best: (usize, Option<DefId>),
            }
            let enter = |d: DefId| Frame {
                d,
                kids: parts(d).into_iter().flatten().collect(),
                next: 0,
                best: (1, None),
            };
            if !depth.contains_key(&from) {
                let mut on_stack: HashSet<DefId> = HashSet::default();
                on_stack.insert(from);
                let mut stack = vec![enter(from)];
                while let Some(top) = stack.last_mut() {
                    crate::work::embed_step();
                    if top.best.0 >= EMBED_CAP || top.next == top.kids.len() {
                        let Some(Frame { d, best, .. }) = stack.pop() else {
                            break;
                        };
                        on_stack.remove(&d);
                        depth.insert(d, best);
                        if let Some(parent) = stack.last_mut()
                            && best.0 + 1 > parent.best.0
                        {
                            parent.best = (best.0 + 1, Some(d));
                        }
                        continue;
                    }
                    let p = top.kids[top.next];
                    top.next += 1;
                    if on_stack.contains(&p) {
                        continue;
                    }
                    if let Some(&(len, _)) = depth.get(&p) {
                        if len + 1 > top.best.0 {
                            top.best = (len + 1, Some(p));
                        }
                        continue;
                    }
                    on_stack.insert(p);
                    stack.push(enter(p));
                }
            }
            let mut chain = vec![from];
            while chain.len() < EMBED_CAP
                && let Some(&(_, Some(next))) = depth.get(&chain[chain.len() - 1])
            {
                chain.push(next);
            }
            chain
        };
        let show = |path: &[DefId]| {
            path.iter()
                .map(|d| self.names.display_name(*d))
                .collect::<Vec<_>>()
                .join(" > ")
        };
        for (m, heads) in self.mods.iter().zip(self.heads) {
            for h in heads.iter().filter(|h| h.kind == HeadKind::Struct) {
                let embedded = parts(h.def);
                if embedded.is_empty() {
                    continue;
                }
                let nodes: Vec<NodeRef<'_>> = Src::child(h.node, SyntaxKind::Block)
                    .into_iter()
                    .flat_map(NodeRef::children)
                    .filter(|c| c.kind() == SyntaxKind::EmbeddedField)
                    .collect();
                // A cycle through `h`, reported by the first declared type
                // of its members, on the field that begins it.
                let own_comp = comp_of(h.def).filter(|c| comps.cyclic(*c as usize));
                let in_comp = |d: DefId| comp_of(d) == own_comp;
                let cycle = own_comp.and_then(|_| {
                    embedded.iter().enumerate().find_map(|(i, p)| {
                        let path = if *p == Some(h.def) {
                            Some(vec![h.def, h.def])
                        } else {
                            p.filter(|p| in_comp(*p))
                                .and_then(|p| reaches(p, h.def, &in_comp))
                                .map(|mut rest| {
                                    rest.insert(0, h.def);
                                    rest
                                })
                        };
                        path.map(|p| (i, p))
                    })
                });
                if let Some((i, path)) = cycle {
                    let first = path.iter().map(|d| rank(*d)).min().unwrap_or(usize::MAX);
                    if first == rank(h.def)
                        && let Some(node) = nodes.get(i)
                    {
                        let msg = format!(
                            "`{}` embeds itself: {}",
                            self.names.text(h.name),
                            show(&path)
                        );
                        diags.error(Code::EmbeddingCycle, m.src.span(*node), &msg);
                    }
                    continue;
                }
                // The longest chain below `h`; a type on a cycle cuts it.
                let too_deep = embedded.iter().enumerate().find_map(|(i, p)| {
                    let mut via = vec![h.def];
                    via.extend(deepest((*p)?));
                    (via.len() > MAX_EMBED_DEPTH + 1).then_some((i, via))
                });
                if let Some((i, chain)) = too_deep
                    && let Some(node) = nodes.get(i)
                {
                    let msg = format!(
                        "`{}` reaches an embedded part at depth {}, past the limit of {MAX_EMBED_DEPTH}: {}",
                        self.names.text(h.name),
                        chain.len() - 1,
                        show(&chain)
                    );
                    diags.error(Code::EmbeddingTooDeep, m.src.span(*node), &msg);
                }
            }
        }
    }
}
