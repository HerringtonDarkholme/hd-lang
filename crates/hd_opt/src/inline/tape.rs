//! The recording of one body's inlining ([`hd_tir::replay`]): the inliner
//! asks so much, about bodies it is changing, that its questions are
//! written in the order asked, and a replay walks them.
//!
//! A run is recorded over a memo of its own, so a recording holds every
//! callee it copies and replays alone. The memo only saves work, so the
//! body must come out as the build's own run gives it; one that does not is
//! left out, with the count of such bodies.
use std::sync::Arc;

use hd_base::{BuildProfile, DefId, Hash128, StageResult};
use hd_mono::facts::{self, Builder, Shapes, SourceEnv};
use hd_mono::layout::{LayoutEnv, StdKind, Vector};
use hd_mono::{HostBoundary, HostBridge, HostItems, ProgramEnv, effects, opaque};
use hd_tir::inline::{Chosen, RowCost};
use hd_tir::ir::{Body, Callee, SourceAt};
use hd_tir::replay::{Names, Put, Rec, Sink, pass, recording};
use hd_types::solver::{Declarations, GlobalMemo, ImplRef, ImplUniverseId, Impls};
use hd_types::{InternPool, Ty, TyList};

use super::{CopyReads, GeneratedHandle, InlineHint, InlineWork, Memo, OptEnv, Traversal};
use crate::static_data::Constant;

/// Runs `copy` over `body`, and a second, recorded run when recording is
/// on.
pub(super) fn run(
    env: &dyn OptEnv,
    body: &mut Body,
    args: TyList,
    hash: Hash128,
    copy: impl Fn(&dyn OptEnv, &mut Body) -> Hash128,
) -> Hash128 {
    if !recording() {
        return copy(env, body);
    }
    // The recording's input is the body before the build's own run.
    let mut made = body.clone();
    let made_hash = copy(env, &mut made);
    let release = env.memo().is_some();
    let name = if release {
        "inline_calls"
    } else {
        "inline_calls_dev"
    };
    pass(
        || env.names(),
        name,
        body,
        |body, rec| {
            if rec.on() {
                rec.in_order();
                rec.given("args", args);
                rec.given("hash", hash);
                rec.given("sealed_copy", env.decls().sealed().copy);
                let taped = Taped {
                    env,
                    rec,
                    memo: release.then(Memo::default),
                };
                let taped_hash = copy(&taped, body);
                if taped_hash != made_hash || *body != made {
                    rec.refuse("the shared memo changes the result");
                }
            }
            *body = made;
            made_hash
        },
    )
}

/// An environment that writes down what it answers.
struct Taped<'e, 'r, 'p> {
    env: &'e dyn OptEnv,
    rec: &'r Rec<'p>,
    memo: Option<Memo>,
}

/// Questions written with their arguments and answers.
macro_rules! asked {
    ($($name:ident($($a:ident: $t:ty),*) -> $r:ty;)*) => {$(
        fn $name(&self, $($a: $t),*) -> $r {
            self.rec.ask(stringify!($name), ($($a,)*), || self.env.$name($($a),*))
        }
    )*};
}

/// Questions the inliner has no reason to ask: one asked leaves the
/// recording out, named, so it cannot replay wrongly.
macro_rules! refused {
    ($($name:ident($($a:ident: $t:ty),*) -> $r:ty;)*) => {$(
        fn $name(&self, $($a: $t),*) -> $r {
            self.rec.refuse(concat!("asks `", stringify!($name), "`, which is not recorded"));
            self.env.$name($($a),*)
        }
    )*};
}

impl Taped<'_, '_, '_> {
    /// A question that changes a body: the body before and the arguments,
    /// then the body after and the answer.
    fn changes<A: Put, R: Put>(
        &self,
        name: &'static str,
        body: &mut Body,
        args: A,
        run: impl FnOnce(&mut Body) -> R,
    ) -> R {
        let before = body.clone();
        let (after, out) = self.rec.ask(name, (&before, args), || {
            let out = run(body);
            (body.clone(), out)
        });
        *body = after;
        out
    }
}

