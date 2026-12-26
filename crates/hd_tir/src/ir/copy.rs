//! The splice's renumbering of a body in place (#2132): every word that
//! names an instruction or a constant, found by the operand schema
//! ([`slots`]), and the side rows that name instructions ([`SideRows`]).
//!
//! Cost: one walk over the body's words, with each `extra` word mapped
//! once (a mark per word). The table is an O(1) lookup.

use hd_base::{LocalId, SliceSort as _};
use hd_types::Ty;

use super::{Body, LoanSlot, Loc, NONE, Pointers, Ref, Tag, place, slots, u32_of};

/// A copy's tables: what each kind of word becomes. The defaults keep a
/// word, so a renumbering names only its instruction table.
pub(crate) trait Remap {
    /// Instruction `w`'s copy; `None` when the copy leaves it out.
    fn inst(&self, w: u32) -> Option<u32>;
    /// Constant row `c`'s row in `out`, which may append it; `None` for
    /// a malformed constant.
    fn konst(&mut self, _out: &mut Body, c: u32) -> Option<u32> {
        Some(c)
    }
    fn local(&self, l: u32) -> Option<u32> {
        Some(l)
    }
}

impl Body {
    /// The instruction behind representation-preserving coercions of `a`.
    #[must_use]
    #[inline]
    pub fn direct_value(&self, a: u32) -> Option<usize> {
        let mut v = Ref(a).as_inst()?.0 as usize;
        while self.same_value_coercion(v) {
            v = Ref(self.data[v][0]).as_inst()?.0 as usize;
        }
        Some(v)
    }

    /// Appends a record of `words`; returns its length word's position.
    #[inline]
    pub fn push_record(&mut self, words: &[u32]) -> u32 {
        let at = u32_of(self.extra.len());
        self.extra.push(u32_of(words.len()));
        self.extra.extend_from_slice(words);
        at
    }
}

fn local(map: &dyn Remap, l: u32) -> Result<u32, String> {
    map.local(l)
        .ok_or_else(|| format!("local {l} outside its scope"))
}

/// The `extra` words a copy has mapped, from where its records start.
struct Done {
    base: usize,
    seen: Vec<bool>,
}

impl Done {
    /// Whether word `at` is mapped for the first time; marks it.
    fn first(&mut self, at: usize) -> bool {
        let k = at - self.base;
        if self.seen.len() <= k {
            self.seen.resize(k + 1, false);
        }
        !std::mem::replace(&mut self.seen[k], true)
    }
}

/// Maps every instruction and constant word of row `n` of `b`, each
/// `extra` word once; the error is a word `map` has no entry for.
fn map_slots(
    b: &mut Body,
    n: usize,
    map: &mut dyn Remap,
    done: &mut Done,
    locs: &mut Vec<(Loc, u32)>,
) -> Result<(), u32> {
    locs.clear();
    slots(b, n, |loc, w, _| locs.push((loc, w)));
    // A drop flag statement's path names its root value without using it
    // (`slots::layout`); a copy maps that name all the same.
    let word = b.data[n][0];
    if matches!(b.tags[n], Tag::FlagSet | Tag::FlagClear) && word & place::BARE_LOCAL == 0 {
        super::slots::place_words(b, word, |w, loc| locs.push((loc, w)));
    }
    for &(loc, w) in locs.iter() {
        if let Loc::Extra(p) = loc
            && !done.first(p as usize)
        {
            continue;
        }
        if w == NONE {
            continue;
        }
        let new = if w & Ref::CONST_BIT != 0 {
            Ref::CONST_BIT | map.konst(b, w & !Ref::CONST_BIT).ok_or(w)?
        } else {
            map.inst(w).ok_or(w)?
        };
        match loc {
            Loc::Data(d) => b.data[n][usize::from(d)] = new,
            Loc::Extra(p) => b.extra[p as usize] = new,
        }
    }
    Ok(())
}

/// Instruction tables for a renumbering in place: instruction `w` becomes
/// `new_of[w]` (`NONE`: deleted), constant `c` moves `konst` rows on.
pub(crate) struct Through<'a> {
    pub new_of: &'a [u32],
    pub konst: u32,
}

impl Remap for Through<'_> {
    fn inst(&self, w: u32) -> Option<u32> {
        self.new_of.get(w as usize).copied()
    }

    fn konst(&mut self, _: &mut Body, c: u32) -> Option<u32> {
        Some(c + self.konst)
    }
}

