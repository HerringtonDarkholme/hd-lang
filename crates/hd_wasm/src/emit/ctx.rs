//! Requirement rows and context values (`crates/hd_wasm/DESIGN.md`
//! §23.26, `crates/hd_mono/DESIGN.md` §12.4). A provider is a trait value,
//! `(data, vtable)`. A function with row parameters takes one provider per
//! key its row lists itself, then one context of its row parameters' keys;
//! a function value's code takes one context, whatever its row. Identity
//! subsumption is no instruction; checked nonidentity recipes use row.rs.
//! A context is a counted list buffer of entries (`rt::ctx_elem`), each a key id and a provider holding a count
//! of its data; 0 is the empty context. A key is looked up by its id and
//! the first entry wins, so a context built in front of an open one shadows
//! it. A `$.Context` value is one such buffer, its entries in key order.

use crate::op::Op as I;
use hd_base::StageResult;
use hd_mono::layout::{CanonMemo, canon};
use hd_tir::ir::{Providers, Tag, count::Part};
use hd_types::{Ty, TyData, TyList};

use super::Em;
use crate::layout::strip_newtype;
use crate::module::{Func, HEAP, Val, mem};
use crate::rt::{CTX_DATA, Helper, ctx_entry, ctx_vtable};

/// The id a context gives key `k`: the low bits of its content hash, so
/// `Repo[User]` and `Repo[Post]` have two ids
/// (the canonical requirement-key hash).
pub(crate) fn key_id(input: &crate::Input<'_>, k: Ty) -> i64 {
    let env = input.env;
    let ph = |d: hd_base::DefId| env.path_hash(d);
    let bytes = canon(input.pool, &ph, &mut CanonMemo::default(), k)
        .0
        .to_le_bytes();
    i64::from_le_bytes(bytes[..8].try_into().unwrap_or_default())
}

/// Whether trait method `m`'s vtable slot takes a context: whether its
/// row lists a key, names one of its trait's row parameters, or it has
/// row parameters of its own. Every trait value of the trait shares the
/// shape, so `dyn Runnable[$()]`'s slot takes one too, empty, and a
/// row-polymorphic body compiled once calls `dyn Runnable[$ R]` alike
/// (`trait.dyn.generic-trait`). A dynamic call cannot know the
/// implementation's row, which may list fewer keys, so the slot looks
/// them up by id.
pub(crate) fn slot_ctx(
    pool: &hd_types::InternPool,
    env: &dyn hd_mono::ProgramEnv,
    m: hd_base::DefId,
) -> bool {
    if hd_mono::has_row_params(env, m) {
        return true;
    }
    // Each trait argument a row of one key, the trait's own value: a row
    // parameter's keys then show it, a type parameter's name it.
    let (trait_, n) = env.parent(m).unwrap_or((m, 1));
    let key = pool.intern_ty(&TyData::TraitValue {
        def: trait_,
        args: TyList::EMPTY,
        bindings: vec![],
    });
    let row = pool.row(&hd_types::RowData {
        keys: vec![key],
        params: Vec::new(),
    });
    let probe = vec![pool.intern_ty(&TyData::Row(row)); n.saturating_sub(1)];
    !env.row_keys(m, with_self(pool, pool.list(&probe)))
        .is_empty()
}

/// A trait method's arguments `args` with `Self` first, as the class
/// `REF`: a trait value's is unknown, and no key names it.
fn with_self(pool: &hd_types::InternPool, args: hd_types::TyList) -> hd_types::TyList {
    let mut all = vec![hd_mono::class_ref(pool)];
    all.extend(pool.list_items(args).iter().copied());
    pool.list(&all)
}

/// Reads the provider of key id `id` from the context in local `c` into
/// two fresh locals of `f`, its data and its vtable. The provider is
/// borrowed from the context.
pub(crate) fn ctx_lookup(f: &mut Func, c: u32, id: i64) -> [u32; 2] {
    let [at, d, v] = f.locals([f.ptr(); 3]);
    f.get(c);
    f.op(I::I64Const(id));
    f.helper(Helper::CtxFind);
    f.set(at);
    f.get(at);
    f.addr_load(CTX_DATA);
    f.set(d);
    f.get(at);
    f.addr_load(ctx_vtable(f.target));
    f.set(v);
    [d, v]
}

