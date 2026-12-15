//! Internal value mapping over an enum's logical tag (#3039).
//!
//! The record uses ordinary value words: the enum value first, then typed
//! u64 constants describing the plan. Existing value-slot remapping therefore
//! handles both the borrowed source and the local constant-pool entries.
//! Encoding/decoding costs O(table entries), or constant work for other plans.
use super::{Body, Ref, u32_of};
use hd_types::{Prim, Ty};

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum TagTest {
    Is(u32),
    Mask(u64),
    Below(u32),
    From(u32),
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum TagMap {
    One(u64),
    Two {
        test: TagTest,
        yes: u64,
        no: u64,
    },
    Line {
        c: u64,
        d: u64,
    },
    Bits {
        map: u64,
        w: u32,
    },
    /// One word per logical variant, in declaration order.
    Table(Vec<u64>),
}

impl TagMap {
    /// Decode a value record without assuming its length or constant kinds.
    #[must_use]
    pub fn decode(b: &Body, record: u32) -> Option<(u32, Self)> {
        Self::read(b, record, false)
    }

    /// Constant-work, nonallocating plan shape for pricing a checked body.
    /// A Table is represented by an EMPTY vector, not its actual entries;
    /// this preview must never be emitted or evaluated. Unlike decode, it
    /// does not validate each table entry. Non-table plans decode fully.
    #[must_use]
    pub fn preview(b: &Body, record: u32) -> Option<(u32, Self)> {
        Self::read(b, record, true)
    }

    fn read(b: &Body, record: u32, preview: bool) -> Option<(u32, Self)> {
        let start = (record as usize).checked_add(1)?;
        let end = start.checked_add(*b.extra.get(record as usize)? as usize)?;
        let words = b.extra.get(start..end)?;
        let (&source, words) = words.split_first()?;
        b.value_ty(source)?;
        let value = |word: u32| {
            let index = word.checked_sub(Ref::CONST_BIT)? as usize;
            let &(ty, bits) = b.consts.get(index)?;
            (ty == Ty::prim(Prim::U64)).then_some(bits)
        };
        let (&kind, args) = words.split_first()?;
        let plan = match (value(kind)?, args) {
            (0, &[v]) => Self::One(value(v)?),
            (1, &[test, payload, yes, no]) => {
                let payload = value(payload)?;
                let test = match value(test)? {
                    0 => TagTest::Is(u32::try_from(payload).ok()?),
                    1 => TagTest::Mask(payload),
                    2 => TagTest::Below(u32::try_from(payload).ok()?),
                    3 => TagTest::From(u32::try_from(payload).ok()?),
                    _ => return None,
                };
                Self::Two {
                    test,
                    yes: value(yes)?,
                    no: value(no)?,
                }
            }
            (2, &[c, d]) => Self::Line {
                c: value(c)?,
                d: value(d)?,
            },
            (3, &[map, width]) => {
                let w = u32::try_from(value(width)?).ok()?;
                if !w.is_power_of_two() || w > 32 {
                    return None;
                }
                Self::Bits {
                    map: value(map)?,
                    w,
                }
            }
            (4, entries) if preview && !entries.is_empty() => Self::Table(Vec::new()),
            (4, entries) if !entries.is_empty() => {
                Self::Table(entries.iter().map(|&w| value(w)).collect::<Option<_>>()?)
            }
            _ => return None,
        };
        Some((source, plan))
    }

    /// Evaluate a checked plan for one known logical variant in constant
    /// work. Tables read only the selected constant, never clone/scan entries.
    #[must_use]
    pub fn at_record(b: &Body, record: u32, variant: u32) -> Option<u64> {
        let (_, plan) = Self::preview(b, record)?;
        Some(match plan {
            Self::One(v) => v,
            Self::Two { test, yes, no } => {
                let holds = match test {
                    TagTest::Is(v) => variant == v,
                    TagTest::Mask(mask) => mask.checked_shr(variant)? & 1 != 0,
                    TagTest::Below(v) => variant < v,
                    TagTest::From(v) => variant >= v,
                };
                if holds { yes } else { no }
            }
            Self::Line { c, d } => c.wrapping_add(u64::from(variant).wrapping_mul(d)),
            Self::Bits { map, w } => {
                let shift = variant.checked_mul(w)?;
                map.checked_shr(shift)? & ((1u64 << w) - 1)
            }
            Self::Table(_) => {
                let length = *b.extra.get(record as usize)? as usize;
                let index = (variant as usize).checked_add(2)?;
                if index >= length {
                    return None;
                }
                let position = (record as usize).checked_add(1)?.checked_add(index)?;
                let word = *b.extra.get(position)?;
                let &(ty, bits) = b.consts.get(word.checked_sub(Ref::CONST_BIT)? as usize)?;
                if ty != Ty::prim(Prim::U64) {
                    return None;
                }
                bits
            }
        })
    }

    /// Return a record offset. Numeric fields are local constant references,
    /// never untyped metadata that an inliner might mistake for SSA rows.
    #[must_use]
    pub fn encode(&self, b: &mut Body, source: u32) -> u32 {
        let mut words = vec![source];
        let mut push = |bits| {
            let word = Ref::konst(u32_of(b.consts.len())).0;
            b.consts.push((Ty::prim(Prim::U64), bits));
            words.push(word);
        };
        match self {
            Self::One(v) => {
                push(0);
                push(*v);
            }
            Self::Two { test, yes, no } => {
                push(1);
                let (kind, payload) = match test {
                    TagTest::Is(v) => (0, u64::from(*v)),
                    TagTest::Mask(v) => (1, *v),
                    TagTest::Below(v) => (2, u64::from(*v)),
                    TagTest::From(v) => (3, u64::from(*v)),
                };
                push(kind);
                push(payload);
                push(*yes);
                push(*no);
            }
            Self::Line { c, d } => {
                push(2);
                push(*c);
                push(*d);
            }
            Self::Bits { map, w } => {
                push(3);
                push(*map);
                push(u64::from(*w));
            }
            Self::Table(entries) => {
                push(4);
                for &v in entries {
                    push(v);
                }
            }
        }
        let record = u32_of(b.extra.len());
        b.extra.push(u32_of(words.len()));
        b.extra.extend(words);
        record
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{
        BodyKind, IntrinsicOp, PrimOp, ReadMode, Tag, TirBuilder, Topology, local_flags,
    };
    use hd_base::{DefId, NodeIdx, Symbol};
    fn body() -> (Body, u32) {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let param = b.local(Ty::BOOL, Symbol::NONE, local_flags::PARAM, NodeIdx::NONE);
        let source = b.get(param, ReadMode::Copy, Ty::BOOL, NodeIdx::NONE);
        let root = b.close_block(root, None, Ty::VOID, NodeIdx::NONE);
        (b.finish(root, &[]).unwrap(), source.0)
    }
    #[test]
    fn all_plan_shapes_roundtrip_without_losing_integer_bits() {
        let (mut b, source) = body();
        let mut plans = vec![
            TagMap::One(u64::MAX),
            TagMap::Line { c: u64::MAX, d: 7 },
            TagMap::Bits {
                map: u64::MAX,
                w: 32,
            },
            TagMap::Table(vec![0, u64::MAX, 3]),
        ];
        for test in [
            TagTest::Is(u32::MAX),
            TagTest::Mask(u64::MAX),
            TagTest::Below(3),
            TagTest::From(5),
        ] {
            plans.push(TagMap::Two {
                test,
                yes: u64::MAX,
                no: 0,
            });
        }
        for plan in plans {
            let record = plan.encode(&mut b, source);
            assert_eq!(TagMap::decode(&b, record), Some((source, plan)));
        }
    }
    #[test]
    fn malformed_records_and_nonconstant_metadata_are_rejected() {
        let (mut b, source) = body();
        assert_eq!(TagMap::decode(&b, u32::MAX), None);
        let record = TagMap::One(7).encode(&mut b, source);
        b.extra[record as usize + 2] = source;
        assert_eq!(TagMap::decode(&b, record), None);
        for w in [0, 3, 64, 65] {
            let record = TagMap::Bits { map: 1, w }.encode(&mut b, source);
            assert_eq!(TagMap::decode(&b, record), None);
        }
    }
    #[test]
    fn splice_remaps_source_and_lends_it_without_consuming_the_enum() {
        use crate::own::{BatchInsert, insert_batch, operands};
        let (mut b, source) = body();
        let plan = TagMap::Table(vec![0, u64::MAX]);
        let record = plan.encode(&mut b, source);
        let zero = Ref::konst(u32_of(b.consts.len())).0;
        b.consts.push((Ty::prim(Prim::U64), 0));
        let args = u32_of(b.extra.len());
        b.extra.extend([2, zero, zero]);
        let root = b.sub_root[0];
        let topo = Topology::new(&b);
        let n = b.len();
        let edits = [
            BatchInsert {
                block: root,
                pos: 0,
                tag: Tag::Prim,
                data: [PrimOp::Eq as u32, args],
                ty: Ty::BOOL,
                syn: NodeIdx::NONE,
            },
            BatchInsert {
                block: root,
                pos: 1,
                tag: Tag::Intrinsic,
                data: [IntrinsicOp::TagMap as u32, record],
                ty: Ty::prim(Prim::U64),
                syn: NodeIdx::NONE,
            },
        ];
        let map = insert_batch(&mut b, &topo, &edits).unwrap();
        let at = map[n + 1] as usize;
        assert_eq!(
            TagMap::decode(&b, b.data[at][1]),
            Some((map[source as usize], plan))
        );
        let mut inputs = Vec::new();
        operands(&b, at, &mut inputs);
        assert_eq!(inputs.len(), 1);
        assert_eq!(inputs[0].value, map[source as usize]);
        assert_eq!(inputs[0].role, crate::ir::Role::Lend);
        assert!(crate::ir::verify_checked(&b).is_empty());
    }
    #[test]
    fn price_preview_reads_only_the_table_header() {
        let (mut b, source) = body();
        let record = TagMap::Table(vec![7; 1000]).encode(&mut b, source);
        assert_eq!(
            TagMap::preview(&b, record),
            Some((source, TagMap::Table(Vec::new())))
        );
        // Header preview deliberately does not inspect entries; full decode
        // remains the validating API even for malformed final metadata.
        let last = b.extra.len() - 1;
        b.extra[last] = source;
        assert_eq!(
            TagMap::preview(&b, record),
            Some((source, TagMap::Table(Vec::new())))
        );
        assert_eq!(TagMap::decode(&b, record), None);
    }
}
