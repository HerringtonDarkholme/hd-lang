//! The debug check that a rolled-back speculation leaves the body state
//! as it found it (#3298). Every field of [`Ck`] is named once below, so a
//! new field does not compile until it is classified:
//! - unchecked: shared with the caller, or with its own exact rollback
//!   (the TIR builder, the inference table, the diagnostics) or the
//!   rollback's own bookkeeping;
//! - kept: a budget or a memo of answers that do not depend on the trial,
//!   which a trial may grow;
//! - checked: everything else, cloned when a checkpoint opens and
//!   compared when it rolls back.
//!
//! Cost: a clone of the checked fields per checkpoint and a comparison per
//! rollback, in debug builds only.

use std::any::Any;

use crate::body::Ck;

/// The checked fields of a body's state, as a checkpoint found them.
pub(crate) struct Restorable(Vec<Box<dyn Any>>);

/// Asserts that field `name` is as `then` holds it.
fn same<T: PartialEq + 'static>(name: &str, now: &T, then: Option<&Box<dyn Any>>) {
    let then = then.and_then(|b| b.downcast_ref::<T>());
    assert!(
        then == Some(now),
        "a rolled-back trial changed `Ck::{name}` (#3298)"
    );
}

macro_rules! classified {
    (
        unchecked: { $($u:ident),* $(,)? },
        kept: { $($k:ident),* $(,)? },
        checked: { $($c:ident),* $(,)? } $(,)?
    ) => {
        impl Ck<'_, '_> {
            /// The checked fields, cloned.
            pub(crate) fn restorable(&self) -> Restorable {
                let Ck { $($u: _,)* $($k: _,)* $($c,)* } = self;
                Restorable(vec![$(Box::new($c.clone()) as Box<dyn Any>),*])
            }

            /// Asserts that each checked field is as `then` holds it.
            pub(crate) fn assert_restored(&self, then: &Restorable) {
                let Ck { $($u: _,)* $($k: _,)* $($c,)* } = self;
                let mut then = then.0.iter();
                $(same(stringify!($c), $c, then.next());)*
            }
        }
    };
}

classified! {
    unchecked: {
        // Shared with the caller.
        cx, local, opt_in, plan_sink,
        // Each rolls back exactly by its own mark.
        b, infer, diags,
        // The rollback's own bookkeeping.
        undo, open_trials,
    },
    kept: {
        // A budget: a trial's work is spent.
        fuel,
        // Memos of answers keyed by what decides them.
        memo, advice_memo, row_keys,
        // An index of the environment's clauses that rebuilds itself when
        // a truncation drops clauses (`ParamEnv::epoch`).
        bound_methods,
    },
    checked: {
        tool_facts, comparison_tys, open_integer_writes, open_coercions, scopes, env,
        loops, reported_bounds, report_origins, annotation_origin, initializer_origin,
        annotation_payload, initializer_type, report_site, receiver_cause,
        receiver_cause_value, receiver_call_site, receiver_cause_used,
        origin_conditional_floor, origin_scope_floor, inline, rets, strict_rets,
        opaque_rets, opaque_annotation, recursive_returns, gens, const_gens, using_bind,
        using_locals, cleanup_blocks, auto_closing_statement, auto_closing_function,
        public_ret, trailing_heads, site_value, named_fns, mut_locals, changed_locals,
        mut_params, copied_bindings, ref_taken, mut_bindings, self_ty, rows, row_gens,
        generic_default_from, generic_sources, impl_params, subs, pending, region_uses,
        marker_uses, never_args, fell_back, method_targs, written_targs, written_log,
        dyn_recv, in_explicit_targs, header_waits, default_owner, local_defaults,
        local_forms, suspends, forbidden, default_depth, default_row, uninit, bound,
        stmt_binding, cur_stmt, cond_flow, lit_nodes, overflow_lits, neg_nodes, lit_arg,
        module_init, init_stmt, init_vars, later_names, shown, facts, ref_origins,
        ref_captured, scoped_closures, run_loans, bound_escapes, boxes,
        local_capture_argument, closure_writes, closure_lifetimes, static_values,
        global_values, static_annotation, static_targs, written_lifetimes, local_inits,
        declared_tys, local_ref_call_targs, fn_bounds, row_banks, row_sources, local_rows,
        placeholder, pipe_arg, chain_recv, place_root, peek_root, place_operands,
        compound_operand, assigned_part, bare_step, loop_else, fn_body, result_omitted,
        crossing_params, crossing_uses, crossing_closures, crossing_literals, wire_lifted,
        lifted_captures, step_block, step_depth, fn_body_tail, written_row, let_view,
        pattern_rejected, unknown_variant_tys, pattern_below_ref, ref_bound, default_lends,
        default_lends_local, guard_bindings, match_guards, decision_start, decision_views,
        decision_root, user_locals, read_poison_name, too_many_slots, absorbed, norm_stack,
        norm_reported, header_tys, depth_at, norm_cut, pre_args,
        open_params, ref_params, call_params, assoc_self, structure_calls, joins, at,
        impl_stretch, module, registering, row_waits, local_generics, gen_owner, next_gen,
        in_template,
    },
}