/// The keys of function type `t`'s row in key order, but its open row, and
/// whether it lists the open row, whose keys only the context names.
pub(crate) fn fn_row(input: &crate::Input<'_>, t: Ty) -> (Vec<Ty>, bool) {
    let (pool, env) = (input.pool, input.env);
    let TyData::Fn { row, .. } = pool.get(strip_newtype(pool, env, pool.fn_view(t))) else {
        // ruled out: asked only for the type of a `Closure` or of the callee
        // of a `CallValue`, which checking types as a function.
        unreachable!("a closure's or a called value's type is a function");
    };
    // ruled out: mono::subst replaces owned row parameters with concrete keys
    // or the open-row key before fn_row is called (req.poly.one-body).
    let open = hd_mono::row_is_open(pool, row);
    let keys: Vec<Ty> = (pool.row_data(row).keys.into_iter())
        .filter(|k| !matches!(pool.get(*k), TyData::Canon(_)))
        .collect();
    (hd_mono::key_order(pool, &|d| env.path_hash(d), keys), open)
}

/// The keys of a context type's row, whole and in key order: the order of
/// a `$.Context` value's entries. `None` for another type.
pub(crate) fn context_keys(input: &crate::Input<'_>, t: Ty) -> Option<Vec<Ty>> {
    let (pool, env) = (input.pool, input.env);
    let TyData::Context(row) = pool.get(strip_newtype(pool, env, t)) else {
        return None;
    };
    let keys = pool.row_data(row).keys;
    Some(hd_mono::key_order(pool, &|d| env.path_hash(d), keys))
}

/// The keys a dynamic call of trait method `method` passes its slot, whose
/// trait value has arguments `targs`, and whether a row argument is the
/// open row.
pub(crate) fn dyn_row(
    input: &crate::Input<'_>,
    method: hd_base::DefId,
    targs: hd_types::TyList,
) -> (Vec<Ty>, bool) {
    let pool = input.pool;
    let keys = input.env.row_keys(method, with_self(pool, targs));
    let open = (pool.list_items(targs).iter()).any(|t| hd_mono::arg_is_open(pool, *t));
    (keys, open)
}

