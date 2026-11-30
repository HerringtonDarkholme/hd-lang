//! SIMD lowering off (docs/future-work/SIMD.md, stage 3): at decode, every
//! `std.simd` vector operation but a constant vector becomes the call of
//! its reference body, the declaration whose signature its operand and
//! result types match, at the type arguments that match reads off.
//! `simd_legalize` will keep the operations a target table names. Cost: one
//! item lookup per body without `std.simd`; else one tag scan, and per
//! vector operation a few signature matches, linear in the types' sizes.

use hd_base::{DefId, Hash128, StableHasher};
use hd_intern::PathKind;
use hd_tir::ir::{Body, Callee, Ref, Tag, VecOp};
use hd_types::{InternPool, Ty, TyData};

use crate::{ProgramItems, Run};

const SIMD: &str = "impl[T < Lane, N < const usize] Simd[T, N]";
const MASK: &str = "impl[T < Lane, N < const usize] Mask[T, N]";

/// Where the reference bodies are declared: the impls of `std.simd`, and
/// `""` for its free functions. Each is the method or function an
/// operation's key names (`simd_reduce_sum`, `reduce_sum`) whose signature
/// matches.
const OWNERS: [&str; 7] = [
    SIMD,
    MASK,
    "impl[N < const usize] Simd[u8, N]",
    "impl Simd[u8, 16]",
    "impl Simd[u16, 8]",
    "impl Simd[i16, 8]",
    "",
];

impl Run<'_> {
    pub(super) fn simd_reference_calls(
        &self,
        body: &mut Body,
        hash: Hash128,
        items: Option<&ProgramItems>,
    ) -> Hash128 {
        let names = self.names();
        let Some(items) = items.filter(|items| items.get(names.known.simd).is_some()) else {
            return hash;
        };
        let mut digest = StableHasher::new("simd-reference-calls-v1");
        digest.hash(hash);
        let from_fn = self.reference_def(SIMD, "from_fn");
        let mut changed = false;
        for i in 0..body.len() {
            if body.tags[i] == Tag::Call && from_fn_lanes(self, body, i, from_fn) {
                digest.hash(names.path_hash(from_fn));
                changed = true;
            }
            let Some(op) = VecOp::from_u32(body.data[i][0])
                .filter(|op| body.tags[i] == Tag::Vector && *op != VecOp::Const)
            else {
                continue;
            };
            let mut args = body.record(body.data[i][1]).to_vec();
            let ty = |r: u32| {
                Ref(r).as_inst().map_or_else(
                    || body.consts[(r & !Ref::CONST_BIT) as usize].0,
                    |v| body.ty[v.0 as usize],
                )
            };
            let mut types: Vec<Ty> = args.iter().map(|&r| ty(r)).collect();
            types.push(body.ty[i]);
            // ruled out: every `VecOp` but `Const` has a declaration in
            // `std.simd`; an unmatched one stays, a bug the backend reports.
            let name = op
                .key()
                .trim_start_matches("simd_")
                .trim_start_matches("mask_");
            let Some((def, targs)) =
                (OWNERS.iter()).find_map(|imp| self.reference(items, imp, name, &types))
            else {
                continue;
            };
            digest.hash(names.path_hash(def));
            let c = body.push_record(&Callee::Item { def, targs }.words());
            args.extend([0, 0, 0]);
            body.data[i] = [c, body.push_record(&args)];
            body.tags[i] = Tag::Call;
            changed = true;
        }
        if changed { digest.finish() } else { hash }
    }

    /// `std.simd`'s `name` in impl `imp`, or its free function `name` when
    /// `imp` is empty.
    fn reference_def(&self, imp: &str, name: &str) -> DefId {
        let names = self.names();
        let module = hd_resolve::known::SIMD_MODULE;
        if imp.is_empty() {
            return names.item(module, name);
        }
        let owner = names.member(
            DefId::from_raw(names.module(module).raw()),
            PathKind::Impl,
            imp,
        );
        names.member(owner, PathKind::Member, name)
    }

    /// The item and type arguments of `reference_def(imp, name)` whose
    /// parameters and result match `types`.
    fn reference(
        &self,
        items: &ProgramItems,
        imp: &str,
        name: &str,
        types: &[Ty],
    ) -> Option<(DefId, hd_types::TyList)> {
        let def = self.reference_def(imp, name);
        let item = items.get(def)?;
        let sig = item.sig()?;
        let parent = match &item.data {
            hd_resolve::ItemData::Method { owner, .. } => {
                Some((*owner, items.get(*owner)?.generics.len()))
            }
            _ => None,
        };
        let mut args = vec![None; parent.map_or(0, |p| p.1) + sig.generics.len()];
        let declared = sig.params.iter().map(|p| p.1).chain([sig.ret]);
        let matched = declared
            .zip(types)
            .all(|(d, &t)| bind(&self.pool, def, parent, d, t, &mut args));
        if sig.params.len() + 1 != types.len() || !matched {
            return None;
        }
        let args: Option<Vec<Ty>> = args.into_iter().collect();
        Some((def, self.pool.list(&args?)))
    }
}

