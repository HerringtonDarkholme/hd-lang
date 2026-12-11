//! A `match` that only picks a constant (#3024): every arm's block is a
//! constant integer and the decision is one switch on an enum value's
//! tag, each case going straight to an arm. Its value is computed from
//! the tag with no branch: the arms' blocks, the decision's `br_table`
//! or `br_if`, and the join of the arms' values all go.
//!
//! This is LLVM `SimplifyCFG`'s switch folding, in its order:
//! `trySwitchToSelect` (`initializeUniqueCases` with at most two
//! results, then `foldSwitchToSelect`), and `switchToLookupTable`'s
//! `SwitchReplacement` kinds, `SingleValueKind`, `LinearMapKind` and
//! `BitMapKind`:
//!
//! - **One value** for every tag is that constant.
//! - **Two values** are a `select` on whether the tag is in the first
//!   value's set: one variant's test when either set holds one variant,
//!   else a bit of a mask of that set (`(mask >> tag) & 1`), LLVM's
//!   `BitMapKind` with one-bit entries. A `bool` of 1 and 0 is the test
//!   itself: the emitter writes `if (result i32) 1 else 0`, which the
//!   peephole (`opt::fold`, rule 7) reduces to the test.
//! - **More values** are `c + tag * d` when they lie on a line in tag
//!   order (`LinearMapKind`), else a shift of a constant bitmap that
//!   holds every tag's value in `w` bits, when the tags times `w` fit
//!   64 bits (`BitMapKind`). A tag no case names takes the default arm's
//!   value; with no default, it is a value no program reads, as LLVM
//!   fills such entries with `undef`.
//!
//! hd differs from LLVM in two places. It folds in the backend, on the
//! match it emits, since TIR has no multiway value operator to fold into.
//! And it builds no `LookupTableKind`, an array in static data loaded at
//! the tag: a match of more values than a bitmap holds keeps its
//! `br_table`, which Cranelift and V8 lower to an indexed jump: one
//! load and one jump where the table would be one load.
//!
//! Only a decision of one switch qualifies: a guard, a nested enum's
//! switch, a payload read or a literal test keeps the branches, as does
//! a match in a suspending body (its arms resume), and an arm with any
//! statement or a value that is not a constant integer. Reads before the
//! switch (`match *r:`) are emitted as written.
//!
//! Cost: one pass over the decision's chain and the arms, and the table
//! over the tags only when the enum has at most 64 variants, so O(arms +
//! min(variants, 64)) per match, counted with the switch work
//! ([`crate::work::switches`]).

use hd_base::StageResult;
use hd_tir::ir::{IntrinsicOp, NONE, Tag};

use super::switch::Same;
use super::{Em, Instruction};
use crate::layout::{Enc, Is, Test};
use crate::module::Val;
use crate::op::Op as I;

/// The most variants a table over the tags covers: the bits of the
/// widest Wasm integer, the most a one-bit-per-tag mask holds.
const TABLE_TAGS: usize = 64;

/// What the value of a constant-arm match is, from the tag.
enum Plan {
    /// One value whatever the tag.
    One(u64),
    /// `yes` where the tag test holds, else `no`.
    Two { test: Tag2, yes: u64, no: u64 },
    /// `c + tag * d`, wrapping at the word.
    Line { c: u64, d: u64 },
    /// Bits `tag * w ..` of `map`, `w` bits wide.
    Bits { map: u64, w: u32 },
}

/// A test that the tag says a variant of a set.
enum Tag2 {
    /// The value is variant `v`.
    Is(u32),
    /// Bit `tag` of `mask` is set: the set of a direct tag.
    Mask(u64),
    /// The direct tag is below `k`: the set is the first `k` variants.
    Below(u32),
    /// The direct tag is at least `k`: the set is the variants from `k`.
    From(u32),
}

