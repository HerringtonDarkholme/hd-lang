//! Resolves opaque results from body facts, outside head-only checking.

use hd_base::{DefId, HashMap, HashSet, NodeIdx};
use hd_tir::ir::{Body, Tag};
use hd_types::{InternPool, ParamRef, RowId, Ty, TyData, TyList};

/// The declared argument templates and the concrete result of one body.
pub type HiddenResult = (TyList, Ty);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Recursive(Vec<(DefId, u32)>),
    Missing(DefId),
    TooComplex(DefId),
}

/// Reveal body results recursively. A cycle names the declaration whose
/// hidden type would contain itself, rather than overflowing the compiler.
pub fn reveal(
    pool: &InternPool,
    ty: Ty,
    hidden: &dyn Fn(DefId, u32) -> Option<HiddenResult>,
) -> Result<Ty, Error> {
    reveal_with(pool, ty, &|owner, site, _| hidden(owner, site), &|_, _| 0)
}

/// Reveal using an occurrence's instantiated arguments for trait selection.
pub fn reveal_with(
    pool: &InternPool,
    ty: Ty,
    hidden: &dyn Fn(DefId, u32, TyList) -> Option<HiddenResult>,
    selection_prefix: &dyn Fn(DefId, u32) -> usize,
) -> Result<Ty, Error> {
    Reveal {
        pool,
        hidden,
        selection_prefix,
        stack: vec![],
        memo: HashMap::default(),
        depth: 0,
    }
    .ty(ty)
}

/// A result descriptor and the corresponding raw sub-body result.
#[derive(Clone, Copy)]
pub struct Fact {
    pub site: u32,
    pub opaque: Ty,
    pub hidden: Ty,
    pub syn: NodeIdx,
}

/// Read result facts from the existing body columns; no TIR metadata is added.
#[must_use]
pub fn facts(pool: &InternPool, body: &Body, declared: Option<Ty>) -> Vec<Fact> {
    let mut out = Vec::new();
    if let Some(declared) = declared
        && pool.has_opaque(declared)
        && let Some(&root) = body.sub_root.first()
    {
        result_facts(
            pool,
            declared,
            body.ty[root as usize],
            body.syn[root as usize],
            &mut out,
        );
    }
    for (i, tag) in body.tags.iter().enumerate() {
        if *tag != Tag::Closure || body.is_instantiation(i) {
            continue;
        }
        // A closure's own type declares its signature's result.
        let TyData::Fn {
            result: declared, ..
        } = pool.get(pool.fn_view(body.ty[i]))
        else {
            continue;
        };
        if !pool.has_opaque(declared) {
            continue;
        }
        // close_sub records the root at the Closure's sub-body index.
        if let Some(&root) = body.sub_root.get(body.data[i][0] as usize) {
            result_facts(
                pool,
                declared,
                body.ty[root as usize],
                body.syn[root as usize],
                &mut out,
            );
        }
    }
    out
}

/// Match a selected implementation's result against a declared occurrence.
#[must_use]
pub fn result_at(pool: &InternPool, declared: Ty, result: Ty, site: u32) -> Option<Ty> {
    let mut out = Vec::new();
    result_facts(pool, declared, result, NodeIdx::NONE, &mut out);
    out.into_iter().find(|f| f.site == site).map(|f| f.hidden)
}

fn result_facts(pool: &InternPool, declared: Ty, hidden: Ty, syn: NodeIdx, out: &mut Vec<Fact>) {
    result_facts_walk(pool, declared, hidden, syn, out);
}

