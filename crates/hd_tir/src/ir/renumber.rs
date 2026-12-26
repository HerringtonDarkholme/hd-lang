//! The renumbering of a body in place (#2132) after instructions go: every
//! word that names an instruction, found by the operand schema ([`slots`]),
//! and the side rows that name instructions.
//!
//! Cost: one walk over the body's words, with each `extra` word mapped
//! once (a mark per word). The table is an O(1) lookup.

use hd_base::SliceSort as _;

use super::{Body, Loc, NONE, Pointers, Ref, Tag, place, slots};

/// Renumbers `b` in place: instruction `w` is now `new_of[w]` (`NONE`:
/// deleted), in every operand word, each shared record's once, and every
/// column that names an instruction. A side row whose instruction goes
/// goes with it. No sub-body's root may go.
///
/// # Errors
/// An instruction word past the table.
pub(crate) fn renumber(b: &mut Body, new_of: &[u32]) -> Result<(), String> {
    let mut done = vec![false; b.extra.len()];
    let mut locs = Vec::new();
    for i in 0..b.len() {
        locs.clear();
        slots(b, i, |loc, w, _| locs.push((loc, w)));
        // A drop flag statement's path names its root value without using
        // it (`slots::layout`); the name moves all the same.
        let word = b.data[i][0];
        if matches!(b.tags[i], Tag::FlagSet | Tag::FlagClear) && word & place::BARE_LOCAL == 0 {
            super::slots::place_words(b, word, |w, loc| locs.push((loc, w)));
        }
        for &(loc, w) in &locs {
            if let Loc::Extra(p) = loc
                && std::mem::replace(&mut done[p as usize], true)
            {
                continue;
            }
            // `NONE` has the constants' bit too.
            if w & Ref::CONST_BIT != 0 {
                continue;
            }
            let new = *new_of
                .get(w as usize)
                .ok_or_else(|| format!("instruction operand %{w} out of range"))?;
            match loc {
                Loc::Data(d) => b.data[i][usize::from(d)] = new,
                Loc::Extra(p) => b.extra[p as usize] = new,
            }
        }
    }
    let word = |w: u32| new_of.get(w as usize).copied().unwrap_or(w);
    for x in &mut b.label_inst {
        *x = word(*x);
    }
    for x in &mut b.sub_root {
        *x = word(*x);
    }
    for row in &mut b.forwarded_reads {
        *row = (word(row.0), word(row.1));
    }
    b.forwarded_reads
        .retain(|&(value, read)| value != NONE && read != NONE);
    // A renumbering keeps the instructions' order, so the rows stay sorted.
    for x in &mut b.tail_calls {
        *x = word(*x);
    }
    b.tail_calls.retain(|&x| x != NONE);
    // Both words name instructions that stay (a suspension point and its
    // cancel block), in order.
    for row in &mut b.cancel {
        *row = (word(row.0), word(row.1));
    }
    // An exit chain's node blocks are never deleted; a deleted `Return`
    // leaves no way out to enter one. The ways in stay sorted.
    for row in &mut b.exit_tree {
        row[1] = word(row[1]);
    }
    for row in &mut b.exits {
        row.0 = word(row.0);
    }
    b.exits.retain(|&(at, _)| at != NONE);
    b.exits.sort_stable();
    for row in &mut b.exit_empty {
        row.0 = word(row.0);
    }
    b.exit_empty.retain(|&(at, _)| at != NONE);
    b.exit_empty.sort_stable_by_key(|r| (r.0, r.1.raw()));
    // Its words name rows by distance; the ownership job finds them.
    b.pointers = Pointers::default();
    b.taken = Vec::new();
    // Moves a side row's word; whether the row stays.
    let moved = |w: &mut u32| {
        let stays = *w == NONE || word(*w) != NONE;
        *w = word(*w);
        stays
    };
    b.inlined.borrowed.retain_mut(|(_, arg)| moved(arg));
    b.fallback.retain_mut(|[at, _]| moved(at));
    b.held_args
        .retain_mut(|(call, arg)| moved(call) && moved(arg));
    b.loan_slots.retain_mut(|row| moved(&mut row.call));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BodyKind, Callee, Providers, TirBuilder, u32_of};
    use hd_base::{DefId, LocalId, NodeIdx};
    use hd_types::{Ty, TyList};

    /// A root block of three calls, with a fallback and a held-argument
    /// row naming each.
    fn calls() -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let callee = Callee::Item {
            def: DefId::from_raw(7),
            targs: TyList::EMPTY,
        };
        for _ in 0..3 {
            b.call(&callee, &[], Providers::None, Ty::VOID, NodeIdx::NONE);
        }
        let root = b.close_block(root, None, Ty::VOID, NodeIdx::NONE);
        let mut b = b.finish(root).unwrap();
        for i in 0..3 {
            b.fallback.push([i, 0]);
            b.held_args.push((i, i));
        }
        b
    }

    /// A renumbering moves every row that names a kept instruction and
    /// drops the rows of the one it deletes.
    #[test]
    fn renumbering_drops_the_side_rows_of_a_deleted_instruction() {
        let mut b = calls();
        let direct = LocalId::from_raw(NONE);
        b.inlined.borrowed = vec![(direct, 0), (direct, 1), (direct, 2)];
        let n = b.len();
        let mut new_of: Vec<u32> = (0..u32_of(n)).collect();
        new_of[1] = NONE;
        new_of[2] = 1;
        renumber(&mut b, &new_of).unwrap();
        assert_eq!(b.fallback, [[0, 0], [1, 0]]);
        assert_eq!(b.held_args, [(0, 0), (1, 1)]);
        assert_eq!(b.inlined.borrowed, [(direct, 0), (direct, 1)]);
    }
}
