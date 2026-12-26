//! Fused call-and-drive slots (`crates/hd_wasm/DESIGN.md` §23.39).
//!
//! An immediately driven trait call uses an extra vtable slot. Async await
//! slots return an owned frame when Pending; synchronous `block_on` slots
//! receive caller-local storage for host leaves. Keeping the sets separate
//! avoids linking an async constructor merely for a synchronous call.

use hd_base::DefId;
use hd_mono::ProgramEnv;

use crate::Input;
use crate::module::Module;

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
