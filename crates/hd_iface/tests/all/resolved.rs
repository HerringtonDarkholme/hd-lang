//! Items of real source, which the front stage resolves: these tests read
//! what it gives, through the codec that the driver reads it with.

use hd_iface::{Export, Item, Names};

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