#[deny(clippy::missing_trait_methods)]
impl OptEnv for Taped<'_, '_, '_> {
    asked! {
        logical_variants(ty: Ty) -> Option<usize>;
        derived_method(def: DefId) -> bool;
        signature(def: DefId) -> Option<(Vec<Ty>, bool, bool)>;
        result(def: DefId) -> Option<Ty>;
        checked_body(def: DefId) -> Option<&(Body, Hash128)>;
        fresh_body(def: DefId) -> Option<Body>;
        reference(t: Ty) -> bool;
        counted_value(t: Ty) -> bool;
        memory_value(t: Ty) -> (bool, bool);
        impl_target(callee: &Callee) -> Option<(DefId, TyList)>;
        select_impl(trait_: DefId, self_ty: Ty, targs: TyList) -> Option<DefId>;
        select_choice(trait_: DefId, self_ty: Ty, targs: TyList) -> Option<Chosen>;
        lent_referent(t: Ty) -> Option<Ty>;
        rooted_referent(t: Ty) -> Option<Ty>;
        counted_referent(t: Ty) -> bool;
        call_may_write(callee: &Callee) -> bool;
        retained_call_cost(callee: &Callee) -> usize;
        const_fold() -> bool;
        local_readers() -> bool;
        frees(def: DefId) -> bool;
        fresh_allocator(def: DefId) -> bool;
        cold_item(def: DefId) -> bool;
        lifted_args(def: DefId, args: TyList, made: [u32; 4]) -> Option<TyList>;
        lifted_body(def: DefId, at: TyList) -> Option<(Body, Hash128)>;
        once_body(def: DefId, args: TyList) -> Option<(Arc<Body>, Hash128)>;
        constant_global(def: DefId) -> Option<Constant>;
        closure_body(closure: Ty) -> Option<(Body, Hash128, Vec<bool>)>;
        closure_shares(closure: Ty) -> bool;
        sole_caller(def: DefId) -> Option<DefId>;
        directory_method(def: DefId, name: &str, receiver: Ty) -> bool;
        index_method() -> DefId;
        private_template(callee: &Callee) -> Option<(DefId, TyList)>;
        source_method(method: DefId, name: &str) -> bool;
        list_iteration() -> (DefId, DefId);
        counted_build(method: DefId, args: TyList, cursor: u32, sequential: bool, subject: Option<u32>) -> Option<Body>;
        supplied_traversal(origin: DefId, callee: &Callee) -> Option<(Body, Hash128, TyList, Traversal)>;
        generated_structure_walk(def: DefId) -> bool;
        generated_structure_build(def: DefId) -> bool;
        generated_structure_describe(def: DefId) -> bool;
        describer_trait() -> DefId;
        walker_trait() -> DefId;
        source_trait() -> DefId;
        walker_data_variant() -> DefId;
        walker_data_member() -> DefId;
        generated_structure_handle(def: DefId) -> Option<GeneratedHandle>;
        inert_handle(def: DefId, args: TyList) -> Option<(bool, Hash128)>;
        reads_fact(def: DefId) -> bool;
        list_is_empty(def: DefId) -> bool;
        strip(t: Ty) -> Ty;
        inline_hint(def: DefId) -> InlineHint;
        mutable_counted_ref_target(t: Ty) -> Option<Ty>;
    }

    // The run's own tables and memo, and what the build's run counts.
    fn pool(&self) -> &InternPool {
        self.env.pool()
    }
    fn memo(&self) -> Option<&Memo> {
        self.memo.as_ref()
    }
    fn inline_work(&self, _: InlineWork) {}
    fn reads_open(&self) {}
    fn reads_close(&self) -> CopyReads {
        None
    }
    fn reads_note(&self, _: &CopyReads) {}
    fn reads_bodies(&self, _: &[DefId]) {}
    /// Of the type alone, which the replay's pool has.
    fn is_open(&self, t: Ty) -> bool {
        self.env.is_open(t)
    }

    fn promote_inputs(&self, body: &mut Body) -> Result<bool, String> {
        self.changes("promote_inputs", body, (), |b| self.env.promote_inputs(b))
    }
    fn prepare_copy(&self, body: &mut Body, hash: Hash128) -> Hash128 {
        self.changes("prepare_copy", body, hash, |b| {
            self.env.prepare_copy(b, hash)
        })
    }
    fn clean_copy(&self, copy: &mut Body) {
        self.changes("clean_copy", copy, (), |b| self.env.clean_copy(b));
    }
    fn thread_copy(&self, copy: &mut Body) -> Option<()> {
        self.changes("thread_copy", copy, (), |b| self.env.thread_copy(b))
    }
    fn simplify(&self, copy: &mut Body, inlined: bool, hash: Hash128) -> Option<Hash128> {
        self.changes("simplify", copy, (inlined, hash), |b| {
            self.env.simplify(b, inlined, hash)
        })
    }

    // Of the body at hand, which the replay has too: the row names it.
    fn quiet(&self, body: &Body, i: usize) -> bool {
        self.rec.ask("quiet", i, || self.env.quiet(body, i))
    }
    fn inert_variant(&self, body: &Body, i: usize) -> bool {
        self.rec
            .ask("inert_variant", i, || self.env.inert_variant(body, i))
    }
}

