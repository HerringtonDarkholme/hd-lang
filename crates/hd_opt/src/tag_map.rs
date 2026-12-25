//! Constant-result enum matches before inline pricing (#3039, #3024).
//!
//! As in LLVM `SimplifyCFG`'s `SwitchToLookupTable`, sink identical destinations
//! first, then choose a constant, select, linear map, bitmap or dense table.
//! TIR maps logical variant numbers: representation (including a niche) is
//! the emitter's concern. A sparse decision never expands to a table larger
//! than a constant times its cases. The decision's reads stay in order.
//!
//! Cost: one topology, disjoint decision chains and arm statements, one
//! parent-list rewrite and one reorder. Expected linear time in rows and
//! operand words. No recursion. Nested matches disqualify an outer arm.

use hd_base::HashSet;
use hd_tir::ir::{
    Body, IntrinsicOp, NONE, Nest, Ref, Tag, TagMap as Plan, TagTest as Tag2, Topology, u32_of,
};
use hd_types::{Prim, Ty};

struct Fold {
    at: usize,
    head: u32,
    pre: Vec<u32>,
    subject: u32,
    output: Ty,
    store: Option<u32>,
    map: Plan,
}

/// Fold closed constant matches. The variant count is the logical domain,
/// even when the layout stores the discriminator in the payload.
///
/// # Errors
/// An instruction surviving a fold referenced a removed arm.
pub fn run(b: &mut Body, variants: &dyn Fn(Ty) -> Option<usize>) -> Result<bool, String> {
    if !b.tags.contains(&Tag::Match) || b.tags.iter().any(|tag| tag.is_await()) {
        return Ok(false);
    }
    let topo = Topology::new(b);
    let mut folds: Vec<_> = b
        .tags
        .iter()
        .enumerate()
        .filter(|(_, t)| **t == Tag::Match)
        .filter_map(|(at, _)| analyze(b, &topo, at, variants, true))
        .collect();
    if folds.is_empty() {
        return Ok(false);
    }
    let nest = Nest::new(b, &topo);
    // Detached blocks can still have a parent in Topology. They have
    // no preorder interval and are outside the executable region.
    folds.retain(|fold| nest.entry(u32_of(fold.at)) != NONE);
    if folds.is_empty() {
        return Ok(false);
    }
    let mut gone = vec![false; b.len()];
    let mut touched = vec![false; b.len()];
    let mut insert = vec![Vec::new(); b.len()];
    for Fold {
        at,
        head,
        mut pre,
        subject,
        output,
        store,
        map,
    } in folds
    {
        let entry = nest.entry(u32_of(at)) as usize;
        let end = nest.exit(u32_of(at)) as usize;
        for &r in &nest.preorder()[entry + 1..=end] {
            gone[r as usize] = true;
        }
        let value = if let Some(place) = store {
            b.tags[at] = Tag::Store;
            b.data[at] = [place, head];
            pre.push(head);
            head as usize
        } else {
            at
        };
        for &r in &pre {
            gone[r as usize] = false;
        }
        insert[at] = pre;
        touched[topo.blk[at] as usize] = true;
        b.tags[value] = Tag::Intrinsic;
        b.ty[value] = output;
        b.data[value] = [IntrinsicOp::TagMap as u32, map.encode(b, subject)];
    }
    for (i, changed) in touched.into_iter().enumerate() {
        if !changed {
            continue;
        }
        let mut members = Vec::new();
        for &r in b.record(b.data[i][0]) {
            members.extend_from_slice(&insert[r as usize]);
            if !gone[r as usize] {
                members.push(r);
            }
        }
        b.data[i][0] = b.push_record(&members);
    }
    let order: Vec<_> = gone
        .iter()
        .enumerate()
        .filter(|(_, dead)| !**dead)
        .map(|(i, _)| u32_of(i))
        .collect();
    hd_tir::own::reorder(b, &order, &mut Vec::new())?;
    Ok(true)
}

fn items(b: &Body, topo: &Topology, block: u32) -> Option<Vec<u32>> {
    let i = block as usize;
    if block == NONE || b.tags[i] != Tag::Block || topo.label_of[i] != NONE {
        return None;
    }
    Some(
        b.record(b.data[i][0])
            .iter()
            .copied()
            .filter(|&r| b.tags[r as usize] != Tag::Block)
            .collect(),
    )
}