impl Em<'_, '_, '_> {
    /// Consume the checker's selected provider operands. Never rediscover a
    /// supplier by trait: the key is whole and an explicit coercion operand
    /// already projects the selected H's vtable to K.
    fn call_provider(&mut self, i: u32, key: Ty) -> StageResult<[u32; 2]> {
        let providers = self.b.call_providers(i as usize);
        if let Providers::Context(value) = providers {
            let context = self.f.local(self.f.ptr());
            self.comp(value.0, 0)?;
            self.f.set(context);
            return Ok(ctx_lookup(&mut self.f, context, key_id(self.input, key)));
        }
        if !self.call_provider_pairs.contains_key(&i) {
            let mut pairs = hd_base::HashMap::default();
            if let Providers::Pairs(range) = providers {
                let start = range.start as usize;
                for pair in self.b.extra[start..start + range.len as usize]
                    .as_chunks::<2>()
                    .0
                {
                    pairs.entry(Ty(pair[0])).or_insert(pair[1]);
                }
            }
            self.call_provider_pairs.insert(i, pairs);
        }
        if let Some(&value) = self.call_provider_pairs[&i].get(&key) {
            let locals = self.f.locals([self.f.ptr(); 2]);
            for (component, &local) in locals.iter().enumerate() {
                self.comp(value, component)?;
                self.f.set(local);
            }
            Ok(locals)
        } else {
            // Open-tail and lexical keys not explicitly named in the call's
            // recipe still use exact-key lexical/context lookup.
            Ok(self.provider(key))
        }
    }

    /// Only the exact final value Drop covered by a consumed scope packet
    /// is replaced by the selected context entry's owner.
    pub(super) fn provider_transferred_drop(&self, i: u32) -> bool {
        let place = self.b.view(self.b.data[i as usize][0]);
        place.whole()
            && matches!(place.root, hd_tir::ir::Root::Value(value) if self.transferred_providers.contains(&value))
    }

    /// The locals of the innermost provider of the whole key `k`: one in
    /// scope, else one the open context holds. Checking covers every key,
    /// so a miss is internal.
    pub(super) fn provider(&mut self, k: Ty) -> [u32; 2] {
        if let Some((_, ls)) = self.providers.iter().rev().find(|p| p.0 == k) {
            return *ls;
        }
        let context = self.open_ctx;
        // ruled out: checking covers each key; body_func installs its
        // provider parameter or the open context that contains it.
        assert!(
            context.is_some(),
            "a required provider must have its open context"
        );
        let id = key_id(self.input, k);
        ctx_lookup(&mut self.f, context.as_slice()[0], id)
    }

    /// [`fn_row`], of this link.
    pub(super) fn fn_row(&self, t: Ty) -> (Vec<Ty>, bool) {
        fn_row(self.input, t)
    }

    /// [`context_keys`], of this link.
    fn context_keys(&self, t: Ty) -> Vec<Ty> {
        // ruled out: a `ContextNew`'s type, or a spread key, is a context.
        super::required(context_keys(self.input, t), "a context type")
    }

    /// Adds the keys of the `$.with` scopes open in a body with an open
    /// context: one may be a key of the open row too, and the nearer
    /// provider wins (`req.with.nearest.row-parameter`).
    fn scope_keys(&self, keys: &mut Vec<Ty>) {
        if self.open_ctx.is_none() {
            return;
        }
        let mut seen: hd_base::HashSet<Ty> = keys.iter().copied().collect();
        for at in (self.open_base..self.providers.len()).rev() {
            let k = self.providers[at].0;
            if seen.insert(k) {
                keys.push(k);
            }
        }
    }

    /// Pushes a context of `keys`, each with its innermost provider, in
    /// front of the open context when `open`: the open context itself
    /// when no key goes in front, 0 when there is neither. Returns the
    /// local of a context it built, which the caller releases once the
    /// call has returned; a callee that keeps it takes a count of its own.
    fn push_ctx_of(&mut self, i: u32, keys: &[Ty], open: bool) -> StageResult<Option<u32>> {
        let base = if open {
            if let Providers::Context(value) = self.b.call_providers(i as usize) {
                let context = self.f.local(Val::I32);
                self.comp(value.0, 0)?;
                self.f.set(context);
                Some(context)
            } else {
                self.open_ctx
            }
        } else {
            None
        };
        if keys.is_empty() {
            match base {
                Some(c) => self.f.get(c),
                None => self.f.addr_const(0),
            }
            return Ok(None);
        }
        // ruled out: the driver roots std runtime items before collecting a program.

        let copy = self.operation_count(i, Tag::Retain, Part::Row);
        // ruled out: own::call_row states nonempty contexts' provider-copy packet.
        assert!(
            copy.is_some(),
            "own::call_row must state the nonempty context's Retain/Row packet"
        );
        let mut provs = Vec::new();
        for k in keys {
            provs.push(self.call_provider(i, *k)?);
        }
        let c = self.f.local(self.f.ptr());
        // ruled out: a key count, `rt:ctx_new`'s `i32` parameter.
        // ast-grep-ignore: wasm-address-class
        self.f.u32(u32::try_from(keys.len()).expect("keys"));
        match base {
            Some(b) => self.f.get(b),
            None => self.f.addr_const(0),
        }
        self.f.helper(Helper::CtxNew);
        self.f.set(c);
        if let Some(copy) = copy {
            for (j, (k, [d, v])) in keys.iter().zip(provs).enumerate() {
                let id = key_id(self.input, *k);
                let transfer = self
                    .provider_owners
                    .get(&[d, v])
                    .copied()
                    .filter(|&(_, call)| call == i);
                if let Some((owner, _)) = transfer {
                    self.provider_owners.remove(&[d, v]);
                    self.transferred_providers.insert(owner);
                }
                self.because(copy, |em| em.fill_entry(c, j, id, d, v, transfer.is_none()));
            }
        }
        self.f.get(c);
        Ok(Some(c))
    }

    /// Writes entry `j` of the new context in local `c`: key id `id` and
    /// the provider in locals `d` and `v`. A copied provider takes a
    /// count; a transferred provider arrives with its entry's count.
    fn fill_entry(&mut self, c: u32, j: usize, id: i64, d: u32, v: u32, copy: bool) {
        let t = self.f.target;
        let off = u64::from(ctx_entry(t)) * j as u64;
        self.f.get(c);
        self.f.op(I::I64Const(id));
        self.f.op(I::I64Store(mem(HEAP, CTX_DATA - 8 + off, 3)));
        self.f.get(c);
        self.f.get(d);
        self.f.addr_store(CTX_DATA + off);
        self.f.get(c);
        self.f.get(v);
        self.f.addr_store(ctx_vtable(t) + off);
        if copy {
            let r = self.input.runtime;
            self.f.get(d);
            self.f.count_call(
                crate::module::Sym::Inst(r.retain),
                crate::views::CountAction::Retain,
            );
        }
    }

    /// One count less on a context that [`Em::push_ctx_of`] built.
    fn release_ctx(&mut self, c: Option<u32>) {
        if let Some(c) = c {
            self.f.get(c);
            self.f.helper(Helper::ReleaseRef);
        }
    }

    /// Pushes the context a call of a function value of type `ft` passes:
    /// the providers of its row's keys, in front of the open context when
    /// the row lists the open row (§12.4, one callable ABI).
    pub(super) fn push_fn_ctx(&mut self, i: u32, ft: Ty) -> StageResult<Option<u32>> {
        let (mut keys, open) = self.fn_row(ft);
        if open {
            self.scope_keys(&mut keys);
        }
        self.push_ctx_of(i, &keys, open)
    }

    /// End only the temporary context this call constructed.
    /// A forwarded caller context remains borrowed and emits no release.
    pub(super) fn release_call_ctx(&mut self, i: u32, c: Option<u32>) {
        if c.is_some() {
            let end = self.operation_count(i, Tag::Release, Part::Row);
            // ruled out: own::call_row pairs each constructed context
            // with its release packet; consume that packet's actual reason.
            assert!(
                end.is_some(),
                "a constructed call context must state its release"
            );
            self.because(end.as_slice()[0], |em| em.release_ctx(c));
        }
    }

    /// Pushes the providers a call of `item` at `args` passes: one per key
    /// its row lists itself, in key order, then, when it has row
    /// parameters, one context of their arguments' keys, in front of the
    /// open context when an argument lists the open row, so forwarding
    /// `R` costs nothing. Returns a context to release after the call.
    pub(super) fn push_call_providers(
        &mut self,
        i: u32,
        item: hd_base::DefId,
        args: hd_types::TyList,
    ) -> StageResult<Option<u32>> {
        let (pool, env) = (self.input.pool, self.input.env);
        for key in hd_mono::declared_row_keys(pool, env, item, args) {
            let [d, v] = self.call_provider(i, key)?;
            self.f.get(d);
            self.f.get(v);
        }
        if !hd_mono::has_row_params(env, item) {
            return Ok(None);
        }
        let mut keys = hd_mono::row_param_keys(pool, env, item, args);
        let open = hd_mono::row_args_open(pool, env, item, args);
        if open {
            self.scope_keys(&mut keys);
        }
        self.push_ctx_of(i, &keys, open)
    }

    /// Pushes the context a dynamic call of trait method `method` at
    /// `targs`, its trait value's arguments as this instance has them,
    /// passes its slot ([`slot_ctx`]): every key of the method's row, in
    /// front of the open context when a row argument is the open row.
    pub(super) fn push_dyn_ctx(
        &mut self,
        i: u32,
        method: hd_base::DefId,
        targs: hd_types::TyList,
    ) -> StageResult<Option<u32>> {
        let (mut keys, open) = dyn_row(self.input, method, targs);
        if open {
            self.scope_keys(&mut keys);
        }
        self.push_ctx_of(i, &keys, open)
    }

    /// `$.context(...)` (`req.context.order`): a new context with one
    /// entry per key of its type's row in key order, the provider of the
    /// last pair that binds it: a trait value of the key, or the entry of a
    /// spread context.
    pub(super) fn context_new(&mut self, i: u32, rec: u32) -> StageResult<()> {
        // ruled out: the driver roots std runtime items before collecting a program.

        let keys = self.context_keys(self.ty(i));
        let pairs = self.rec(rec);
        // Visit each pair and each spread entry once. Later entries replace
        // earlier ones, matching the context's nearest-provider rule.
        let mut sources = hd_base::HashMap::default();
        for (j, pair) in pairs.as_chunks::<2>().0.iter().enumerate() {
            let key = Ty(pair[0]);
            if matches!(self.pool().get(key), TyData::Context(_)) {
                for (at, key) in self.context_keys(key).into_iter().enumerate() {
                    sources.insert(key, (j, Some(at)));
                }
            } else {
                sources.insert(key, (j, None));
            }
        }
        let mut used = vec![false; pairs.len() / 2];
        let mut provs = Vec::new();
        for key in &keys {
            let source = sources.get(key).copied();
            // ruled out: check::context_new derives this row from these pairs.
            assert!(
                source.is_some(),
                "each context key must name its source entry"
            );
            let (j, at) = source.as_slice()[0];
            used[j] = true;
            let value = pairs[2 * j + 1];
            let ls = self.f.locals([self.f.ptr(); 2]);
            let take = match at {
                None => {
                    for (k, local) in ls.iter().enumerate() {
                        self.comp(value, k)?;
                        self.f.set(*local);
                    }
                    self.take(value)
                }
                Some(at) => {
                    self.context_entry(value, at, ls)?;
                    false
                }
            };
            provs.push((ls, take));
        }
        let c = self.f.local(self.f.ptr());
        // ruled out: a key count, `rt:ctx_new`'s `i32` parameter.
        // ast-grep-ignore: wasm-address-class
        self.f.u32(u32::try_from(keys.len()).expect("keys"));
        self.f.addr_const(0);
        self.f.helper(Helper::CtxNew);
        self.f.set(c);
        let copy = self.operation_count(i, Tag::Retain, Part::Row);
        // ruled out: pkg.own.counts states the constructed context's provider copies.
        assert!(
            keys.is_empty() || copy.is_some(),
            "pkg.own.counts must state Retain/Row when concrete context keys are copied"
        );
        if let Some(copy) = copy {
            for (j, (key, ([d, v], take))) in keys.iter().zip(provs).enumerate() {
                let id = key_id(self.input, *key);
                self.because(copy, |em| em.fill_entry(c, j, id, d, v, !take));
            }
        }
        // ContextNew consumes direct entries even when a later entry
        // shadows them. A spread stays borrowed from its source context.
        for (pair, j) in pairs.as_chunks::<2>().0.iter().zip(0u32..) {
            if !used[j as usize] && self.take(pair[1]) {
                let end = self.operation_count(i, Tag::Release, Part::Operand(j));
                // ruled out: pkg.own.counts states each direct entry's conditional end.
                assert!(
                    end.is_some(),
                    "a shadowed direct provider must state its release"
                );
                self.because(end.as_slice()[0], |em| {
                    em.comp(pair[1], 0)?;
                    em.f.helper(Helper::ReleaseRef);
                    Ok::<(), hd_base::NotImplemented>(())
                })?;
            }
        }
        self.f.get(c);
        self.store(i)
    }

    /// Reads entry `at` of `$.Context` value `v` into locals `ls`.
    fn context_entry(&mut self, v: u32, at: usize, ls: [u32; 2]) -> StageResult<()> {
        let t = self.f.target;
        let off = u64::from(ctx_entry(t)) * at as u64;
        for (l, o) in ls.iter().zip([CTX_DATA, ctx_vtable(t)]) {
            self.comp(v, 0)?;
            self.f.addr_load(o + off);
            self.f.set(*l);
        }
        Ok(())
    }

    /// The providers of a spread `$.Context` value `v` of type `ct`, key
    /// by key, as providers in scope (`req.context.spread`), borrowed from
    /// the value. Returns how many it added.
    pub(super) fn push_context(&mut self, v: u32, ct: Ty) -> StageResult<usize> {
        let keys = self.context_keys(ct);
        for (at, k) in keys.iter().enumerate() {
            let ls = self.f.locals([self.f.ptr(); 2]);
            self.context_entry(v, at, ls)?;
            self.providers.push((*k, ls));
        }
        Ok(keys.len())
    }
}
