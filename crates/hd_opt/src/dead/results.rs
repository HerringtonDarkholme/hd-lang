//! An unused, no-drop join value is a dead PHI, not dead control flow.
//! LLVM's Local.cpp operand-release worklist drops the PHI while retaining
//! its predecessors. TIR keeps the same blocks, effects, suites and exits;
//! only their carried value operands stop being uses.
use super::{Sweep, charge, release_value};
use hd_tir::ir::{Body, NONE, Phase, Tag, buckets};
use hd_types::Ty;

#[cfg(test)]
mod tests;

pub(super) struct Index {
    from: Vec<u32>,
    breaks: Vec<u32>,
}
impl Index {
    pub fn new(b: &Body) -> Option<Self> {
        if b.phase != Phase::Checked
            || !b.exit_drops.is_empty()
            || !b.storage.is_empty()
            || !b.cancel.is_empty()
            || !b.exit_tree.is_empty()
            || !b.exits.is_empty()
            || !b.exit_empty.is_empty()
        {
            return None;
        }
        let (from, breaks) = buckets(b.len(), |i| {
            charge();
            if b.tags[i] == Tag::Break {
                b.label_inst[b.data[i][0] as usize]
            } else {
                NONE
            }
        });
        Some(Self { from, breaks })
    }

    /// The caller also keeps roots and values whose existing loan metadata
    /// demands them. Each block must have just this structural owner and no
    /// direct value/loan use; no shared control result is retyped underneath
    /// a different consumer. A loop continuation keeps its old contract.
    pub fn can_discard(
        b: &Body,
        d: &Sweep,
        i: usize,
        root: &[bool],
        drops: &dyn Fn(Ty) -> bool,
    ) -> bool {
        join(b, i)
            && !drops(b.ty[i])
            && blocks(b, i).iter().all(|&block| {
                charge();
                if block == NONE {
                    return true;
                }
                let k = block as usize;
                !root[k]
                    && !d.gone[k]
                    && d.block_users[k] == 1
                    && d.uses[k] == 0
                    && !d.loans.contains_key(&block)
                    && !d.continued[k]
            })
    }

    pub fn discard(&self, b: &mut Body, d: &mut Sweep, i: usize) -> bool {
        // Borrowing the row fields by index avoids cloning a wide arm list.
        let (start, count) = match b.tags[i] {
            Tag::Scope => (NONE as usize, 1),
            Tag::If => (b.data[i][1] as usize + 1, b.record(b.data[i][1]).len()),
            Tag::Match => (b.data[i][1] as usize + 2, b.record(b.data[i][1]).len() - 1),
            // Other instructions have no join-result contract to discard.
            _ => return false,
        };
        for k in 0..count {
            charge();
            let block = if start == NONE as usize {
                b.data[i][0]
            } else {
                b.extra[start + k]
            };
            if block == NONE || b.ty[block as usize] == Ty::NEVER {
                continue;
            }
            let block = block as usize;
            let tail = std::mem::replace(&mut b.data[block][1], NONE);
            release_value(tail, d);
            for &exit in &self.breaks[self.from[block] as usize..self.from[block + 1] as usize] {
                charge();
                let exit = exit as usize;
                // An earlier whole-scope deletion already released its words.
                if d.gone[exit] {
                    continue;
                }
                let old = std::mem::replace(&mut b.data[exit][1], NONE);
                release_value(old, d);
            }
            b.ty[block] = Ty::VOID;
        }
        b.ty[i] = Ty::VOID;
        true
    }
}

pub(super) fn join(b: &Body, i: usize) -> bool {
    matches!(b.tags[i], Tag::Scope | Tag::If | Tag::Match)
        && !matches!(b.ty[i], Ty::VOID | Ty::NEVER | Ty::POISON)
}
fn blocks(b: &Body, i: usize) -> &[u32] {
    match b.tags[i] {
        Tag::Scope => std::slice::from_ref(&b.data[i][0]),
        Tag::If => b.record(b.data[i][1]),
        Tag::Match => &b.record(b.data[i][1])[1..],
        _ => &[],
    }
}
