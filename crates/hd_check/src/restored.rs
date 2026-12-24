//! The debug check that a rolled-back speculation leaves the body state
//! as it found it (#3298). Every field of [`Ck`] is named once below, so a
//! new field does not compile until it is classified:
//! - unchecked: shared with the caller, or with its own exact rollback:
//!   the TIR builder, the inference table, the diagnostics, and the
//!   speculative state with its undo log (`crate::speculative`);
//! - kept: a budget or a memo of answers that do not depend on the trial,
//!   which a trial may grow;
//! - checked: everything else, which no speculation may change: cloned
//!   when a trial opens and compared when it rolls back.
//!
//! Cost: a clone of the checked fields per trial and a comparison per
//! rollback, in debug builds only.

use std::any::Any;

use crate::body::Ck;

/// The checked fields of a body's state, as a trial found them.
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
                let Ck {
                    $($u: _,)* $($k: _,)* $($c,)*
                    #[cfg(feature = "testing")]
                    replay: _,
                } = self;
                Restorable(vec![$(Box::new($c.clone()) as Box<dyn Any>),*])
            }

            /// Asserts that each checked field is as `then` holds it.
            pub(crate) fn assert_restored(&self, then: &Restorable) {
                let Ck {
                    $($u: _,)* $($k: _,)* $($c,)*
                    #[cfg(feature = "testing")]
                    replay: _,
                } = self;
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
        // Each rolls back exactly by its own mark, or by the one log.
        b, infer, diags, spec,
    },
    kept: {
        // A budget: a trial's work is spent.
        fuel,
        // Memos of answers keyed by what decides them.
        memo, advice_memo, row_keys,
        // An index of the environment's clauses that rebuilds itself when
        // a truncation drops clauses (`ParamEnv::epoch`).
        bound_methods,
        // Scratch a conversion fills and empties within one call.
        row_pairs,
        // Proxy rows: a trial's proxy stands for the same row, and one its
        // types no longer name adds nothing.
        proxies,
        // Filled at the body's end, after every trial.
        late_conversions,
    },
    checked: {
        scopes, loops, annotation_origin, initializer_origin, report_site, receiver_cause,
        receiver_cause_value, receiver_call_site, origin_conditional_floor, origin_scope_floor,
        inline, rets, opaque_annotation, gens, const_gens, using_bind, cleanup_blocks,
        auto_closing_statement, auto_closing_function, public_ret, trailing_heads, site_value,
        copied_bindings, self_ty, rows, row_gens, generic_default_from, generic_sources,
        impl_params, subs, method_targs, dyn_recv, in_explicit_targs, header_waits,
        default_owner, local_defaults, suspends, forbidden, default_depth, default_row,
        cur_stmt, lit_arg, module_init, init_stmt, init_vars, later_names, shown, run_loans,
        local_capture_argument, closure_lifetimes, static_values, static_annotation,
        static_targs, written_lifetimes, placeholder, pipe_arg, chain_recv, peek_root,
        place_operands, compound_operand, assigned_part, bare_step, loop_else, fn_body,
        result_omitted, crossing_params, crossing_literals, wire_lifted, lifted_captures,
        step_block, step_depth, fn_body_tail, written_row, let_view, pattern_rejected,
        unknown_variant_tys, pattern_below_ref, default_lends, default_lends_local,
        decision_start, decision_views, decision_root, too_many_slots, norm_stack, header_tys,
        norm_cut, at, impl_stretch, module, registering, gen_owner, in_template,
    },
}