#[deny(clippy::missing_trait_methods)]
impl RowCost for Taped<'_, '_, '_> {
    fn row(&self, body: &Body, i: usize, labelled: bool) -> usize {
        self.rec
            .ask("row", (i, labelled), || self.env.row(body, i, labelled))
    }
    fn slot_access(&self, body: &Body, i: usize) -> usize {
        self.rec
            .ask("slot_access", i, || self.env.slot_access(body, i))
    }
    fn lowers_to_call(&self, body: &Body, i: usize) -> bool {
        self.rec
            .ask("lowers_to_call", i, || self.env.lowers_to_call(body, i))
    }
}

#[deny(clippy::missing_trait_methods)]
impl SourceEnv for Taped<'_, '_, '_> {
    fn fact_pool(&self) -> &InternPool {
        self.env.fact_pool()
    }
    asked! {
        fact_source(def: DefId, args: TyList) -> Option<Body>;
        fact_items_type() -> Option<Ty>;
        fact_value_type() -> Option<Ty>;
        fact_builder() -> Option<Builder>;
        fact_type_hash(ty: Ty) -> Hash128;
        fact_handle_type(ty: Ty) -> bool;
        fact_start_forwards() -> Arc<[(DefId, TyList)]>;
        inlined_fact_shapes() -> Shapes;
        fact_shapes(factory: bool) -> Shapes;
    }
}

#[deny(clippy::missing_trait_methods)]
impl LayoutEnv for Taped<'_, '_, '_> {
    asked! {
        enum_variants(def: DefId, args: TyList) -> Option<Vec<Vec<Ty>>>;
        enum_declared(def: DefId) -> Option<Vec<Vec<Ty>>>;
        is_enum(def: DefId) -> bool;
        raw_buffer(def: DefId) -> bool;
        has_drop(def: DefId) -> bool;
        newtype_base(def: DefId) -> Option<Ty>;
        option() -> DefId;
        closure_repr(t: Ty) -> Option<Ty>;
    }
    refused! {
        std_kind(def: DefId) -> StdKind;
        vector(def: DefId) -> Option<Vector>;
    }
}

