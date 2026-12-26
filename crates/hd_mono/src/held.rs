//! What a value of a type holds: references, and values with a `Drop` of
//! their own. The ownership passes' facts read it, and a link's.
//!
//! A type's answer is made from those of the types it holds by value, each
//! once per memo ([`cached`]). What a value takes in memory is
//! `selfhost/src/emit/layout.hd`'s to say.

use hd_base::limits::VALUE_SIZE;
use hd_base::{NotImplemented, Stage};
use hd_types::{AdtId, InternPool, Prim, Ty, TyData};

use crate::ProgramEnv;
use crate::layout::{StdKind, strip_newtype};

/// What a concrete type is to this backend.
pub enum Kind {
    /// Its values are in locals: a scalar, a string, an enum, a struct or
    /// tuple, a trait value.
    Value,
    /// A reference to a place of type `T` (`&T` or `&mut T`, or `*T` or
    /// `*mut T` when `whole`): the place's address, or, when
    /// `T` is a trait value (`fat`), that trait value. A `whole` one is
    /// counted, so it refers to a whole object (`ref.box.object`): it is
    /// null or a payload start (§23.30).
    Ref { target: Ty, fat: bool, whole: bool },
}

/// Which kind `t` is.
pub fn kind(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> Kind {
    let t = strip_newtype(pool, env, t);
    match pool.get(t) {
        TyData::Ref { inner, counted, .. } => Kind::Ref {
            target: strip_newtype(pool, env, inner),
            fat: fat(pool, env, inner),
            whole: counted,
        },
        // data.enum.no-recursion/no-boxing: recursion uses explicit references.
        _ => Kind::Value,
    }
}

/// Whether a reference to `target` is fat: a reference to a trait value
/// is the value itself.
fn fat(pool: &InternPool, env: &dyn ProgramEnv, target: Ty) -> bool {
    matches!(
        pool.get(strip_newtype(pool, env, target)),
        TyData::TraitValue { .. }
    )
}

/// Whether `ty` needs ownership tracking: a counted leaf or a Drop hook.
/// This answers the ownership passes' `OwnCx::counted` query for a concrete type.
#[must_use]
pub fn counted_type(pool: &InternPool, env: &dyn ProgramEnv, ty: Ty) -> bool {
    holds_drop(pool, env, ty) || tracked(pool, env, ty)
}

/// A reference's concrete target type, including counted and trait references.
#[must_use]
pub fn reference_target_type(pool: &InternPool, env: &dyn ProgramEnv, ty: Ty) -> Option<Ty> {
    match kind(pool, env, ty) {
        Kind::Ref { target, .. } => Some(target),
        Kind::Value => None,
    }
}

/// A reference's ownership from one normalized layout query: None for a
/// non-reference, false for a local loan, true for a counted owner.
#[must_use]
pub fn reference_ownership(pool: &InternPool, env: &dyn ProgramEnv, ty: Ty) -> Option<bool> {
    match kind(pool, env, ty) {
        Kind::Ref { whole, .. } => Some(whole),
        Kind::Value => None,
    }
}

/// A tuple type's members in order: its elements, then its rest list
/// when it has one, laid out as one more member.
pub fn tuple_members(pool: &InternPool, t: Ty) -> Vec<Ty> {
    match pool.get(t) {
        TyData::Adt(AdtId::Product { .. }, args) => pool.list_items(args).to_vec(),
        _ => Vec::new(),
    }
}

/// Why `Simd[T, N]` or `Mask[T, N]` `t` has no layout: a lane count outside
/// 1, 2, 4, ..., 64, which an instance of generic code can make
/// (`types.simd.lane-count.instance`). `None` for any other type.
pub fn lane_count_error(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> Option<NotImplemented> {
    let (def, args) = pool.adt(t)?;
    env.vector(def)?;
    let count = *pool.list_items(args).get(1)?;
    let TyData::Const(hd_types::ConstValue::Int { bits, .. }) = pool.get(count) else {
        return None;
    };
    (!hd_base::limits::simd_lanes(bits)).then(|| {
        NotImplemented::limit(
            Stage::Emit,
            hd_base::Limit::LaneCount,
            hd_base::limits::simd_lane_count_message(&crate::shown_type(pool, env, t), bits),
        )
    })
}

/// The types whose values `t`'s hold by value: a tuple's members, an optional's inner type, a value enum's payload
/// fields, a struct's fields. Every other type holds none.
pub fn value_parts(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> Vec<Ty> {
    match pool.get(t) {
        TyData::Adt(AdtId::Product { .. }, _) => tuple_members(pool, t),
        TyData::Adt(def, args)
            if def.get().is_none_or(|d| env.std_kind(d) == StdKind::Other)
                && matches!(kind(pool, env, t), Kind::Value) =>
        {
            match crate::layout::enum_variants(pool, env, def, args) {
                Some(variants) => variants.into_iter().flatten().collect(),
                None => crate::layout::product_fields(pool, env, def, args),
            }
        }
        _ => Vec::new(),
    }
}

/// A type's answer from its parts' answers, which the second argument
/// reads ([`by_parts`]).
type PartFn<'a> = dyn Fn(Ty, &dyn Fn(Ty) -> bool) -> bool + 'a;

/// Answers for `t` and every type it holds by value ([`value_parts`]),
/// each stripped, parts first, with a stack of its own: a long chain of
/// types held by value takes no native stack depth. `one` answers for a
/// type from its parts' answers. No type holds itself by value
/// (`data.enum.no-recursion`), so each part is answered before it is read.
fn by_parts(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    t: Ty,
    done: &mut Map<bool>,
    one: &PartFn<'_>,
) -> bool {
    let mut stack = vec![(strip_newtype(pool, env, t), false)];
    while let Some((u, ready)) = stack.pop() {
        if done.contains_key(&u) {
            continue;
        }
        let parts: Vec<Ty> = value_parts(pool, env, u)
            .into_iter()
            .map(|p| strip_newtype(pool, env, p))
            .filter(|p| !done.contains_key(p))
            .collect();
        if !ready && !parts.is_empty() {
            stack.push((u, true));
            stack.extend(parts.into_iter().map(|p| (p, false)));
            continue;
        }
        let answer = one(u, &|p| {
            done.get(&strip_newtype(pool, env, p)).is_some_and(|&a| a)
        });
        done.insert(u, answer);
    }
    done.get(&strip_newtype(pool, env, t)).is_some_and(|&a| a)
}

/// The answers one link has computed, by stripped type ([`cached`]): what a
/// type holds is fixed for the whole link.
type Map<T> = hd_base::HashMap<Ty, T>;
type VariantTypes = std::rc::Rc<Vec<Vec<Ty>>>;

thread_local! {
    /// The scope in place on this thread, if any.
    static SCOPE: std::cell::RefCell<Option<Scope>> = const { std::cell::RefCell::new(None) };
}

/// A cache scope's state on its thread: the memo maps.
#[derive(Default)]
struct Scope {
    tracks: Map<bool>,
    drops: Map<bool>,
    variants: Map<Option<VariantTypes>>,
}

/// How many answers the cache in place on this thread holds; `None` with
/// none in place. A cache only grows, so an unchanged count is an unchanged
/// cache: for a test that a query leaves a link's answers alone.
#[doc(hidden)]
#[must_use]
pub fn cached_answers() -> Option<usize> {
    SCOPE.with(|s| {
        s.borrow()
            .as_ref()
            .map(|s| s.tracks.len() + s.drops.len() + s.variants.len())
    })
}

/// Whether a scope is in place on this thread.
fn linked() -> bool {
    SCOPE.with(|s| s.borrow().is_some())
}

/// `t`'s answer in the scope's map `field`, if one is in place and has it.
fn lookup<T: Clone>(field: fn(&mut Scope) -> &mut Map<T>, t: Ty) -> Option<T> {
    SCOPE.with(|s| {
        s.borrow_mut()
            .as_mut()
            .and_then(|s| field(s).get(&t).cloned())
    })
}

/// Records `t`'s answer in the scope's map `field`, if one is in place.
fn remember<T>(field: fn(&mut Scope) -> &mut Map<T>, t: Ty, value: T) {
    SCOPE.with(|s| {
        if let Some(s) = s.borrow_mut().as_mut() {
            field(s).insert(t, value);
        }
    });
}

/// `run` over the scope's map `field` when a scope is in place, else over a
/// map of this call's own. The map is out of the scope while `run` runs, so
/// a nested query sees it empty and `run` puts back what it learned.
fn with_map<T, R>(field: fn(&mut Scope) -> &mut Map<T>, run: impl FnOnce(&mut Map<T>) -> R) -> R {
    let held = SCOPE.with(|s| s.borrow_mut().as_mut().map(|s| std::mem::take(field(s))));
    let linked = held.is_some();
    let mut done = held.unwrap_or_default();
    let got = run(&mut done);
    if linked {
        SCOPE.with(|s| {
            if let Some(s) = s.borrow_mut().as_mut() {
                *field(s) = done;
            }
        });
    }
    got
}

/// Runs `link` with the cache in place: within it, [`tracked`] and
/// [`holds_drop`] answer for each type once, so a long chain of types held by
/// value costs its length, not its square, at every use.
pub fn cached<R>(link: impl FnOnce() -> R) -> R {
    let _restore = Restore::set_aside();
    SCOPE.set(Some(Scope::default()));
    link()
}

/// The scope that was in place and the run it is of, put back when the
/// scope that replaced it ends, panic or not.
struct Restore(Option<Scope>, Option<u64>);
impl Restore {
    fn set_aside() -> Self {
        Self(SCOPE.take(), ACTIVE_RUN.take())
    }
}
impl Drop for Restore {
    fn drop(&mut self) {
        SCOPE.set(self.0.take());
        ACTIVE_RUN.set(self.1);
    }
}

thread_local! {
    /// The scope [`cached_for_run`] keeps on this thread between the
    /// bodies of one run, with the run's key.
    static RUN_SCOPE: std::cell::RefCell<Option<(u64, Scope)>> = const { std::cell::RefCell::new(None) };
    /// The run whose cache [`cached_for_run`] put in place on this thread;
    /// `None` for a link's own scope ([`cached`]) or none.
    static ACTIVE_RUN: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Runs `body` with the cache in place: a link's, when `body` runs
/// inside one, else the cache of run `run` on this thread, which every
/// body of that run on this thread shares (`Collect`). What a type holds is
/// fixed for a run, as for a link: the run's types live in one pool, and
/// what the program says of them does not change during it. The key is
/// unique per run, so a body of another run never reads this one's
/// answers: a thread keeps one run's cache, which the next run's first
/// body replaces. A panic in `body` drops the cache.
pub fn cached_for_run<R>(run: u64, body: impl FnOnce() -> R) -> R {
    struct Keep {
        run: u64,
        outer: Option<Scope>,
        outer_run: Option<u64>,
    }
    impl Drop for Keep {
        fn drop(&mut self) {
            let ours = SCOPE.take();
            SCOPE.set(self.outer.take());
            ACTIVE_RUN.set(self.outer_run);
            if !std::thread::panicking()
                && let Some(ours) = ours
            {
                RUN_SCOPE.set(Some((self.run, ours)));
            }
        }
    }
    if linked() {
        return body();
    }
    let ours = match RUN_SCOPE.take() {
        Some((key, scope)) if key == run => scope,
        _ => Scope::default(),
    };
    let _keep = Keep {
        run,
        outer: SCOPE.take(),
        outer_run: ACTIVE_RUN.replace(Some(run)),
    };
    SCOPE.set(Some(ours));
    body()
}

/// [`cached_for_run`], but with the link's cache in place, if any, set
/// aside until `body` returns: for an answer a run memoizes for every
/// caller, which must not read what one link answered. A closure's own
/// type is its signature's function value in ownership work and its tuple
/// in a link (`crate::layout::LayoutEnv::closure_repr`), so a type that
/// holds one holds other parts in each, and a run's answer computed over a
/// link's would differ with which caller asked first (#2641).
/// Cost: O(1) when run `run`'s cache is already in place, else a swap of
/// the thread's memo maps; the run's cache lasts until the thread next
/// starts another run's or link's.
pub fn cached_apart_for_run<R>(run: u64, body: impl FnOnce() -> R) -> R {
    if ACTIVE_RUN.get() == Some(run) {
        return body();
    }
    let _restore = Restore::set_aside();
    cached_for_run(run, body)
}

/// Whether the ownership passes track a value of `t`: it holds a counted
/// or local reference, or a `Drop` hook. Memoized per link.
#[must_use]
pub fn tracked(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> bool {
    with_map(
        |s| &mut s.tracks,
        |done| by_parts(pool, env, t, done, &|u, part| holds_one(pool, env, u, part)),
    )
}

/// Whether `t` holds a reference or a `Drop` hook, from its parts'
/// answers, which `part` reads.
fn holds_one(pool: &InternPool, env: &dyn ProgramEnv, t: Ty, part: &dyn Fn(Ty) -> bool) -> bool {
    let t = strip_newtype(pool, env, t);
    match pool.get(t) {
        TyData::Prim(Prim::String)
        | TyData::Fn { .. }
        | TyData::Closure { .. }
        | TyData::TraitValue { .. }
        | TyData::Context(_)
        | TyData::Ref { .. } => true,
        TyData::Adt(AdtId::Product { .. }, _) => tuple_members(pool, t).into_iter().any(part),
        TyData::Adt(AdtId::Declared(def), _) if env.std_kind(def) != StdKind::Other => true,
        TyData::Adt(def, args) => {
            let any = match crate::layout::enum_variants(pool, env, def, args) {
                Some(_) => {
                    variants(pool, env, t).is_some_and(|vs| vs.iter().flatten().any(|&f| part(f)))
                }
                None => value_parts(pool, env, t).into_iter().any(part),
            };
            // module.rt.drop.not-copy requires a declaration; payload hooks are in `any`.
            any || def.get().is_some_and(|d| env.has_drop(d))
        }
        TyData::Canon(_) if crate::is_class_ref(pool, t) => true,
        _ => false,
    }
}

/// The `type-too-large` stop for the values of `what`
/// (`types.limit.value-size.error`); rustc's `LayoutError::SizeOverflow`
/// message.
#[must_use]
pub fn too_large(what: &str) -> NotImplemented {
    NotImplemented::limit(
        Stage::Emit,
        hd_base::Limit::ValueSize,
        format!(
            "values of `{what}` are too big for the target: one value may take at most {VALUE_SIZE} bytes"
        ),
    )
}

/// Whether a value of `t` holds, by value, a value whose type implements
/// `std.rt.Drop`: releasing it runs that implementation, so the value is
/// never bound twice (a `List`). A newtype layer counts as well as its
/// base: `type Flag(usize)` with a `Drop` of its own holds one.
pub fn holds_drop(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> bool {
    with_map(|s| &mut s.drops, |done| drops_by_parts(pool, env, t, done))
}

/// [`holds_drop`] over `memo`, a map the caller keeps across links and
/// bodies: each type is answered once per map, so asking it of the
/// growing types of many bodies costs each new type once (#1912).
pub fn holds_drop_in(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    t: Ty,
    memo: &mut hd_base::HashMap<Ty, bool>,
) -> bool {
    drops_by_parts(pool, env, t, memo)
}

/// [`holds_drop`] of `t` and of every type it holds by value
/// ([`value_parts`]), parts first, with a stack of its own, into `done`.
/// Unlike [`tracked`]'s memo, `done` is keyed by the type itself, not the
/// stripped one: a newtype is a node whose one part is its base, so a
/// layer's own `Drop` counts. A part met again while it is open (a cyclic
/// newtype, which has no values) adds nothing to the edge that meets it.
/// Each type is answered once per memo: O(types + parts).
fn drops_by_parts(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    t: Ty,
    done: &mut hd_base::HashMap<Ty, bool>,
) -> bool {
    let mut open = hd_base::HashSet::default();
    let mut stack = vec![(t, false)];
    while let Some((u, ready)) = stack.pop() {
        if done.contains_key(&u) {
            continue;
        }
        let parts = value_parts(pool, env, u);
        if !ready {
            // A `(u, false)` entry pushed before `u` opened lies below
            // `(u, true)`, so it pops once `u` is done.
            open.insert(u);
            let pending: Vec<Ty> = parts
                .iter()
                .copied()
                .filter(|p| !done.contains_key(p) && !open.contains(p))
                .collect();
            if !pending.is_empty() {
                stack.push((u, true));
                stack.extend(pending.into_iter().map(|p| (p, false)));
                continue;
            }
        }
        // ruled out: anonymous sums have no declaration-level Drop hook.
        let own = matches!(pool.get(u), TyData::Adt(AdtId::Declared(def), _) if env.has_drop(def));
        let got = own || parts.iter().any(|p| done.get(p).copied().unwrap_or(false));
        open.remove(&u);
        done.insert(u, got);
    }
    done.get(&t).copied().unwrap_or(false)
}

/// Visits the newtype layers of `t` outermost first, `t` itself when it
/// is one, and stops at the base [`strip_newtype`] returns, which it does not
/// visit. Each step is `strip_newtype`'s, so the walk ends where it does,
/// a cyclic newtype's bound included: O(layers) per call.
pub fn newtype_layers(pool: &InternPool, env: &dyn ProgramEnv, t: Ty, visit: &mut dyn FnMut(Ty)) {
    let base = strip_newtype(pool, env, t);
    let mut layer = t;
    // A layer short of `strip_newtype`'s base is a newtype `Adt`, since
    // `strip_newtype` took a step from it, so the guard's last two
    // conditions hold whenever the first does.
    while layer != base
        && let Some((def, args)) = pool.adt(layer)
        && let Some(inner) = env.newtype_base(def)
    {
        visit(layer);
        let substitutions = pool.list_items(args);
        layer = pool.subst_owner(inner, def, substitutions);
    }
}

/// The variants' payload types of an enum or optional type, `None` for
/// any other type. Within a link, materialize each stripped type once and
/// share its payload storage; cache non-enums too. Each warm query is O(1).
pub fn variants(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> Option<VariantTypes> {
    let t = strip_newtype(pool, env, t);
    cached_variants(t, || match pool.get(t) {
        TyData::Adt(def, args) => crate::layout::enum_variants(pool, env, def, args),
        _ => None,
    })
}

fn cached_variants(t: Ty, build: impl FnOnce() -> Option<Vec<Vec<Ty>>>) -> Option<VariantTypes> {
    if let Some(got) = lookup(|s| &mut s.variants, t) {
        return got;
    }
    let got = build().map(std::rc::Rc::new);
    remember(|s| &mut s.variants, t, got.clone());
    got
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::*;

    fn caches_are_absent() -> bool {
        !linked()
    }

    #[test]
    fn variant_queries_share_payloads_and_cache_negative_results() {
        cached(|| {
            let builds = std::cell::Cell::new(0);
            let query = |ty, value| {
                cached_variants(ty, || {
                    builds.set(builds.get() + 1);
                    value
                })
            };
            let first = query(Ty::STRING, Some(vec![vec![Ty::VOID]]));
            let second = query(Ty::STRING, Some(vec![vec![Ty::STRING]]));
            assert!(matches!((&first, &second), (Some(a), Some(b)) if std::rc::Rc::ptr_eq(a, b)));
            assert!(query(Ty::VOID, None).is_none());
            assert!(query(Ty::VOID, Some(vec![])).is_none());
            assert_eq!(builds.get(), 2);
            assert_eq!(first.as_deref(), Some(&vec![vec![Ty::VOID]]));
        });
    }

    // #2030: outside a link, the bodies of one run on a thread share one
    // cache; another run's key starts a fresh one, and a panic drops it.
    #[test]
    fn a_run_cache_is_shared_by_its_bodies_and_by_no_other_run() {
        let builds = std::cell::Cell::new(0);
        let query = |run| {
            cached_for_run(run, || {
                cached_variants(Ty::STRING, || {
                    builds.set(builds.get() + 1);
                    Some(vec![vec![Ty::VOID]])
                })
            })
        };
        let first = query(1);
        let second = query(1);
        assert!(matches!((&first, &second), (Some(a), Some(b)) if std::rc::Rc::ptr_eq(a, b)));
        assert_eq!(builds.get(), 1, "one build for the run's two bodies");
        assert!(!linked(), "no cache in place between bodies");
        query(2);
        assert_eq!(builds.get(), 2, "another run builds its own");
        query(1);
        assert_eq!(
            builds.get(),
            3,
            "the thread kept run 2's cache, not run 1's"
        );
        let panicked = catch_unwind(AssertUnwindSafe(|| {
            cached_for_run(1, || panic!("caught compiler panic"));
        }));
        assert!(panicked.is_err());
        assert!(!linked(), "the panic leaves no cache in place");
        query(1);
        assert_eq!(builds.get(), 4, "a panic drops the run's cache");
    }

    #[test]
    fn nested_variant_cache_restores_outer_state_on_return_and_unwind() {
        cached(|| {
            let outer = cached_variants(Ty::STRING, || Some(vec![vec![Ty::VOID]]));
            for unwind in [false, true] {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    cached(|| {
                        let inner = cached_variants(Ty::STRING, || Some(vec![vec![Ty::STRING]]));
                        assert_eq!(inner.as_deref(), Some(&vec![vec![Ty::STRING]]));
                        let shared =
                            cached_for_run(u64::MAX, || cached_variants(Ty::STRING, || None));
                        assert!(
                            matches!((&inner, &shared), (Some(a), Some(b)) if std::rc::Rc::ptr_eq(a, b))
                        );
                        if unwind {
                            std::panic::resume_unwind(Box::new("nested variant cache test"));
                        }
                    });
                }));
                assert_eq!(result.is_err(), unwind);
                let restored = cached_variants(Ty::STRING, || None);
                assert!(
                    matches!((&outer, &restored), (Some(a), Some(b)) if std::rc::Rc::ptr_eq(a, b))
                );
            }
        });
        let later = cached(|| cached_variants(Ty::STRING, || Some(vec![vec![Ty::STRING]])));
        assert_eq!(later.as_deref(), Some(&vec![vec![Ty::STRING]]));
        assert!(caches_are_absent());
    }

    // #2641: a run's answer made inside a link reads the run's cache, not
    // the link's, and leaves the link's as it was.
    #[test]
    fn a_run_cache_apart_sets_the_link_cache_aside() {
        let link = vec![vec![Ty::VOID]];
        let run = vec![vec![Ty::STRING]];
        let builds = std::cell::Cell::new(0);
        let in_run = || {
            cached_apart_for_run(7, || {
                cached_variants(Ty::STRING, || {
                    builds.set(builds.get() + 1);
                    Some(run.clone())
                })
            })
        };
        let from_run = in_run();
        cached(|| {
            let linked = cached_variants(Ty::STRING, || Some(link.clone()));
            assert_eq!(linked.as_deref(), Some(&link));
            let again = in_run();
            assert_eq!(
                again.as_deref(),
                Some(&run),
                "the run's cache, not the link's"
            );
            assert_eq!(builds.get(), 1, "kept since the run's first body");
            let nested = cached_apart_for_run(7, || cached_for_run(7, in_run).zip(in_run()));
            assert!(nested.is_some_and(|(a, b)| std::rc::Rc::ptr_eq(&a, &b)));
            let restored = cached_variants(Ty::STRING, || None);
            assert_eq!(restored.as_deref(), Some(&link), "the link's again");
        });
        assert_eq!(from_run.as_deref(), Some(&run));
        assert_eq!(builds.get(), 1, "one build for the run");
        assert!(caches_are_absent());
    }

    #[test]
    fn a_panicking_cache_scope_restores_absent_caches() {
        assert!(caches_are_absent());
        let result = catch_unwind(AssertUnwindSafe(|| {
            cached(|| panic!("cache scope test"));
        }));
        assert!(result.is_err());
        assert!(caches_are_absent());
    }

    #[test]
    fn a_panicking_nested_cache_scope_restores_both_outer_caches() {
        cached(|| {
            remember(|s| &mut s.drops, Ty::VOID, false);
            remember(|s| &mut s.tracks, Ty::VOID, true);

            let result = catch_unwind(AssertUnwindSafe(|| {
                cached(|| {
                    assert!(lookup(|s| &mut s.drops, Ty::VOID).is_none());
                    assert!(lookup(|s| &mut s.tracks, Ty::VOID).is_none());
                    panic!("nested cache scope test");
                });
            }));
            assert!(result.is_err());

            assert_eq!(lookup(|s| &mut s.drops, Ty::VOID), Some(false));
            assert_eq!(lookup(|s| &mut s.tracks, Ty::VOID), Some(true));
        });
        assert!(caches_are_absent());
    }
}
