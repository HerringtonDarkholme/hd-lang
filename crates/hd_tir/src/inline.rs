//! What a call runs: the callee its record names. The inliner and the choice
//! of a trait call at a closed receiver are hd's (`selfhost/src/inline`,
//! `selfhost/src/tir/rechoose.hd`).

use hd_base::DefId;
use hd_types::TyList;

use crate::ir::{Body, Callee, Tag};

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