// Each declared subtree contributes its facts once. The checked body proves
// fn.opaque.occurrence-same-type: repeated occurrences have the same hidden
// concrete type. Memoize the declared graph, not its product with hidden
// contexts, so shared subtrees cannot multiply traversal work.
// Return popped steps so the width/depth test measures work rather than time.
fn result_facts_walk(
    pool: &InternPool,
    declared: Ty,
    hidden: Ty,
    syn: NodeIdx,
    out: &mut Vec<Fact>,
) -> usize {
    let mut work = vec![(declared, hidden)];
    let mut seen = HashSet::default();
    let mut popped = 0;
    let list = |declared, hidden, work: &mut Vec<(Ty, Ty)>| {
        work.extend(
            pool.list_items(declared)
                .iter()
                .zip(pool.list_items(hidden))
                .rev()
                .map(|(&a, &b)| (a, b)),
        );
    };
    while let Some((declared, hidden)) = work.pop() {
        popped += 1;
        if !pool.has_opaque(declared) || !seen.insert(declared) {
            continue;
        }
        if let TyData::Opaque { site, .. } = pool.get(declared) {
            out.push(Fact {
                site,
                opaque: declared,
                hidden,
                syn,
            });
            continue;
        }
        match (pool.get(declared), pool.get(hidden)) {
            (TyData::Adt(a, declared), TyData::Adt(b, hidden)) if a == b => {
                list(declared, hidden, &mut work);
            }

            (
                TyData::Ref {
                    inner: declared, ..
                },
                TyData::Ref { inner: hidden, .. },
            ) => work.push((declared, hidden)),
            (
                TyData::Fn {
                    params: declared_params,
                    result: declared_result,
                    ..
                },
                TyData::Fn {
                    params: hidden_params,
                    result: hidden_result,
                    ..
                },
            ) => {
                work.push((declared_result, hidden_result));
                list(declared_params, hidden_params, &mut work);
            }
            (
                TyData::TraitValue {
                    def: a,
                    args: declared,
                    bindings: a_bindings,
                },
                TyData::TraitValue {
                    def: b,
                    args: hidden,
                    bindings: b_bindings,
                },
            ) if a == b => {
                for ((a, declared), (b, hidden)) in a_bindings.into_iter().zip(b_bindings).rev() {
                    if a == b {
                        work.push((declared, hidden));
                    }
                }
                list(declared, hidden, &mut work);
            }
            _ => {}
        }
    }
    popped
}

/// Only an opaque equation enters the active stack. Keep its diagnostic
/// identity at entry, rather than decoding and filtering its key on error.
struct ActiveOpaque {
    key: Ty,
    owner: DefId,
    site: u32,
}

struct Reveal<'a> {
    pool: &'a InternPool,
    hidden: &'a dyn Fn(DefId, u32, TyList) -> Option<HiddenResult>,
    selection_prefix: &'a dyn Fn(DefId, u32) -> usize,
    stack: Vec<ActiveOpaque>,
    memo: HashMap<Ty, Ty>,
    depth: u32,
}