/// Renumbers `b` in place through `map`'s instructions and constants:
/// every operand word, each shared record's once, and every column that
/// names an instruction. A side row whose instruction `map` deletes goes
/// with it.
///
/// # Errors
/// An instruction word `map` has no entry for.
pub(crate) fn renumber(b: &mut Body, map: &mut Through<'_>) -> Result<(), String> {
    let mut done = Done {
        base: 0,
        seen: vec![false; b.extra.len()],
    };
    let mut locs = Vec::new();
    for i in 0..b.len() {
        map_slots(b, i, map, &mut done, &mut locs)
            .map_err(|w| format!("instruction operand %{w} out of range while splicing"))?;
    }
    let word = |w: u32| match w {
        NONE => NONE,
        w => map.inst(w).unwrap_or(w),
    };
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
    // Both words name instructions no edit deletes (a suspension point and
    // its cancel block), and the splice keeps their order.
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
    SideRows::take(b).copy(b, map)?;
    empty_rootless_subs(b);
    Ok(())
}

/// A sub-body whose root a deletion took went with the `Closure` that
/// made it, as a decided `match` drops its dead arm (#3033). It keeps its
/// id as an empty block with no parameters, as `pkg.inline.closures`
/// leaves a sub-body it does not keep, and
/// its parameter locals stop being parameters, so no pass meets a
/// rootless sub-body or places the dead closure's parameters. Cost: one pass over the sub-bodies.
fn empty_rootless_subs(b: &mut Body) {
    let mut none = NONE;
    for s in 1..b.sub_root.len() {
        if b.sub_root[s] != NONE {
            continue;
        }
        if none == NONE {
            none = b.push_record(&[]);
        }
        b.tags.push(Tag::Block);
        b.data.push([none, NONE]);
        b.ty.push(Ty::VOID);
        b.syn.push(hd_base::NodeIdx::NONE);
        if !b.anchors.is_empty() {
            b.anchors.push(NONE);
        }
        b.sub_root[s] = u32_of(b.len() - 1);
        // Its parameters are no one's: not the body's own either.
        b.clear_sub_params(s);
    }
}

/// Side rows that name instructions: `fallback`, `held_args`,
/// and `loan_slots`.
#[derive(Clone, Default)]
pub(crate) struct SideRows {
    pub borrowed: Vec<(LocalId, u32)>,
    pub fallback: Vec<[u32; 2]>,
    pub held: Vec<(u32, u32)>,
    pub loan_slots: Vec<LoanSlot>,
}

impl SideRows {
    /// `b`'s side rows, taken out of it.
    pub(crate) fn take(b: &mut Body) -> Self {
        Self {
            borrowed: std::mem::take(&mut b.inlined.borrowed),
            fallback: std::mem::take(&mut b.fallback),
            held: std::mem::take(&mut b.held_args),
            loan_slots: std::mem::take(&mut b.loan_slots),
        }
    }

    /// Appends the rows to `out`'s, mapped by `map`; a row whose
    /// instruction `map` leaves out is dropped.
    ///
    /// # Errors
    /// A local `map` has no copy for.
    pub(crate) fn copy(&self, out: &mut Body, map: &mut dyn Remap) -> Result<(), String> {
        for &(parameter, argument) in &self.borrowed {
            let parameter = if parameter.raw() == NONE {
                NONE
            } else {
                let Some(local) = map.local(parameter.raw()).filter(|&l| l != NONE) else {
                    continue;
                };
                local
            };
            let argument = if argument == NONE {
                NONE
            } else if argument & Ref::CONST_BIT != 0 {
                let Some(c) = map.konst(out, argument & !Ref::CONST_BIT) else {
                    continue;
                };
                Ref::CONST_BIT | c
            } else {
                let Some(argument) = map.inst(argument).filter(|&n| n != NONE) else {
                    continue;
                };
                argument
            };
            out.inlined
                .borrowed
                .push((LocalId::from_raw(parameter), argument));
        }
        let kept = |w: u32| map.inst(w).filter(|&n| n != NONE);
        for &[i, l] in &self.fallback {
            if let Some(n) = kept(i) {
                let l = if l == 0 { 0 } else { local(map, l - 1)? + 1 };
                out.fallback.push([n, l]);
            }
        }
        for &(call, arg) in &self.held {
            if let (Some(call), Some(arg)) = (kept(call), kept(arg)) {
                out.held_args.push((call, arg));
            }
        }
        for row in &self.loan_slots {
            if let Some(call) = kept(row.call) {
                out.loan_slots.push(LoanSlot {
                    call,
                    ..row.clone()
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BodyKind, Callee, Providers, TirBuilder};
    use hd_base::{DefId, NodeIdx};
    use hd_types::TyList;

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
        let mut b = b.finish(root, &[]).unwrap();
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
        renumber(
            &mut b,
            &mut Through {
                new_of: &new_of,
                konst: 0,
            },
        )
        .unwrap();
        assert_eq!(b.fallback, [[0, 0], [1, 0]]);
        assert_eq!(b.held_args, [(0, 0), (1, 1)]);
        assert_eq!(b.inlined.borrowed, [(direct, 0), (direct, 1)]);
    }
}
