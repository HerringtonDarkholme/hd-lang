//! A constant top-level binding's source, which the driver finds for the hd
//! optimizer (`selfhost/src/opt/static_data`).

use std::sync::Arc;

use hd_base::{DefId, Hash128, HashMap};
use hd_tir::ir::{Body, PlaceRoot, Tag};

/// A constant binding's source: its module's init body at its instance,
/// with its hash, and the value the binding's one store gives.
#[derive(Clone)]
pub struct Constant {
    pub body: Arc<Body>,
    pub hash: Hash128,
    pub value: u32,
}

/// The top-level bindings init body `body` stores once, whole, and
/// writes no other way: per binding, the value its store gives. One pass
/// over the body's instructions.
#[must_use]
pub fn stored_globals(body: &Body) -> HashMap<DefId, u32> {
    let mut stored: HashMap<DefId, Option<u32>> = HashMap::default();
    for i in 0..body.len() {
        let write = match body.tags[i] {
            Tag::Store => true,
            Tag::Ref => body.data[i][1] & hd_tir::ir::ref_word::MUT != 0,
            Tag::Read => body.data[i][1] == hd_tir::ir::ReadMode::Move as u32,
            _ => false,
        };
        if !write {
            continue;
        }
        let Some(place) = body.decode_place(body.data[i][0]) else {
            continue;
        };
        let PlaceRoot::Global(def, _) = place.root else {
            continue;
        };
        let whole = body.tags[i] == Tag::Store && place.proj.is_empty();
        stored
            .entry(def)
            .and_modify(|v| *v = None)
            .or_insert(whole.then_some(body.data[i][1]));
    }
    stored
        .into_iter()
        .filter_map(|(def, v)| Some((def, v?)))
        .collect()
}