impl Reveal<'_> {
    fn list(&mut self, args: TyList) -> Result<TyList, Error> {
        let args = self
            .pool
            .list_items(args)
            .iter()
            .map(|&t| self.ty(t))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(self.pool.list(&args))
    }

    fn row(&mut self, row: RowId) -> Result<RowId, Error> {
        let mut row = self.pool.row_data(row);
        row.keys = row
            .keys
            .into_iter()
            .map(|t| self.ty(t))
            .collect::<Result<_, _>>()?;
        Ok(self.pool.row(&row))
    }

    fn ty(&mut self, ty: Ty) -> Result<Ty, Error> {
        if !self.pool.has_opaque(ty) {
            return Ok(ty);
        }
        if let Some(&done) = self.memo.get(&ty) {
            return Ok(done);
        }
        if self.depth >= crate::layout::MAX_CHAIN {
            return Err(Error::TooComplex(
                self.stack.last().map_or(DefId::NONE, |frame| frame.owner),
            ));
        }
        self.depth += 1;
        let result = self.inner(ty);
        self.depth -= 1;
        if let Ok(done) = result {
            self.memo.insert(ty, done);
        }
        result
    }

    fn inner(&mut self, ty: Ty) -> Result<Ty, Error> {
        let pool = self.pool;
        let data = match pool.get(ty) {
            TyData::Opaque {
                owner, site, args, ..
            } => {
                if let Some(start) = self.stack.iter().position(|frame| frame.key == ty) {
                    let cycle = self.stack[start..]
                        .iter()
                        .map(|frame| (frame.owner, frame.site))
                        .collect();
                    return Err(Error::Recursive(cycle));
                }
                self.stack.push(ActiveOpaque {
                    key: ty,
                    owner,
                    site,
                });
                // Selecting a trait implementation needs its concrete Self and
                // trait arguments. Other arguments stay lazy: an unused method
                // parameter must not create a recursive hidden representation.
                let prefix = (self.selection_prefix)(owner, site);
                let args = pool.list(
                    &pool
                        .list_items(args)
                        .iter()
                        .enumerate()
                        .map(|(i, &t)| if i < prefix { self.ty(t) } else { Ok(t) })
                        .collect::<Result<Vec<_>, _>>()?,
                );
                let Some((formal, result)) = (self.hidden)(owner, site, args) else {
                    return Err(Error::Missing(owner));
                };
                let actual = pool.list_items(args);
                let formal = pool.list_items(formal);
                if formal.len() != actual.len() {
                    return Err(Error::Missing(owner));
                }
                // Keep arguments lazy: an unused argument does not make the
                // concrete result recursive merely by naming an opaque type.
                let result = pool.subst(result, &|p: ParamRef| {
                    formal.iter().zip(actual).find_map(|(&key, &value)| {
                        let matches = match pool.get(key) {
                            TyData::Param(k) => k == p,
                            TyData::Row(r) => {
                                let r = pool.row_data(r);
                                r.keys.is_empty()
                                    && r.params.len() == 1
                                    && r.params[0].owner == p.owner
                                    && r.params[0].index == p.index
                            }
                            _ => false,
                        };
                        matches.then_some(value)
                    })
                });
                let result = self.ty(result);
                self.stack.pop();
                return result;
            }
            TyData::Adt(def, args) => TyData::Adt(def, self.list(args)?),

            TyData::Ref {
                inner,
                mutable,
                counted,
            } => TyData::Ref {
                inner: self.ty(inner)?,
                mutable,
                counted,
            },
            TyData::Fn {
                params,
                result,
                row,
                suspends,
                inputs,
                deps,
            } => TyData::Fn {
                params: self.list(params)?,
                result: self.ty(result)?,
                row: self.row(row)?,
                suspends,
                inputs,
                deps,
            },
            TyData::TraitValue {
                def,
                args,
                bindings,
            } => TyData::TraitValue {
                def,
                args: self.list(args)?,
                bindings: bindings
                    .into_iter()
                    .map(|(d, t)| Ok((d, self.ty(t)?)))
                    .collect::<Result<_, Error>>()?,
            },
            TyData::Assoc {
                assoc,
                trait_,
                self_ty,
                args,
            } => TyData::Assoc {
                assoc,
                trait_,
                self_ty: self.ty(self_ty)?,
                args: self.list(args)?,
            },
            // A closure's own type holds its body's arguments, signature
            // and captures, any of which may name an opaque result.
            TyData::Closure {
                item,
                sub,
                args,
                sig,
                captures,
                writes,
            } => TyData::Closure {
                item,
                sub,
                args: self.list(args)?,
                sig: self.ty(sig)?,
                captures: self.list(captures)?,
                writes,
            },
            TyData::Row(r) => TyData::Row(self.row(r)?),
            TyData::Context(r) => TyData::Context(self.row(r)?),
            other => other,
        };
        Ok(pool.intern_ty(&data))
    }
}

#[cfg(test)]
mod tests {
    use super::{Error, reveal};
    use hd_base::DefId;
    use hd_types::{InternPool, ParamRef, Ty, TyData, TyList};

