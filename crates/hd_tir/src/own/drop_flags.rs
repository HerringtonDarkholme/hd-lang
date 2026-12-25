//! The values a body reads only in parts, which its emission names word by
//! word. The ownership stage makes the drop flags
//! (`selfhost/src/own/drop_flags.hd`).

use crate::ir::{Body, Tag, place};

/// Each value of `b` that the body reads only by parts, in `out` (one
/// per instruction): its every use is the root of a `Read` of a path of
/// fields and variant payloads in it, or a `SwitchTag` on its tag.
/// Nothing drops, releases or borrows such a value whole, so after a
/// `Read move` of one of its parts nothing reads that part again: the
/// move leaves no place for an `Empty` to clear, and the backend names the part's
/// words of the value instead of copying them. A nested tuple pattern's
/// columns are such values (`hd_check` `expand_tuple`), as Rust's MIR
/// moves each leaf out of one place (#2402), and so is a by-value count
/// shim's read of its parameter (`hd_layout::shims`, #2403). All false in
/// a body that suspends: a cancel block releases a value whole, reading
/// each part. O(instructions + operand words).
pub fn part_read_only(b: &Body, out: &mut Vec<bool>) {
    use crate::ir::{Proj, Ref, Word};
    out.clear();
    let suspends = b.tags.iter().any(|&t| t.is_await());
    out.resize(b.len(), !suspends);
    for i in (0..b.len()).filter(|_| !suspends) {
        // A part's place names no value but its root; a switch reads
        // only its scrutinee's tag.
        let a = b.data[i][0];
        let root = if b.tags[i] == Tag::SwitchTag {
            Some(a)
        } else {
            (b.tags[i] == Tag::Read && a & place::BARE_LOCAL == 0)
                .then(|| b.view(a))
                .filter(|p| {
                    !p.whole()
                        && p.steps(b)
                            .all(|s| matches!(s, Proj::Field(_) | Proj::Variant(_)))
                })
                .and_then(crate::ir::PlaceView::value)
        };
        crate::ir::slots(b, i, |_, v, word| {
            let member = b.tags[i] == Tag::Block && matches!(word, Word::Inst);
            if !member
                && !matches!(word, Word::Block)
                && root != Some(v)
                && Ref(v).as_inst().is_some()
                && let Some(x) = out.get_mut(v as usize)
            {
                *x = false;
            }
        });
    }
}