fn sole(b: &Body, topo: &Topology, block: u32) -> Option<u32> {
    let [row] = *items(b, topo, block)?.as_slice() else {
        return None;
    };
    let tail = b.data[block as usize][1];
    (tail == NONE || tail == row).then_some(row)
}

fn arm(b: &Body, topo: &Topology, blk: u32) -> Option<(Option<u32>, Ty, u64)> {
    let list = items(b, topo, blk)?;
    let tail = b.data[blk as usize][1];
    let (dest, value) = match list.as_slice() {
        [] => (None, tail),
        &[r] if tail == NONE || tail == r => {
            let i = r as usize;
            let (local, true) = b.stored_local(i)? else {
                return None;
            };
            (Some(local.raw()), b.data[i][1])
        }
        _ => return None,
    };
    if value == NONE || Ref(value).as_inst().is_some() {
        return None;
    }
    let &(ty, bits) = b.consts.get((value & !Ref::CONST_BIT) as usize)?;
    Some((dest, ty, bits))
}

thread_local! {
    static PLANS: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Counts, on this thread while `run` runs, what planning constant
/// matches visits: each arm and each case once, and each of the enum's
/// variants a plan's table covers (#3125).
pub fn count_plans<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&PLANS, run)
}

fn charge(n: usize) {
    hd_base::work::tally(&PLANS, n);
}

/// A value match left in place for ownership. Reuse its decision reads
/// and the same lookup plan at emission, when the loan and drop order
/// are fixed. A store needs an actual TIR rewrite, so it stays as written.
/// Cost is linear in this match's decision and arms, using the emitter's
/// existing topology. No body-wide scan per query.
pub fn at_emission(
    b: &Body,
    topo: &Topology,
    at: usize,
    variants: &dyn Fn(Ty) -> Option<usize>,
) -> Option<(Vec<u32>, u32, Plan)> {
    if b.tags.get(at) != Some(&Tag::Match) || b.ty[at] == Ty::VOID {
        return None;
    }
    let fold = analyze(b, topo, at, variants, false)?;
    Some((fold.pre, fold.subject, fold.map))
}

