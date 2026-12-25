//! Fused call-and-drive slots (`crates/hd_wasm/DESIGN.md` §23.39).
//!
//! An immediately driven trait call uses an extra vtable slot. Async await
//! slots return an owned frame when Pending; synchronous `block_on` slots
//! receive caller-local storage for host leaves. Keeping the sets separate
//! avoids linking an async constructor merely for a synchronous call.

use hd_base::{DefId, StageResult};
use hd_mono::ProgramEnv;

use crate::Input;
use crate::module::{Module, Sym, Val};
use crate::rt::Helper;

/// Whether a dynamic call of `method`, of trait `trait_`, may use a drive
/// slot: a bang method that is not generic, of a trait with no type
/// arguments but rows (`AsyncDisposable[$ R]`), so the slot's signature
/// is the method's own. Parent vtable pointers precede the drive slots,
/// just as in ordinary trait vtables.
pub fn drivable(env: &dyn ProgramEnv, trait_: DefId, method: DefId) -> bool {
    env.generic_rows(trait_).iter().all(|&row| row)
        && env.suspends(method)
        && env.bounded(method).is_none_or(|b| b.is_empty())
}

/// The vtable word index of a drive slot: dispatchable methods, parent
/// pointers, async drives, then blocking drives, each in declaration order.
/// A driven method is called through a trait value, so it keeps its slot
/// (`Collected::slots`).
pub fn index(input: &Input<'_>, m: &Module, trait_: DefId, method: DefId, blocking: bool) -> u32 {
    let env = input.env;
    let methods = input.collected.slots(env, trait_);
    let selected = |candidate, blocking| needs_slot(input, m, trait_, candidate, blocking);
    let preceding = if blocking {
        methods.iter().filter(|d| selected(**d, false)).count()
    } else {
        0
    };
    let rank = methods
        .iter()
        .take_while(|d| **d != method)
        .filter(|d| selected(**d, blocking))
        .count();
    // ruled out: a vtable fits Wasm32 memory, with four bytes per slot.
    u32::try_from(methods.len() + env.decls().supertraits(trait_).len() + preceding + rank)
        .expect("slots")
}

/// Persistent vtable values can be called by later inputs in either mode.
/// Give those interfaces a fixed layout, even for methods not yet driven.
fn needs_slot(input: &Input<'_>, m: &Module, trait_: DefId, method: DefId, blocking: bool) -> bool {
    if m.open_world {
        return drivable(input.env, trait_, method);
    }
    let whole = &input.collected.whole;
    if blocking {
        whole.blocking_driven.contains(&method)
    } else {
        whole.driven.contains(&method)
    }
}

/// The vtable of trait `trait_`, with async and then blocking drive slots
/// after its normal slots and parents. `slots` has one runtime helper per
/// method that keeps a slot (`Collected::slots`), a trap included, so its
/// drive slot wraps or replaces that helper.
pub fn vtable(
    input: &Input<'_>,
    m: &mut Module,
    trait_: DefId,
    mut slots: Vec<Helper>,
    parents: Vec<usize>,
) -> StageResult<usize> {
    let methods = input.collected.slots(input.env, trait_);
    // ruled out: every builder makes one helper per kept slot.
    debug_assert_eq!(
        methods.len(),
        slots.len(),
        "a table's slots and its trait's"
    );
    let mut drives = Vec::new();
    let whole = &input.collected.whole;
    if m.open_world || !whole.driven.is_empty() || !whole.blocking_driven.is_empty() {
        for (method, cold) in methods.iter().zip(&slots) {
            if needs_slot(input, m, trait_, *method, false) {
                drives.push(slot(input, *method, cold, false)?);
            }
        }
        for (method, cold) in methods.iter().zip(&slots) {
            if needs_slot(input, m, trait_, *method, true) {
                drives.push(slot(input, *method, cold, true)?);
            }
        }
    }
    // Construct drive helpers from the real cold symbols first. Replacing
    // an unused table entry leaves their direct constructor calls as real
    // reachability edges, including a host drive's owned Pending fallback.
    if !m.open_world {
        for (method, normal) in methods.iter().zip(&mut slots) {
            if whole.drive_only.contains(method) {
                *normal = crate::boundary::uncalled_slot(input, *method)?;
            }
        }
    }
    let slots = slots.into_iter().map(Sym::Helper).collect();
    Ok(m.vtable_full(slots, parents, drives))
}

/// The drive slot of `method` beside its cold slot `cold`.
fn slot(input: &Input<'_>, method: DefId, cold: &Helper, blocking: bool) -> StageResult<Sym> {
    let (pool, env) = (input.pool, input.env);
    let (ptys, ret) = crate::boundary::signature(pool, env, method, None);
    // The receiver's data, the context and the blocking buffer are
    // addresses; the frame result too.
    let ptr = Val::pointer(pool.target());
    let mut params = vec![ptr];
    for p in ptys {
        params.extend(crate::layout::vals(pool, env, p)?);
    }
    if crate::emit::slot_ctx(pool, env, method) {
        params.push(ptr);
    }
    let results = crate::layout::vals(pool, env, ret)?;
    Ok(Sym::Helper(match cold {
        Helper::HostCold {
            module,
            method,
            args,
            area,
            counts,
            res,
        } => Helper::HostDrive {
            blocking,
            module: module.clone(),
            method: method.clone(),
            args: args.clone(),
            area: area.clone(),
            counts: counts.clone(),
            res: res.clone(),
        },
        Helper::DynTrap { .. } => Helper::DynTrap {
            params: if blocking {
                [params, vec![ptr]].concat()
            } else {
                params
            },
            results: [vec![ptr], results].concat(),
        },
        other => {
            let mut cold = other.clone();
            // An implementation that completes at once (#2419) is driven by
            // its body's fresh path: no frame is made.
            if let Helper::DynSlot {
                target,
                body,
                results: r,
                ..
            } = &mut cold
                && input.collected.whole.ready.contains(target)
            {
                *body = true;
                r.clone_from(&results);
            }
            Helper::Drive {
                blocking,
                cold: Box::new(cold),
                params,
                results,
            }
        }
    }))
}