impl Em<'_, '_, '_> {
    /// Emits value `Match` `i` as its value computed from the tag
    /// ([`self`]); false, emitting nothing, when it does not qualify.
    pub(super) fn match_value(&mut self, i: u32) -> StageResult<bool> {
        let Some((pre, s, plan)) = self.match_plan(i)? else {
            return Ok(false);
        };
        let word = self.vals(self.ty(i))?[0];
        for k in pre {
            self.inst(k)?;
        }
        match plan {
            Plan::One(v) => self.word(word, v),
            Plan::Two { test, yes, no } => {
                // A `bool` of 1 and 0 is the test, which the peephole
                // folds; anything else is a `select`.
                let bool_like = word == Val::I32 && matches!((yes, no), (1, 0) | (0, 1));
                // A tag set's test is the `bool` itself: the plan puts
                // the set on the side of 1.
                if bool_like && !matches!(test, Tag2::Is(_)) {
                    self.tag_test(s, &test)?;
                    self.store(i)?;
                    return Ok(true);
                }
                if !bool_like {
                    self.word(word, yes);
                    self.word(word, no);
                }
                self.tag_test(s, &test)?;
                if bool_like {
                    self.f.op(I::If(wasm_encoder::BlockType::Result(
                        wasm_encoder::ValType::I32,
                    )));
                    self.f.i32(i32::from(yes == 1));
                    self.f.op(Instruction::Else);
                    self.f.i32(i32::from(no == 1));
                    self.f.op(Instruction::End);
                } else {
                    self.f.op(I::Select);
                }
            }
            Plan::Line { c, d } => {
                self.tag_cell(s)?;
                if word == Val::I64 {
                    self.f.op(I::I64ExtendI32U);
                }
                if d.is_power_of_two() {
                    if d != 1 {
                        self.word(word, u64::from(d.trailing_zeros()));
                        self.f.op(if word == Val::I64 {
                            I::I64Shl
                        } else {
                            I::I32Shl
                        });
                    }
                } else {
                    self.word(word, d);
                    self.f.op(if word == Val::I64 {
                        I::I64Mul
                    } else {
                        I::I32Mul
                    });
                }
                if c != 0 {
                    self.word(word, c);
                    self.f.op(if word == Val::I64 {
                        I::I64Add
                    } else {
                        I::I32Add
                    });
                }
            }
            Plan::Bits { map, w } => {
                self.tag_cell(s)?;
                if w > 1 {
                    self.f.u32(w.trailing_zeros());
                    self.f.op(I::I32Shl);
                }
                self.bit(map, w);
                if word == Val::I64 {
                    self.f.op(I::I64ExtendI32U);
                }
            }
        }
        self.store(i)?;
        Ok(true)
    }

    /// Pushes `v` as a constant of `word`'s type.
    fn word(&mut self, word: Val, v: u64) {
        if word == Val::I64 {
            self.f.op(I::I64Const(v.cast_signed()));
        } else {
            self.f.i32(super::low_u32(v).cast_signed());
        }
    }

    /// Over the shift on the stack: bits `shift .. shift + w` of `map`,
    /// `w` at most 32, as an `i32`. A map that fits 32 bits shifts as an
    /// `i32`.
    fn bit(&mut self, map: u64, w: u32) {
        if let Ok(narrow) = u32::try_from(map) {
            let at = self.f.local(Val::I32);
            self.f.set(at);
            self.f.i32(narrow.cast_signed());
            self.f.get(at);
            self.f.op(I::I32ShrU);
        } else {
            self.f.op(I::I64ExtendI32U);
            let at = self.f.local(Val::I64);
            self.f.set(at);
            self.f.op(I::I64Const(map.cast_signed()));
            self.f.get(at);
            self.f.op(I::I64ShrU);
            self.f.op(I::I32WrapI64);
        }
        if w < 32 {
            self.f.i32(((1u64 << w) - 1).try_into().unwrap_or(i32::MAX));
            self.f.op(I::I32And);
        }
    }

    /// Pushes whether enum value `s` is in the set `test` names: one
    /// variant's test, or a test of the direct tag, where a range is one
    /// comparison, as LLVM turns a switch's range into an `icmp`
    /// (`SimplifyCFG`'s `turnSwitchRangeIntoICmp`).
    fn tag_test(&mut self, s: u32, test: &Tag2) -> StageResult<()> {
        match *test {
            Tag2::Is(v) => return self.is_variant(s, v),
            Tag2::Mask(mask) => {
                self.tag_cell(s)?;
                self.bit(mask, 1);
            }
            Tag2::Below(k) => {
                self.tag_cell(s)?;
                self.f.i32(k.cast_signed());
                self.f.op(I::I32LtU);
            }
            Tag2::From(k) => {
                self.tag_cell(s)?;
                self.f.i32(k.cast_signed());
                self.f.op(I::I32GeU);
            }
        }
        Ok(())
    }

    /// Pushes enum value `s`'s direct tag cell.
    fn tag_cell(&mut self, s: u32) -> StageResult<()> {
        let flat = self.enum_flat(self.ty_of(s))?;
        // ruled out: a plan reads the tag only of an enum with a direct cell.
        let cell = flat.cell();
        assert!(cell.is_some_and(|c| c.enc == Enc::Direct));
        self.discr_cell(s, cell.as_slice()[0])
    }

    /// The reads before `Match` `i`'s switch, the switched value and the
    /// plan of its value, when it qualifies ([`self`]).
    fn match_plan(&self, i: u32) -> StageResult<Option<(Vec<u32>, u32, Plan)>> {
        let blocks = self.rec(self.b.data[i as usize][1]);
        let Some((&decision, arms)) = blocks.split_first() else {
            return Ok(None);
        };
        if arms.len() < 2
            || self.placed.contains_key(&i)
            || self.range(i).is_some()
            || self.range(decision).is_some()
            || self.topo.label_of[decision as usize] != NONE
        {
            return Ok(None);
        }
        let word = match self.vals(self.ty(i))?.as_slice() {
            [w @ (Val::I32 | Val::I64)] => *w,
            _ => return Ok(None),
        };
        // The decision: reads, then one switch whose every target goes
        // to an arm.
        let [list, tail] = self.b.data[decision as usize];
        let items = self.items(list);
        let Some((&head, pre)) = items.split_last() else {
            return Ok(None);
        };
        if tail != NONE && tail != head || self.b.tags[head as usize] != Tag::SwitchTag {
            return Ok(None);
        }
        let reads_only = pre.iter().all(|&k| match self.b.tags[k as usize] {
            Tag::Read => true,
            Tag::Intrinsic => {
                IntrinsicOp::from_u32(self.b.data[k as usize][0]) == Some(IntrinsicOp::Empty)
            }
            _ => false,
        });
        if !reads_only {
            return Ok(None);
        }
        // Each arm's constant, as its word.
        let mut values = Vec::with_capacity(arms.len());
        for &arm in arms {
            crate::work::switches(1);
            let Same::Const(ty, bits) = self.same(arm) else {
                return Ok(None);
            };
            if self.vals(ty)?.as_slice() != [word] {
                return Ok(None);
            }
            values.push(if word == Val::I64 {
                bits
            } else {
                u64::from(super::low_u32(bits))
            });
        }
        let s = self.b.data[head as usize][0];
        let Some((chain, other)) = self.switch_chain(head, s) else {
            return Ok(None);
        };
        let mut by_case: Vec<(u32, u64)> = Vec::with_capacity(chain.len());
        for &(case, blk, _) in &chain {
            crate::work::switches(1);
            let Some(arm) = self.sole_to_arm(blk) else {
                return Ok(None);
            };
            by_case.push((case, values[arm as usize]));
        }
        let rest = match other {
            None => None,
            Some((blk, _)) => match self.sole_to_arm(blk) {
                Some(arm) => Some(values[arm as usize]),
                None => return Ok(None),
            },
        };
        let flat = self.enum_flat(self.ty_of(s))?;
        let tags = flat.positions.len();
        let direct = flat.cell().is_some_and(|c| c.enc == Enc::Direct);
        let plan = plan(&by_case, rest, tags, direct, word);
        let plan = match plan {
            // An `Ordering` a comparison keeps as relation bits has no
            // tag to read: only its variant tests.
            Some(
                Plan::Line { .. }
                | Plan::Bits { .. }
                | Plan::Two {
                    test: Tag2::Mask(_) | Tag2::Below(_) | Tag2::From(_),
                    ..
                },
            ) if self.ordering_queries.contains_key(&s) => None,
            // A variant no value can be ([`Is::Never`]) has no test.
            Some(Plan::Two {
                test: Tag2::Is(v), ..
            }) if matches!(flat.test(v), Test::Read(_, Is::Never)) => None,
            p => p,
        };
        Ok(plan.map(|p| (pre.to_vec(), s, p)))
    }
}

