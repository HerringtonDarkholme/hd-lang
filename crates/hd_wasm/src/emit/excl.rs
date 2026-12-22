//! Call facts the pointer-loan lowering reads (model A of
//! `docs/compiler/ownership.md#pointer-loans-model-a`, `borrow.rs`): a
//! call's arguments, its auto-ref receiver, and the link-time loan
//! decisions (`hd_tir::own::pointer`). The checker places the loans
//! themselves as `LoanBegin`/`LoanClose` statements (`hd_tir::own::loans`).

use hd_mono::Target;
use hd_tir::ir::{Body, Callee, Proj, Tag, Word, slots};

use crate::Input;
use crate::module::Module;

/// The struct field indices `steps` name, when they are all fields.
pub(super) fn fields(steps: &[Proj]) -> Option<Vec<u32>> {
    steps
        .iter()
        .map(|s| match s {
            Proj::Field(f) => Some(*f),
            _ => None,
        })
        .collect()
}

/// The values passed as arguments by call instruction `i`.
pub(super) fn call_args(b: &Body, i: u32) -> Vec<u32> {
    // cost: the same slot walk; widen only for body-column access.
    let at = i as usize;
    if b.tags[at] == Tag::CallValue {
        return b.call_args(at).to_vec();
    }
    let mut args = Vec::new();
    slots(b, at, |_, v, word| {
        if matches!(word, Word::Value(_)) && v < i {
            args.push(v);
        }
    });
    args
}

/// Whether call `i` is non-suspending, and its auto-ref receiver's
/// mutability when it has one.
#[allow(clippy::option_option)] // Outer: ordinary call; inner: auto-ref receiver.
pub(super) fn call_info(
    input: &Input<'_>,
    b: &Body,
    i: usize,
    target: Option<&Target>,
) -> Option<Option<bool>> {
    if b.tags[i] == Tag::CallValue {
        return Some(None);
    }
    if b.tags[i] != Tag::Call {
        return None;
    }
    let env = input.env;
    match target? {
        Target::Call(call) | Target::CrossingNumber { call, .. } => {
            Some(env.local_ref_receiver(call.item))
        }
        // A trait method on a trait value: its declaration says how it
        // takes `self`.
        Target::Dyn => {
            let Callee::TraitMethod { method, .. } = b.callee(i)? else {
                return None;
            };
            Some(env.local_ref_receiver(method))
        }
        _ => None,
    }
}

/// Install the TIR link pass's pointer-loan tables for emission. With
/// `bases`, each instance's facts come from the store while unchanged
/// (`loan_facts`); a stored entry that differs from its facts derived
/// again, in a build that verifies its hits, fails the link.
pub(crate) fn collect_loans<'a>(
    input: &Input<'a>,
    m: &mut Module,
    layouts: u64,
    bases: Option<&crate::units::Bases<'_, 'a>>,
    bodies: &super::BodyGroups<'_>,
) -> hd_base::StageResult<()> {
    let decisions = super::loan_facts::decide(input, m, layouts, bases, bodies)?;
    let facts = m.facts_mut();
    facts.returned_loans = decisions.returned;
    facts.kept_sites = decisions
        .kept
        .iter()
        .map(|&(id, site, _)| (id, site))
        .collect();
    facts.kept = decisions.kept;
    facts.crossed = decisions.crossed;
    facts.lent = decisions.lent;
    facts.dyn_types = decisions.dyn_types;
    Ok(())
}