fn analyze(
    b: &Body,
    topo: &Topology,
    at: usize,
    variants: &dyn Fn(Ty) -> Option<usize>,
    moving: bool,
) -> Option<Fold> {
    if topo.blk[at] == NONE || topo.label_of[at] != NONE {
        return None;
    }
    let (&decision, arms) = b.record(b.data[at][1]).split_first()?;
    if arms.len() < 2 {
        return None;
    }
    let mut pre = items(b, topo, decision)?;
    let head = pre.pop()?;
    let tail = b.data[decision as usize][1];
    if (tail != NONE && tail != head)
        || b.tags[head as usize] != Tag::SwitchTag
        || pre.iter().any(|&i| b.tags[i as usize] != Tag::Read)
    {
        return None;
    }
    let subject = b.data[head as usize][0];
    // A Match keeps a temporary that owns a borrowed scrutinee alive
    // through its decision (pkg.own.insert.decides). A scalar map has no
    // such region. Keep the original decision if removing its boundary
    // could separate a projected read from its owner, including reads
    // of intermediate columns that would move into the parent.
    let temporary = |word| {
        Ref(word).as_inst().is_some_and(|r| {
            let i = r.0 as usize;
            b.tags[i] == Tag::Read && b.view(b.data[i][0]).value().is_some()
        })
    };
    if moving
        && (temporary(b.data[at][0]) || temporary(subject) || pre.iter().copied().any(temporary))
    {
        return None;
    }
    let mut values = Vec::with_capacity(arms.len());
    let (dest, output, _) = arm(b, topo, arms[0])?;
    let prim = Prim::ALL.into_iter().find(|&p| Ty::prim(p) == output)?;
    if !prim.is_integer() && !matches!(prim, Prim::Bool | Prim::Char) {
        return None;
    }
    let wide = matches!(prim, Prim::I64 | Prim::U64);
    let store = if let Some(l) = dest {
        if b.ty[at] != Ty::VOID || b.local_ty[l as usize] != output {
            return None;
        }
        Some(hd_tir::ir::place::BARE_LOCAL | l)
    } else {
        if b.ty[at] != output {
            return None;
        }
        None
    };
    charge(arms.len());
    for &blk in arms {
        let (place, ty, bits) = arm(b, topo, blk)?;
        if place != dest || ty != output {
            return None;
        }
        values.push(if wide {
            bits
        } else {
            bits & u64::from(u32::MAX)
        });
    }
    let target = |i: usize| {
        if b.tags[i] != Tag::ToArm {
            return None;
        }
        values.get(b.data[i][0] as usize).copied()
    };
    let mut cases = Vec::new();
    let mut seen = HashSet::default();
    let mut cur = head as usize;
    let rest = loop {
        let (&other, pairs) = b.record(b.data[cur][1]).split_last()?;
        for &[case, blk] in pairs.as_chunks::<2>().0 {
            charge(1);
            if !seen.insert(case) {
                return None;
            }
            cases.push((case, target(sole(b, topo, blk)? as usize)?));
        }
        if other == NONE {
            break None;
        }
        let next = sole(b, topo, other)? as usize;
        match b.tags[next] {
            Tag::SwitchTag if b.data[next][0] == subject => cur = next,
            Tag::Unreachable => break None,
            _ => break Some(target(next)?),
        }
    };
    let tags = variants(b.value_ty(subject)?)?;
    let map = plan(&cases, rest, tags, wide)?;
    Some(Fold {
        at,
        head,
        pre,
        subject,
        output,
        store,
        map,
    })
}
/// The plan for cases `by_case` (each a variant and its arm's value),
/// the default arm's value `rest`, over an enum of `tags` variants using the logical variant index.
fn plan(by_case: &[(u32, u64)], rest: Option<u64>, tags: usize, wide: bool) -> Option<Plan> {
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
            let table = table(by_case, rest, tags)?;
            if tags > 64 {
                return Some(lookup(table));
            }
            Some(Plan::Two {
                test: tag_set(&table, yes, no),
                yes,
                no,
            })
        }
        _ => {
            let table = table(by_case, rest, tags)?;
            line(&table, wide)
                .or_else(|| bits(&table))
                .or_else(|| Some(lookup(table)))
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
/// for a sparse decision wider than a machine word.
fn table(by_case: &[(u32, u64)], rest: Option<u64>, tags: usize) -> Option<Vec<Option<u64>>> {
    if tags > 64 && tags > by_case.len().saturating_mul(2) {
        return None;
    }
    charge(tags);
    let mut table = vec![rest; tags];
    for &(case, v) in by_case {
        *table.get_mut(usize::try_from(case).ok()?)? = Some(v);
    }
    Some(table)
}

/// `c + tag * d` through every named tag's value, wrapping at `word`.
/// The first two named tags give the slope; every tag is then checked
/// against the line, so a slope that does not divide evenly is no line.
fn line(table: &[Option<u64>], wide: bool) -> Option<Plan> {
    let mask = if wide { u64::MAX } else { u64::from(u32::MAX) };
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

fn lookup(table: Vec<Option<u64>>) -> Plan {
    Plan::Table(table.into_iter().map(Option::unwrap_or_default).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{BodyKind, ReadMode, TirBuilder, verify_checked};
    const AT: NodeIdx = NodeIdx::NONE;

    #[test]
    fn packed_and_wide_non_linear_maps_use_logical_indices() {
        assert!(matches!(
            plan(&[(0, 4), (1, 7), (2, 1)], None, 3, false),
            Some(Plan::Bits { .. })
        ));
        let values = vec![0, 123_456, 6, 90012, 124, 7];
        let cases: Vec<_> = (0u32..).zip(values.iter().copied()).collect();
        assert_eq!(plan(&cases, None, 6, false), Some(Plan::Table(values)));
        assert_eq!(plan(&cases, Some(7), 1_000_000, false), None);
        assert_eq!(
            plan(&[(2, 5), (0, 1), (1, 3)], None, 3, true),
            Some(Plan::Line { c: 1, d: 2 })
        );
    }

    fn example(stores: bool, split: bool, width: u32) -> Body {
        decision(stores, split, width, false)
    }

    fn decision(stores: bool, split: bool, width: u32, borrowed: bool) -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let ty = Ty::prim(Prim::Usize);
        let root = b.open_block();
        let dst = b.local(ty, Symbol::NONE, 0, AT);
        let other = b.local(ty, Symbol::NONE, 0, AT);
        let value = b.const_value(ty, 0);
        let value = if borrowed {
            use hd_tir::ir::{Place, PlaceRoot, Proj};
            let local = b.place(&Place::local(dst));
            let owner = b.emit(Tag::Ref, local, 0, ty, AT);
            let place = b.place(&Place {
                root: PlaceRoot::Value(owner),
                proj: vec![Proj::Deref],
            });
            b.emit(Tag::Read, place, ReadMode::Copy as u32, ty, AT)
        } else {
            value
        };
        let mut arms = Vec::new();
        for k in 0..width {
            let arm = b.open_block();
            let y = b.const_value(ty, u64::from(k));
            if stores {
                b.set(if split && k == 1 { other } else { dst }, y, AT);
            }
            arms.push(b.close_block(
                arm,
                (!stores).then_some(y),
                if stores { Ty::VOID } else { ty },
                AT,
            ));
        }
        let decision = b.open_block();
        let mut cases = Vec::new();
        for k in 0..width {
            let go = b.open_block();
            b.emit(Tag::ToArm, k, NONE, Ty::NEVER, AT);
            let go = b.close_block(go, None, Ty::NEVER, AT);
            cases.extend([k, go.0]);
        }
        cases.push(NONE);
        let record = b.words_record(&cases);
        b.emit(Tag::SwitchTag, value.0, record, Ty::VOID, AT);
        let decision = b.close_block(decision, None, Ty::NEVER, AT);
        arms.insert(0, decision);
        let record = b.refs_record(&arms);
        let result = b.emit(
            Tag::Match,
            value.0,
            record,
            if stores { Ty::VOID } else { ty },
            AT,
        );
        let result = if stores {
            b.get(dst, ReadMode::Copy, ty, AT)
        } else {
            result
        };
        let root = b.close_block(root, Some(result), ty, AT);
        b.finish(root, &[]).expect("match fixture")
    }

    #[test]
    fn projected_scrutinee_keeps_its_temporary_alive_through_the_decision() -> Result<(), String> {
        for stores in [true, false] {
            let mut b = decision(stores, false, 3, true);
            assert!(verify_checked(&b).is_empty());
            assert!(!run(&mut b, &|_| Some(3))?);
            let at = b
                .tags
                .iter()
                .position(|&t| t == Tag::Match)
                .expect("decision");
            let late = at_emission(&b, &Topology::new(&b), at, &|_| Some(3));
            assert_eq!(late.is_some(), !stores);
            if let Some((pre, subject, plan)) = late {
                assert!(pre.is_empty());
                assert_eq!(subject, b.data[at][0]);
                assert_eq!(plan, Plan::Line { c: 0, d: 1 });
            }
        }
        Ok(())
    }

    #[test]
    fn direct_values_and_same_destination_stores_collapse_before_pricing() -> Result<(), String> {
        for stores in [true, false] {
            for width in [3, 100, 1000] {
                let mut b = example(stores, false, width);
                assert!(run(&mut b, &|_| Some(width as usize))?);
                assert!(verify_checked(&b).is_empty());
                let row = b
                    .tags
                    .iter()
                    .position(|&t| t == Tag::Intrinsic)
                    .expect("lookup");
                let (_, plan) = Plan::decode(&b, b.data[row][1]).expect("mapping");
                assert_eq!(plan, Plan::Line { c: 0, d: 1 });
                assert_eq!(
                    b.tags.iter().filter(|&&t| t == Tag::Store).count(),
                    usize::from(stores)
                );
                assert!(!b.tags.contains(&Tag::Match));
            }
        }
        let mut b = example(true, true, 3);
        assert!(!run(&mut b, &|_| Some(3))?);
        Ok(())
    }
}
