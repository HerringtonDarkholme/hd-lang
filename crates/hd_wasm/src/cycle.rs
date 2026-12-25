//! Which objects take part in cycle collection
//! (`crates/hd_wasm/DESIGN.md` §23.28,
//! git history at 7ccbb4ea8, `docs/future-work/REFCOUNT_RUNTIME.md` §7.1), decided per concrete type
//! when the object's allocation is emitted. An object that takes part has
//! [`crate::module::CYCLIC`] set in its descriptor word; any other is
//! released with a plain decrement and never becomes a candidate.
//!
//! An object can be on a cycle only if what it holds can reach, through
//! counted references, a value that can hold the object again. A walk
//! from the object's contents over the types they hold decides it:
//!
//! - A reference to a type whose existing objects may be written ends
//!   the walk as capable: a write can add a back edge. Otherwise the
//!   walk follows the referent's contents. Without the link's closed-world
//!   mutation facts, every reference edge is conservatively capable.
//! - So does an open value: a function value (a closure may capture
//!   anything), a trait value, a context, a suspension, an erased body's
//!   open type, and any type this walk does not know.
//! - Value edges do not close a cycle. A freshly constructed value holds
//!   older values only. A write to a shared collection or value first
//!   copies its shared buffer/cell, so that write cannot add a back edge
//!   to the old object. Recursive value-only paths therefore stop at
//!   already visited types without marking them capable.
//! - Scalars and strings hold nothing; tuples, unions, structs, enums
//!   (`Option` as any other), lists and maps are walked through their
//!   parts.
//!
//! A closure literal is decided from its actual captures: a shared cell
//! keeps its environment capable even when the cell's value type is a
//! scalar. A copied/moved capture is walked as a value. An ordinary `fn`
//! field remains open and capable: no callee/capture summary is inferred.

use crate::cycle_graph::{Facts, Graph, Growth, Ranks, Shape};
use std::sync::Arc;

use hd_base::{DefId, HashSet};
use hd_mono::ProgramEnv;
use hd_mono::layout::StdKind;
use hd_types::AdtId;
use hd_types::{InternPool, Ty, TyData};

use crate::layout::{Kind, kind, strip_newtype, value_parts};

thread_local! {
    /// The link's closed-world set of types whose existing objects may be
    /// written. `None` keeps every reference edge conservatively capable.
    static MUTATION_TARGETS: std::cell::RefCell<Option<Arc<HashSet<Ty>>>> =
        const { std::cell::RefCell::new(None) };
}

thread_local! {
    static ANALYSIS: std::cell::RefCell<Option<Analysis>> = const { std::cell::RefCell::new(None) };
}

#[derive(Default)]
struct Analysis {
    graph: Graph,
    unfolding: Unfolding,
}

/// What ends a walk over types that would not end: facts of a type and its
/// declaration alone, never of the types walked before it.
#[derive(Default)]
struct Unfolding {
    growth: Growth,
    ranks: Ranks,
}