    #[test]
    fn union_facts_bound_shared_width_and_depth() {
        let pool = InternPool::new();
        let opaque = pool.intern_ty(&TyData::Opaque {
            owner: DefId::from_raw(41),
            site: 0,
            borrows: false,
            args: TyList::EMPTY,
            bound: Ty::BOOL,
        });
        let mut declared = opaque;
        let mut hidden = Ty::I32;
        for _ in 0..20 {
            declared = pool.intern_ty(&TyData::sum(pool.list(&vec![declared; 1000])));
            hidden = pool.intern_ty(&TyData::sum(pool.list(&vec![hidden; 1000])));
        }
        let mut facts = Vec::new();
        let steps =
            super::result_facts_walk(&pool, declared, hidden, hd_base::NodeIdx::NONE, &mut facts);
        assert_eq!(steps, 20_001);
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0].opaque, opaque);
        assert_eq!(facts[0].hidden, Ty::I32);
    }

    #[test]
    fn opaque_reveal_substitutes_parameters_and_detects_cycles() {
        let pool = InternPool::new();
        let f = DefId::from_raw(41);
        let g = DefId::from_raw(42);
        let t = pool.intern_ty(&TyData::Param(ParamRef { owner: f, index: 0 }));
        let make = |owner, args| {
            pool.intern_ty(&TyData::Opaque {
                owner,
                site: 0,
                borrows: false,
                args,
                bound: Ty::BOOL,
            })
        };
        let applied = make(f, pool.list(&[Ty::I32]));
        assert_eq!(
            reveal(&pool, applied, &|_, _| Some((pool.list(&[t]), t))),
            Ok(Ty::I32)
        );
        let nested = make(f, pool.list(&[applied]));
        assert_eq!(
            reveal(&pool, nested, &|_, _| Some((pool.list(&[t]), t))),
            Ok(Ty::I32)
        );
        let a = make(f, TyList::EMPTY);
        let b = make(g, TyList::EMPTY);
        assert_eq!(
            reveal(&pool, a, &|owner, _| Some((
                TyList::EMPTY,
                if owner == f { b } else { a }
            ))),
            Err(Error::Recursive(vec![(f, 0), (g, 0)]))
        );
        assert_eq!(reveal(&pool, a, &|_, _| None), Err(Error::Missing(f)));
        // Distinct opaque occurrences of one declaration retain their sites.
        let at_site = |site| {
            pool.intern_ty(&TyData::Opaque {
                owner: f,
                site,
                borrows: false,
                args: TyList::EMPTY,
                bound: Ty::BOOL,
            })
        };
        let first = at_site(3);
        let second = at_site(9);
        assert_eq!(
            reveal(&pool, first, &|_, site| Some((
                TyList::EMPTY,
                if site == 3 { second } else { first }
            ))),
            Err(Error::Recursive(vec![(f, 3), (f, 9)]))
        );
        // An argument unused by the hidden result is not recursively revealed.
        let unused = make(f, pool.list(&[a]));
        assert_eq!(
            reveal(&pool, unused, &|_, _| Some((pool.list(&[t]), Ty::I32))),
            Ok(Ty::I32)
        );
    }
    #[test]
    fn opaque_reveal_bounds_work_on_deep_acyclic_aliases() {
        let pool = InternPool::new();
        let make = |owner| {
            pool.intern_ty(&TyData::Opaque {
                owner: DefId::from_raw(owner),
                site: 0,
                borrows: false,
                args: TyList::EMPTY,
                bound: Ty::BOOL,
            })
        };
        let out = reveal(&pool, make(1), &|owner, _| {
            Some((
                TyList::EMPTY,
                if owner.raw() < 10_000 {
                    make(owner.raw() + 1)
                } else {
                    Ty::I32
                },
            ))
        });
        assert_eq!(
            out,
            Err(Error::TooComplex(DefId::from_raw(crate::layout::MAX_CHAIN)))
        );
    }

    #[test]
    fn opaque_reveal_shares_repeated_result_equations() {
        let pool = InternPool::new();
        let make = |owner| {
            pool.intern_ty(&TyData::Opaque {
                owner: DefId::from_raw(owner),
                site: 0,
                borrows: false,
                args: TyList::EMPTY,
                bound: Ty::BOOL,
            })
        };
        let reads = std::cell::Cell::new(0);
        let out = reveal(&pool, make(30), &|owner, _| {
            reads.set(reads.get() + 1);
            let result = if owner.raw() == 1 {
                Ty::I32
            } else {
                let child = make(owner.raw() - 1);
                pool.product(pool.list(&[child, child]), None)
            };
            Some((TyList::EMPTY, result))
        });
        assert!(out.is_ok());
        assert_eq!(reads.get(), 30);
    }
}
