//! Items of real source, which the front stage resolves: these tests read
//! what it gives, through the codec that the driver reads it with.

use std::sync::Arc;

use hd_iface::{Export, Item, Items, Names};

/// The items and exports of a unit `app` of the one module `text`, which
/// reports nothing.
pub(super) fn resolve_in(names: Names<'_>, text: &str) -> (Vec<Item>, Vec<Export>) {
    let [_, items, diags, ..] = hd_testkit::stages::unit_columns(text);
    // No diagnostic, and the places of none.
    let diags = diags.expect("the stage gives the unit's diagnostics");
    assert!(diags.iter().all(|byte| *byte == 0), "{text}: {diags:?}");
    let items = items.expect("the stage gives the unit's items");
    hd_iface::decode_items(&names, &items).expect("the items read")
}

/// `items` as an interface holds them, of which none is decoded yet.
pub(super) fn held(names: &Names<'_>, items: &[Item]) -> Items {
    let bytes = hd_iface::encode_items(names, items, &[], &[]).expect("the items encode");
    let (held, _) = hd_iface::iface::decode_lazy(names, Arc::from(bytes)).expect("they read");
    held
}
