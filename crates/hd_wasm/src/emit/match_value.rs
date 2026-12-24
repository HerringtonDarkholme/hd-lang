//! Lower the optimizer's ordinary constant-match `TagMap` plan.
//!
//! Plan selection lives in `hd_opt`, following LLVM `SimplifyCFG`'s
//! `SwitchReplacement` (SingleValue/LinearMap/BitMap/LookupTable kinds).
//! See llvm/lib/Transforms/Utils/SimplifyCFG.cpp. Only representation and
//! static-data emission remain here. Logical variant indices select result
//! words from the table. `layout::read_discr` decodes niche layouts.
//! Emission is O(table entries) time/bytes, constant work for other plans.
//! Content-addressed `Module::static_bytes` and `Func::static_addr` preserve
//! static-data dependencies in separately cached units and link memos.

use super::{Em, Instruction};
use crate::layout::{Disc, Enc};
use crate::module::{Func, HEAP, Module, Val, mem};
use crate::op::Op as I;
use hd_base::StageResult;
use hd_tir::ir::{TagMap, TagTest};

impl Em<'_, '_, '_> {
    /// Emit the checked `TagMap` value selected before backend pricing.
    pub(super) fn tag_map(&mut self, i: u32) -> StageResult<()> {
        let (s, plan) = TagMap::decode(self.b, self.b.data[i as usize][1]).ok_or_else(|| {
            hd_base::NotImplemented::bug(hd_base::Stage::Emit, "invalid constant-match plan")
        })?;
        self.emit_map(i, s, plan)
    }

    /// Ownership may require a match to retain the temporary behind
    /// its decision. Lower the value here without changing that lifetime.
    pub(super) fn match_value(&mut self, i: u32) -> StageResult<bool> {
        if self.placed.contains_key(&i) || self.range(i).is_some() {
            return Ok(false);
        }
        let Some((pre, s, plan)) =
            hd_opt::tag_map::at_emission(self.b, &self.topo, i as usize, &|ty| {
                Some(self.variant_tys(ty).len())
            })
        else {
            return Ok(false);
        };
        let decision = self.b.record(self.b.data[i as usize][1])[0];
        if self.range(decision).is_some() {
            return Ok(false);
        }
        if self.ordering_queries.contains_key(&s)
            && !matches!(
                &plan,
                TagMap::One(_)
                    | TagMap::Two {
                        test: TagTest::Is(_),
                        ..
                    }
            )
        {
            return Ok(false);
        }
        if let TagMap::Two {
            test: TagTest::Is(v),
            ..
        } = &plan
            && matches!(
                self.enum_flat(self.ty_of(s))?.test(*v),
                crate::layout::Test::Read(_, crate::layout::Is::Never)
            )
        {
            return Ok(false);
        }
        for read in pre {
            self.inst(read)?;
        }
        self.emit_map(i, s, plan)?;
        Ok(true)
    }

    fn emit_map(&mut self, i: u32, s: u32, plan: TagMap) -> StageResult<()> {
        let word = self.vals(self.ty(i))?[0];
        match plan {
            TagMap::One(v) => self.word(word, v),
            TagMap::Two { test, yes, no } => {
                // A `bool` of 1 and 0 is the test, which the peephole
                // folds; anything else is a `select`.
                let bool_like = word == Val::I32 && matches!((yes, no), (1, 0) | (0, 1));
                // A tag set's test is the `bool` itself: the plan puts
                // the set on the side of 1.
                if bool_like && !matches!(test, TagTest::Is(_)) {
                    self.tag_test(s, &test)?;
                    if yes == 0 {
                        self.f.op(I::I32Eqz);
                    }
                    self.store(i)?;
                    return Ok(());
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
            TagMap::Line { c, d } => {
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
            TagMap::Table(values) => {
                self.tag_cell(s)?;
                emit_tag_table(self.m, &mut self.f, word, &values);
            }
            TagMap::Bits { map, w } => {
                self.tag_cell(s)?;
                if w > 1 {
                    self.f.u32(w.trailing_zeros());
                    self.f.op(I::I32Shl);
                }
                self.bit(s, map, w);
                if word == Val::I64 {
                    self.f.op(I::I64ExtendI32U);
                }
            }
        }
        self.store(i)?;
        Ok(())
    }

    /// Pushes `v` as a constant of `word`'s type.
    fn word(&mut self, word: Val, v: u64) {
        if word == Val::I64 {
            self.f.op(I::I64Const(v.cast_signed()));
        } else {
            self.f.i32(super::low_u32(v).cast_signed());
        }
    }

    /// Extract one packed entry. Wasm reduces shift counts modulo the
    /// word width, so even zero high entries count towards that width.
    fn bit(&mut self, subject: u32, map: u64, w: u32) {
        let count = self.variant_tys(self.ty_of(subject)).len();
        if count <= 32 / w as usize {
            let narrow = super::low_u32(map);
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
    fn tag_test(&mut self, s: u32, test: &TagTest) -> StageResult<()> {
        if self.ordering_queries.contains_key(&s)
            && let Some((variant, invert)) = ordering_relation(test)
        {
            self.is_variant(s, variant)?;
            if invert {
                self.f.op(I::I32Eqz);
            }
            return Ok(());
        }
        match *test {
            TagTest::Is(v) => return self.is_variant(s, v),
            TagTest::Mask(mask) => {
                self.tag_cell(s)?;
                self.bit(s, mask, 1);
            }
            TagTest::Below(k) => {
                self.tag_cell(s)?;
                self.f.i32(k.cast_signed());
                self.f.op(I::I32LtU);
            }
            TagTest::From(k) => {
                self.tag_cell(s)?;
                self.f.i32(k.cast_signed());
                self.f.op(I::I32GeU);
            }
        }
        Ok(())
    }

    /// Read the logical variant index, not the physical niche cell.
    fn tag_cell(&mut self, s: u32) -> StageResult<()> {
        let flat = self.enum_flat(self.ty_of(s))?;
        match flat.disc {
            Disc::One(tag) => self.f.u32(tag),
            Disc::Cell(cell) if matches!(cell.enc, Enc::Direct) => self.discr_cell(s, cell)?,
            Disc::Cell(cell) => {
                // Niche decoding may read the same discriminant more than once.
                let raw = self.f.local(cell.leaf.val);
                self.discr_cell(s, cell)?;
                self.f.set(raw);
                crate::layout::read_discr(&mut self.f, flat.disc, &|f, _| f.get(raw));
            }
        }
        Ok(())
    }
}

/// The logical index is on the stack. Each entry is an entire result word;
/// there are no sparse-address allocations and no uninitialized holes.
pub fn emit_tag_table(m: &mut Module, f: &mut Func, word: Val, values: &[u64]) {
    let bytes_per_word: u32 = if word == Val::I64 { 8 } else { 4 };
    let mut bytes = Vec::new();
    for &value in values {
        crate::work::switches(1);
        bytes.extend_from_slice(&value.to_le_bytes()[..bytes_per_word as usize]);
    }
    let at = m.static_bytes(&bytes, bytes_per_word);
    f.i32(if word == Val::I64 { 3 } else { 2 });
    f.op(I::I32Shl);
    // The index's byte offset, then the table's address.
    f.widen_addr();
    f.static_addr(at);
    f.addr(I::I32Add);
    f.op(if word == Val::I64 {
        I::I64Load(mem(HEAP, 0, 3))
    } else {
        I::I32Load(mem(HEAP, 0, 2))
    });
}

/// Represent a set of the three primitive comparison outcomes by one
/// queried relation and an optional complement. This is representation
/// lowering only: the optimizer already selected the `TagTest`.
pub(super) fn ordering_relation(test: &TagTest) -> Option<(u32, bool)> {
    match *test {
        TagTest::Is(v) if v < 3 => Some((v, false)),
        TagTest::Below(1) | TagTest::Mask(1) => Some((0, false)),
        TagTest::From(1) | TagTest::Mask(6) => Some((0, true)),
        TagTest::Below(2) | TagTest::Mask(3) => Some((2, true)),
        TagTest::From(2) | TagTest::Mask(4) => Some((2, false)),
        TagTest::Mask(2) => Some((1, false)),
        TagTest::Mask(5) => Some((1, true)),
        _ => None,
    }
}

#[cfg(feature = "testing")]
#[must_use]
pub fn tag_test_relation_for_testing(test: &TagTest) -> Option<(u32, bool)> {
    ordering_relation(test)
}