#[deny(clippy::missing_trait_methods)]
impl ProgramEnv for Taped<'_, '_, '_> {
    /// The passes inside a recorded run are recorded by the build's own.
    fn names(&self) -> Option<Names<'_>> {
        None
    }
    fn opaque_result(
        &self,
        pool: &InternPool,
        owner: DefId,
        site: u32,
    ) -> Option<opaque::HiddenResult> {
        self.rec.ask("opaque_result", (owner, site), || {
            self.env.opaque_result(pool, owner, site)
        })
    }
    /// Read for the sealed `Copy` trait alone, which the recording gives.
    fn decls(&self) -> &dyn Declarations {
        self.env.decls()
    }
    fn own_generated(&self, body: Body) -> StageResult<Body> {
        self.rec
            .refuse("asks `own_generated`, which is not recorded");
        self.env.own_generated(body)
    }
    fn fact_context_body(
        &self,
        def: DefId,
        args: TyList,
        selected: &Body,
        context: &mut facts::Context<'_>,
    ) -> StageResult<Option<facts::Folded>> {
        self.rec
            .refuse("asks `fact_context_body`, which is not recorded");
        self.env.fact_context_body(def, args, selected, context)
    }
    asked! {
        has_body(def: DefId) -> bool;
        is_fact_find(def: DefId) -> bool;
        opaque_trait(method: DefId) -> Option<DefId>;
        bounded(def: DefId) -> Option<Vec<bool>>;
        where_bounded(def: DefId) -> bool;
        generic_rows(def: DefId) -> Vec<bool>;
        ret(def: DefId) -> Option<Ty>;
        params(def: DefId) -> Option<Vec<Ty>>;
        suspends(def: DefId) -> bool;
        cold_transfers(def: DefId, ty: Ty) -> bool;
        transfer_adapter(def: DefId, args: TyList) -> bool;
        local_ref_receiver(def: DefId) -> Option<bool>;
        cold(def: DefId) -> bool;
        never_inline(def: DefId) -> bool;
        row_keys(def: DefId, args: TyList) -> Vec<Ty>;
        parent(def: DefId) -> Option<(DefId, usize)>;
        generics_owner(def: DefId) -> DefId;
        impl_head(impl_: DefId) -> Option<(Ty, TyList, usize)>;
        suspend_def() -> DefId;
        drop_items() -> Option<(DefId, DefId)>;
        copy_clone() -> DefId;
        is_derived_newtype_impl(impl_: DefId) -> bool;
        impl_method(impl_: DefId, method: DefId) -> Option<DefId>;
        trait_methods(trait_: DefId) -> Vec<DefId>;
        trait_arity(trait_: DefId) -> usize;
        trait_assocs(trait_: DefId) -> Vec<DefId>;
        intrinsic(def: DefId) -> Option<String>;
        host_intrinsic(key: &str) -> bool;
        builtin_reads(def: DefId) -> Option<u64>;
        call_reads(callee: &Callee) -> Option<u64>;
        data_fields(def: DefId) -> Option<Vec<Ty>>;
        is_struct(def: DefId) -> bool;
        has_private_field(def: DefId) -> bool;
        path_hash(def: DefId) -> Hash128;
        type_name(def: DefId) -> String;
        source_type_name(def: DefId) -> String;
        printed_name(def: DefId) -> String;
        describe(def: DefId) -> String;
        lends(item: DefId, args: TyList) -> u64;
        pass_through_parameter(item: DefId) -> Option<u8>;
        return_loan_parameter(item: DefId, args: TyList) -> Option<u8>;
        stub_answers(trait_: DefId, self_ty: Ty) -> bool;
        debug_trait() -> DefId;
        build_profile() -> BuildProfile;
    }
    refused! {
        float_operator(op: hd_tir::ir::PrimOp, ty: Ty) -> Option<DefId>;
        effect_store(root: DefId) -> Option<Box<dyn effects::Store + '_>>;
        body(def: DefId) -> Option<&Body>;
        shape_body(def: DefId) -> Option<&Body>;
        instance_body(def: DefId, args: TyList) -> StageResult<Option<Arc<Body>>>;
        fact_find_body(def: DefId, args: TyList, slot: Option<usize>, promoted: u64) -> StageResult<Option<facts::Folded>>;
        fact_proof_env() -> Option<&dyn SourceEnv>;
        local_scopes(def: DefId) -> Vec<Vec<(u32, u32)>>;
        exclusive_body(def: DefId, args: TyList) -> Option<(u64, Arc<Body>)>;
        promoted_body(def: DefId, args: TyList, exclusive: bool, want: (u64, u64)) -> Option<(u64, Arc<Body>)>;
        parameter_names(def: DefId) -> Option<Vec<String>>;
        parameter_mode(ty: Ty, function: bool) -> hd_tir::own::ParameterMode;
        function_input(ty: Ty) -> hd_tir::own::FunctionInput;
        cold_transfer_adapter(def: DefId) -> bool;
        builtin(def: DefId) -> Option<hd_base::BuiltinOp>;
        host_items() -> HostItems;
        c_spans(def: DefId) -> Vec<(u16, Ty)>;
        host_bridge(key: Ty) -> Option<HostBridge>;
        host_boundary(def: DefId, handle: bool) -> HostBoundary;
        data_field_names(def: DefId) -> Option<Vec<String>>;
        enum_variant_names(def: DefId) -> Option<Vec<(String, Vec<String>)>>;
        source_span(at: SourceAt) -> Option<hd_base::Span>;
        source_is_std(at: SourceAt) -> bool;
        const_text(p: hd_base::PathId) -> String;
        impls() -> Impls<'_>;
        solving() -> (ImplUniverseId, &GlobalMemo);
        impl_row(impl_: DefId) -> Option<ImplRef>;
        supplied_body(method: DefId, self_ty: Ty) -> StageResult<Option<Vec<Body>>>;
        dbg_body(item: DefId, key: &str, ty: Ty, holds: bool) -> StageResult<Body>;
        crossing_items() -> Option<(DefId, DefId, DefId, DefId)>;
        crossing_run_body(item: DefId, arms: &[Option<Ty>]) -> StageResult<Body>;
        step_items() -> Option<(DefId, DefId)>;
        step_pick_body(item: DefId, arms: &[Option<Ty>]) -> StageResult<Body>;
        private_templates() -> (&[(DefId, DefId, DefId)], DefId);
    }
}

impl Put for InlineHint {
    fn put(&self, s: &mut Sink<'_>) {
        match *self {
            Self::Default => 0u32.put(s),
            Self::Auto => 1u32.put(s),
            Self::Shared => 2u32.put(s),
            Self::Single(caller) => (3u32, caller).put(s),
            Self::Always => 4u32.put(s),
            Self::Never => 5u32.put(s),
        }
    }
}

impl Put for Traversal {
    fn put(&self, s: &mut Sink<'_>) {
        s.word(*self as u32);
    }
}

impl Put for GeneratedHandle {
    fn put(&self, s: &mut Sink<'_>) {
        match *self {
            Self::Variant { variant } => (0u32, variant).put(s),
            Self::Field { variant, field } => (1u32, variant, field).put(s),
        }
    }
}

impl Put for Constant {
    fn put(&self, s: &mut Sink<'_>) {
        (&self.body, self.hash, self.value).put(s);
    }
}