/// The plan for cases `by_case` (each a variant and its arm's value),
/// the default arm's value `rest`, over an enum of `tags` variants whose
/// cell is the variant's index when `direct`, the values `word` wide.
fn plan(
    by_case: &[(u32, u64)],
    rest: Option<u64>,
    tags: usize,
    direct: bool,
    word: Val,
) -> Option<Plan> {
    // The distinct values, in order of first use, at most three kept.
    let mut distinct: Vec<u64> = Vec::with_capacity(3);
    for v in by_case.iter().map(|&(_, v)| v).chain(rest) {
        if !distinct.contains(&v) {
            distinct.push(v);
            if distinct.len() > 2 {
                break;
            }
        }
    }
    match distinct.as_slice() {
        [] => None,
        [v] => Some(Plan::One(*v)),
        &[yes, no] => {
            // The variants of `yes` and of `no`; a default stands for
            // every variant no case names.
            let named = |v: u64| by_case.iter().filter(move |c| c.1 == v).map(|c| c.0);
            let ones = |v: u64| named(v).count() == 1 && rest != Some(v);
            if ones(yes) {
                return Some(Plan::Two {
                    test: Tag2::Is(named(yes).next()?),
                    yes,
                    no,
                });
            }
            if ones(no) {
                return Some(Plan::Two {
                    test: Tag2::Is(named(no).next()?),
                    yes: no,
                    no: yes,
                });
            }
            // The set on the side of 1, so a `bool`'s test is the value.
            let (yes, no) = if (yes, no) == (0, 1) {
                (1, 0)
            } else {
                (yes, no)
            };
            let table = table(by_case, rest, tags, direct)?;
            Some(Plan::Two {
                test: tag_set(&table, yes, no),
                yes,
                no,
            })
        }
        _ => {
            let table = table(by_case, rest, tags, direct)?;
            line(&table, word).or_else(|| bits(&table))
        }
    }
}