impl Unfolding {
    /// Whether the types reached from `t`, or from a newtype layer of it,
    /// may have no end: its declaration grows, or it holds a projection,
    /// whose implementation can grow it, and is past [`UNFOLDS`] in height.
    fn endless(&mut self, pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> bool {
        let members = |def| declared_members(env, def);
        let mut endless = false;
        let mut layer = |t| {
            if let TyData::Adt(AdtId::Declared(def), _) = pool.get(t) {
                endless |= self.growth.grows(pool, def, &members)
                    || self.growth.projects(pool, def, &members)
                        && self.ranks.get(pool, t) > UNFOLDS;
            }
        };
        crate::layout::newtype_layers(pool, env, t, &mut layer);
        layer(strip_newtype(pool, env, t));
        endless
    }
}

/// The types a value of declaration `def` holds in place or refers to,
/// over its own parameters: none for a buffer or a suspension, which
/// [`holds`] reads from the type's arguments.
fn declared_members(env: &dyn ProgramEnv, def: DefId) -> Vec<Ty> {
    if env.raw_buffer(def) || env.std_kind(def) != StdKind::Other {
        return Vec::new();
    }
    if let Some(base) = env.newtype_base(def) {
        return vec![base];
    }
    match env.enum_declared(def) {
        Some(variants) => variants.into_iter().flatten().collect(),
        None => env.data_fields(def).unwrap_or_default(),
    }
}

fn facts(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> Facts {
    let t = strip_newtype(pool, env, t);
    let classify = |ty, unfolding: &mut Unfolding| {
        let (parts, value_open, object_open) = match holds(pool, env, ty) {
            Holds::Parts(parts) => (parts, false, false),
            Holds::Ref(target) => (vec![target], writable(pool, env, target), false),
            Holds::Open => (vec![], true, true),
        };
        Shape {
            endless: unfolding.endless(pool, env, ty)
                || parts.iter().any(|&t| unfolding.endless(pool, env, t)),
            parts: parts
                .into_iter()
                .map(|t| strip_newtype(pool, env, t))
                .collect(),
            value_open,
            object_open,
        }
    };
    ANALYSIS.with(|analysis| {
        let mut analysis = analysis.borrow_mut();
        if let Some(Analysis { graph, unfolding }) = analysis.as_mut() {
            graph.get(t, |ty| classify(ty, unfolding))
        } else {
            let mut unfolding = Unfolding::default();
            Graph::default().get(t, |ty| classify(ty, &mut unfolding))
        }
    })
}

/// Sets the closed-world mutation fact until the returned guard drops.
pub(crate) fn mutation_targets(targets: Option<Arc<HashSet<Ty>>>) -> impl Drop {
    struct Reset(Option<Arc<HashSet<Ty>>>, Option<Analysis>);
    impl Drop for Reset {
        fn drop(&mut self) {
            MUTATION_TARGETS.set(self.0.take());
            ANALYSIS.set(self.1.take());
        }
    }
    Reset(
        MUTATION_TARGETS.replace(targets),
        ANALYSIS.replace(Some(Analysis::default())),
    )
}

fn writable(pool: &InternPool, env: &dyn ProgramEnv, target: Ty) -> bool {
    let target = strip_newtype(pool, env, target);
    MUTATION_TARGETS.with(|targets| {
        targets
            .borrow()
            .as_ref()
            .is_none_or(|targets| targets.contains(&target))
    })
}

/// Whether a counted object of type `t` can participate in a reference cycle.
pub fn object(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> bool {
    facts(pool, env, t).object
}

/// Whether release may reach the same glue again. This is independent of
/// cycle collection. Open values add no known edge; a growing family stays
/// conservative, never proving that a recursion-safe release path is
/// unnecessary.
pub fn recursive_object(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> bool {
    facts(pool, env, t).recursive
}

/// Whether an object holding values of `parts` takes part, when only
/// values of an open type can hold it: a closure's environment, a local's
/// cell, a trait value's or an open value's box, an iterator's
/// environment.
pub fn holding(pool: &InternPool, env: &dyn ProgramEnv, parts: &[Ty]) -> bool {
    parts.iter().any(|&t| facts(pool, env, t).value)
}

/// What a value of a stripped type holds, one rule for every type form:
/// a tuple its members, a union its members, an enum or struct its
/// payload fields (`Option` among them, as an ordinary enum), a list or
/// map its items; recursive links are explicit references.
enum Holds {
    /// Values of these types, in place or in an object it owns.
    Parts(Vec<Ty>),
    /// A reference to a place of this type.
    Ref(Ty),
    /// Anything: a function, trait or context value, a suspension, an
    /// erased body's open type, any type this walk does not know.
    Open,
}

fn holds(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> Holds {
    match pool.get(t) {
        TyData::Prim(_) | TyData::Never => Holds::Parts(Vec::new()),
        TyData::Adt(AdtId::Sum | AdtId::Product { .. }, args) => {
            Holds::Parts(pool.list_items(args).to_vec())
        }
        TyData::Ref { inner, .. } => Holds::Ref(inner),
        TyData::Adt(AdtId::Declared(def), args) => match env.std_kind(def) {
            StdKind::Suspend => Holds::Open,
            StdKind::Other if env.raw_buffer(def) => Holds::Parts(pool.list_items(args).to_vec()),
            StdKind::Other => match kind(pool, env, t) {
                Kind::Ref { target, .. } => Holds::Ref(target),
                Kind::Value => Holds::Parts(value_parts(pool, env, t)),
            },
        },
        _ => Holds::Open,
    }
}

/// The height past which a type that holds a projection is not entered:
/// finitely many types are lower, so a walk that only an implementation's
/// associated type keeps growing ends too.
const UNFOLDS: u32 = 4;