/// `std-simd.from-fn.constant`: call `i` of `Simd::from_fn` at a known
/// integer lane type and count, whose argument is a closure literal that
/// captures nothing and only computes, becomes the constant vector of its
/// lanes, in every build. Each lane is the closure's value at its index,
/// by the defaults fold's constant propagation (`hd_mono::defaults`); a
/// lane it cannot know, or that would panic in a debug build, leaves the
/// call. Cost: one copy of the closure, O(the body), then O(the closure)
/// per lane, at most 64 lanes.
fn from_fn_lanes(run: &Run<'_>, body: &mut Body, i: usize, from_fn: DefId) -> bool {
    let pool = &run.pool;
    let (Some(Callee::Item { def, .. }), TyData::Adt(_, args)) = (
        Callee::from_words(body.record(body.data[i][0])),
        pool.get(body.ty[i]),
    ) else {
        return false;
    };
    let (&[lane, count], Some(&c)) = (pool.list_items(args), body.record(body.data[i][1]).first())
    else {
        return false;
    };
    let (Some(p), TyData::Const(hd_types::ConstValue::Int { bits: n, .. })) =
        (hd_mono::scalar::primitive(lane), pool.get(count))
    else {
        return false;
    };
    let closure = c & Ref::CONST_BIT == 0
        && body.tags[c as usize] == Tag::Closure
        && body.record(body.data[c as usize][1]).get(1) == Some(&0);
    if def != from_fn || !p.is_integer() || !closure {
        return false;
    }
    // The closure alone, whose only effects are its operators' panics.
    let Some(closure) =
        hd_tir::inline::function_body(body, body.data[c as usize][0] as usize, usize::MAX)
    else {
        return false;
    };
    let computes = (closure.tags.iter()).all(|t| {
        matches!(
            t,
            Tag::Read | Tag::Prim | Tag::Coerce | Tag::Block | Tag::If | Tag::And | Tag::Or
        )
    });
    let param = (closure.local_flags.iter()).position(|f| f & hd_tir::ir::local_flags::PARAM != 0);
    let lanes: Option<Vec<u64>> = (0..n)
        .map(|k| hd_mono::defaults::result_given(&closure, param?, k))
        .collect();
    let Some(lanes) = lanes.filter(|_| computes) else {
        return false;
    };
    let at = crate::u32_of(body.consts.len());
    body.consts
        .extend(lanes.into_iter().map(|bits| (lane, bits)));
    let refs: Vec<u32> = (at..crate::u32_of(body.consts.len()))
        .map(|k| k | Ref::CONST_BIT)
        .collect();
    body.data[i] = [VecOp::Const as u32, body.push_record(&refs)];
    body.tags[i] = Tag::Vector;
    true
}

/// Whether declared type `decl` of `def` matches `actual`, binding each of
/// `def`'s type parameters (its parent's first) in `args` on the way.
fn bind(
    pool: &InternPool,
    def: DefId,
    parent: Option<(DefId, usize)>,
    decl: Ty,
    actual: Ty,
    args: &mut [Option<Ty>],
) -> bool {
    match (pool.get(decl), pool.get(actual)) {
        (TyData::Param(p), _) if p.owner == def || parent.is_some_and(|(o, _)| o == p.owner) => {
            let own = parent.filter(|_| p.owner == def).map_or(0, |p| p.1);
            match args.get_mut(own + p.index as usize) {
                Some(slot @ None) => *slot = Some(actual),
                Some(Some(t)) => return *t == actual,
                None => return false,
            }
            true
        }
        (TyData::Adt(a, xs), TyData::Adt(b, ys)) => {
            let (xs, ys) = (pool.list_items(xs).to_vec(), pool.list_items(ys).to_vec());
            a == b
                && xs.len() == ys.len()
                && xs
                    .iter()
                    .zip(&ys)
                    .all(|(&x, &y)| bind(pool, def, parent, x, y, args))
        }
        (TyData::Ref { inner: x, .. }, TyData::Ref { inner: y, .. }) => {
            bind(pool, def, parent, x, y, args)
        }
        _ => decl == actual,
    }
}