/// The test that a tag's value in `table` is `yes`, not `no`: a range
/// of the tags where one holds every `yes` and no `no` (a tag of no
/// value goes either way), else a mask of the `yes` tags.
fn tag_set(table: &[Option<u64>], yes: u64, no: u64) -> Tag2 {
    let at = |v: u64| {
        table
            .iter()
            .zip(0u32..)
            .filter(move |&(&t, _)| t == Some(v))
            .map(|(_, k)| k)
    };
    let (Some(first_yes), Some(last_yes)) = (at(yes).next(), at(yes).last()) else {
        return Tag2::Mask(0);
    };
    let (Some(first_no), Some(last_no)) = (at(no).next(), at(no).last()) else {
        return Tag2::Mask(u64::MAX);
    };
    if last_yes < first_no {
        Tag2::Below(last_yes + 1)
    } else if last_no < first_yes {
        Tag2::From(first_yes)
    } else {
        Tag2::Mask(at(yes).fold(0u64, |m, k| m | 1 << k))
    }
}

/// Each tag's value, `None` for a tag no case or default names; `None`
/// past [`TABLE_TAGS`] tags or for a cell that is not the tag.
fn table(
    by_case: &[(u32, u64)],
    rest: Option<u64>,
    tags: usize,
    direct: bool,
) -> Option<Vec<Option<u64>>> {
    if !direct || tags > TABLE_TAGS {
        return None;
    }
    crate::work::switches(tags);
    let mut table = vec![rest; tags];
    for &(case, v) in by_case {
        *table.get_mut(usize::try_from(case).ok()?)? = Some(v);
    }
    Some(table)
}

/// `c + tag * d` through every named tag's value, wrapping at `word`.
/// The first two named tags give the slope; every tag is then checked
/// against the line, so a slope that does not divide evenly is no line.
fn line(table: &[Option<u64>], word: Val) -> Option<Plan> {
    let mask = if word == Val::I64 {
        u64::MAX
    } else {
        u64::from(u32::MAX)
    };
    let mut named = table
        .iter()
        .zip(0u64..)
        .filter_map(|(v, t)| v.map(|v| (t, v)));
    let (t0, v0) = named.next()?;
    let (t1, v1) = named.next()?;
    let dv = v1.wrapping_sub(v0) & mask;
    let dt = t1 - t0;
    if dv % dt != 0 {
        return None;
    }
    let d = dv / dt;
    let c = v0.wrapping_sub(t0.wrapping_mul(d)) & mask;
    let fits = table
        .iter()
        .zip(0u64..)
        .all(|(v, t)| v.is_none_or(|v| c.wrapping_add(t.wrapping_mul(d)) & mask == v));
    fits.then_some(Plan::Line { c, d })
}

/// Every tag's value in `w` bits of one 64-bit map, `w` the least power
/// of two that holds each value; `None` when the tags times `w` pass 64.
fn bits(table: &[Option<u64>]) -> Option<Plan> {
    let widest = table
        .iter()
        .flatten()
        .map(|v| 64 - v.leading_zeros())
        .max()?;
    let w = widest.max(1).next_power_of_two();
    if w > 32 || table.len() as u64 * u64::from(w) > 64 {
        return None;
    }
    let map = table
        .iter()
        .zip(0u32..)
        .fold(0u64, |m, (v, t)| m | v.unwrap_or(0) << (t * w));
    Some(Plan::Bits { map, w })
}
