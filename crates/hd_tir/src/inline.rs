//! What a call runs: the callee its record names, and the choice of a trait
//! call at a closed receiver. The inliner's copy is hd's
//! (`selfhost/src/inline`).

use hd_base::DefId;
use hd_types::{Ty, TyList};

use crate::ir::{Body, Callee, ChoiceKind, Tag, u32_of};

/// The statically known callee of call `i` when its requirement context
/// needs no copying: a `Call` or driven `Await` with no providers. Its
/// argument record may still contain an omitted argument's `DefaultCall`.
#[must_use]
pub fn known_call(b: &Body, i: usize) -> Option<Callee> {
    if b.call_providers(i) != crate::ir::Providers::None {
        return None;
    }
    if b.tags[i] == Tag::DefaultCall {
        let [def, targs] = b.record(b.data[i][0]) else {
            return None;
        };
        return Some(Callee::Item {
            def: DefId::from_raw(*def),
            targs: TyList(*targs),
        });
    }
    if !b.tags[i].is_call() {
        return None;
    }
    b.callee(i)
}

/// What a trait call chosen through a bound runs once its receiver is
/// concrete: an impl item, or a compiler-supplied implementation, whose
/// word is the checker's (`1 +` the solver's `BuiltinImpl`, or 0 for one
/// the solver does not name, `hd_check` `choice_of`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chosen {
    Impl(DefId),
    Builtin(u32),
}

impl Chosen {
    /// The callee record's choice words.
    #[must_use]
    pub(crate) fn choice(self) -> (ChoiceKind, u32) {
        match self {
            Chosen::Impl(d) => (ChoiceKind::Impl, d.raw()),
            Chosen::Builtin(v) => (ChoiceKind::Builtin, v),
        }
    }
}

/// Chooses each `Bound` trait call of `k` again as what `pick` names for
/// its trait, receiver type and type arguments, as substitution may have
/// made them concrete: an impl call or a builtin call. A call `pick`
/// answers `None` for (an open receiver, a trait value) stays `Bound`.
/// One pass over the instructions. The calls whose choice changed.
pub fn rechoose(k: &mut Body, pick: &dyn Fn(DefId, Ty, TyList) -> Option<Chosen>) -> Vec<u32> {
    let mut changed = Vec::new();
    for i in 0..k.len() {
        let at = k.data[i][0] as usize;
        if k.tags[i].is_call()
            && let Some(Callee::TraitMethod {
                trait_,
                self_ty,
                targs,
                choice: (ChoiceKind::Bound, _),
                ..
            }) = k.callee(i)
            && let Some(chosen) = pick(trait_, self_ty, targs)
        {
            // `[len, 1, trait, method, self_ty, targs, kind, value]`.
            let (kind, value) = chosen.choice();
            if k.extra[at + 6] != kind as u32 || k.extra[at + 7] != value {
                changed.push(u32_of(i));
            }
            k.extra[at + 6] = kind as u32;
            k.extra[at + 7] = value;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use hd_base::NodeIdx;

    use super::*;
    use crate::ir::{BodyKind, Providers, TirBuilder, verify};

    const N: NodeIdx = NodeIdx::NONE;
    const T: Ty = Ty(1_000_001);

    /// A `Bound` call at a receiver substitution made concrete is chosen
    /// again as the impl or builtin `pick` names; one `pick` refuses stays
    /// a `Bound`.
    #[test]
    fn a_concrete_bound_call_is_chosen_again_as_an_impl_or_a_builtin() {
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let at = |self_ty| Callee::TraitMethod {
            trait_: DefId::from_raw(5),
            method: DefId::from_raw(6),
            self_ty,
            targs: TyList::EMPTY,
            choice: (ChoiceKind::Bound, 0),
        };
        let s = b.const_str("s");
        b.call(&at(Ty::STRING), &[s], Providers::None, Ty::VOID, N);
        b.call(&at(T), &[s], Providers::None, Ty::VOID, N);
        b.call(&at(Ty::I32), &[s], Providers::None, Ty::VOID, N);
        let root = b.close_block(blk, None, Ty::VOID, N);
        let mut b = b.finish(root).expect("verifies");
        rechoose(&mut b, &|_, t, _| match t {
            Ty::STRING => Some(Chosen::Impl(DefId::from_raw(7))),
            Ty::I32 => Some(Chosen::Builtin(3)),
            _ => None,
        });
        let choice = |i| match known_call(&b, i) {
            Some(Callee::TraitMethod { choice, .. }) => choice,
            c => panic!("{c:?}"),
        };
        assert_eq!(choice(0), (ChoiceKind::Impl, 7));
        assert_eq!(choice(1), (ChoiceKind::Bound, 0));
        assert_eq!(choice(2), (ChoiceKind::Builtin, 3));
        assert_eq!(verify(&b), []);
    }
}
