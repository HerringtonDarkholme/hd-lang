//! Typed scalar list store-to-load forwarding. As Cranelift's alias
//! analysis does, seed a typed value after a store and invalidate it at
//! a possibly aliasing write. Logical places survive a copy-on-write buffer move.
//! Existing bounds proofs must already have cleared the forwarded read;
//! the successful store establishes its prefix's checks. Loan changes
//! invalidate that proof as well as memory writes.
//!
//! Cost: one dominator-preorder walk, amortized stack pops and hash lookups,
//! plus place words and existing dominance queries. No retry or recursion.

use super::super::dominated::{self, Index};
use super::super::places::{Defs, Key};
use super::super::{BodyFacts, Cx};
use hd_base::HashMap;
use hd_tir::ir::{Body, NONE, PlaceRoot, Proj, ReadMode, Tag, place, u32_of};
use hd_types::Ty;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Container {
    Place(Key),
    Value(u32),
}

type Access = (Container, u32, Index, Ty);

struct Versions {
    locals: Vec<u32>,
    roots_at: Vec<u32>,
    indexes_at: Vec<Option<Index>>,
}

/// A scalar element's logical container, unchanged root version and index.
fn access(
    b: &Body,
    defs: &Defs<'_>,
    blocked: &[bool],
    version: &Versions,
    i: usize,
) -> Option<Access> {
    let ty = match b.tags[i] {
        Tag::Read if b.data[i][1] == ReadMode::Copy as u32 => b.ty[i],
        Tag::Store => b.value_ty(b.data[i][1])?,
        _ => return None,
    };
    if !dominated::scalar(ty) {
        return None;
    }
    let mut p = b.decode_place(b.data[i][0])?;
    let k = p.proj.len().checked_sub(1)?;
    let Proj::Elem(ix) = p.proj.pop()? else {
        return None;
    };
    if b.tags[i] == Tag::Read && !b.elem_unchecked(i, k) {
        return None;
    }
    // Proj::Elem is a typed list-buffer step. Matching the stored/read Ty
    // above and in the key needs no second layout walk over its prefix.
    let (container, at) = match p.root {
        PlaceRoot::Value(v) if p.proj.is_empty() => (Container::Value(v.0), 0),
        _ => {
            let d = defs.place(&p, u32_of(i))?;
            let root = defs.local(d.key) as usize;
            if d.mem_at != NONE
                || blocked[root]
                || (d.root_at != u32_of(i)
                    && version.roots_at[d.root_at as usize] != version.locals[root])
            {
                return None;
            }
            (Container::Place(d.key), version.locals[root])
        }
    };
    let index = if ix.0 & hd_tir::ir::Ref::CONST_BIT != 0 {
        let (_, bits) = b
            .consts
            .get((ix.0 & !hd_tir::ir::Ref::CONST_BIT) as usize)?;
        Index::Constant(*bits)
    } else {
        version
            .indexes_at
            .get(ix.0 as usize)
            .copied()
            .flatten()
            .unwrap_or(Index::Value(ix.0))
    };
    Some((container, at, index, ty))
}

pub(super) fn run(b: &mut Body, cx: &dyn Cx) -> Result<(), String> {
    if !(0..b.len()).any(|i| {
        b.tags[i] == Tag::Store
            && b.decode_place(b.data[i][0])
                .is_some_and(|p| p.proj.iter().any(|s| matches!(s, Proj::Elem(_))))
    }) {
        return Ok(());
    }
    let f = BodyFacts::new(b);
    let stored = |sub, local| super::super::stored(b, sub, local);
    let defs = Defs::new(b, &f.topo, &f.nest, &f.sets, &stored, Some(cx));
    let mut blocked = dominated::captured(b);
    for &(_, local, _) in &b.storage {
        blocked[local.idx()] = true;
    }
    let index_blocked: Vec<_> = blocked
        .iter()
        .zip(&f.sets.referenced)
        .map(|(a, b)| *a || *b)
        .collect();
    let mut version = Versions {
        locals: vec![0; b.local_ty.len()],
        roots_at: vec![0; b.len()],
        indexes_at: vec![None; b.len()],
    };
    let mut generation = 0u32;
    let mut available: HashMap<Access, Vec<(u32, u32)>> = HashMap::default();
    let mut group_at = vec![NONE; b.len()];
    let mut groups: Vec<(u32, Vec<u32>)> = Vec::new();
    super::super::scans(f.nest.preorder().len());
    // cost: one body walk; each fact is pushed once and popped at most once.
    for &x in f.nest.preorder() {
        let i = x as usize;
        // A reference/index retains the version it READ, even when a later
        // consumer runs after the source local has been assigned again.
        if matches!(b.tags[i], Tag::Read | Tag::Ref | Tag::Store)
            && let Some(p) = b.decode_place(b.data[i][0])
            && let PlaceRoot::Local(local) = p.root
        {
            version.roots_at[i] = version.locals[local.idx()];
        }
        if b.tags[i] == Tag::Read
            && let Some(local) = b.local_read(i)
            && !index_blocked[local.idx()]
            && dominated::scalar(b.ty[i])
        {
            version.indexes_at[i] = Some(Index::Local(local.raw(), version.locals[local.idx()]));
        }
        let cell = |local| stored(f.topo.sub[i], local);
        let writes = f.lists(b, cx, &cell).writes_memory(i);
        if writes
            || (b.tags[i] == Tag::Read && b.data[i][1] == ReadMode::Move as u32)
            || matches!(
                b.tags[i],
                Tag::Loop | Tag::LoanBegin | Tag::LoanEnd | Tag::LoanClose | Tag::Call
            )
        {
            generation += 1;
        }
        if !f.awaits[f.topo.sub[i] as usize]
            && let Some(key) = access(b, &defs, &blocked, &version, i)
        {
            let stack = available.entry(key).or_default();
            while stack
                .last()
                .is_some_and(|&(_, leader)| !f.nest.dominates(&f.topo, leader, x))
            {
                stack.pop();
            }
            if b.tags[i] == Tag::Store {
                stack.push((generation, x));
            } else if let Some(&(at, leader)) = stack.last()
                && at == generation
            {
                let slot = &mut group_at[leader as usize];
                if *slot == NONE {
                    *slot = u32_of(groups.len());
                    groups.push((leader, Vec::new()));
                }
                groups[*slot as usize].1.push(x);
            }
        }
        if let Some((local, _)) = b.stored_local(i) {
            version.locals[local.idx()] += 1;
        } else if b.tags[i] == Tag::Read
            && b.data[i][1] == ReadMode::Move as u32
            && let Some(local) = b.local_read(i)
        {
            version.locals[local.idx()] += 1;
        }
    }
    let mut inserts = Vec::new();
    for (leader, reads) in groups {
        let i = leader as usize;
        let block = f.topo.blk[i];
        if block == NONE {
            continue;
        }
        let ty = b
            .value_ty(b.data[i][1])
            .ok_or("a scalar store lost its value type")?;
        let local = super::super::new_local(b, ty, cx.load_name(), b.syn[i]);
        inserts.push(hd_tir::own::BatchInsert {
            block,
            pos: f.topo.pos[i] + 1,
            tag: Tag::Store,
            data: [local | place::BARE_LOCAL, b.data[i][1]],
            ty: Ty::VOID,
            syn: b.syn[i],
        });
        for read in reads {
            b.data[read as usize] = [local | place::BARE_LOCAL, ReadMode::Copy as u32];
        }
    }
    if inserts.is_empty() {
        return Ok(());
    }
    hd_tir::own::insert_batch(b, &f.topo, &inserts).map(|_| ())
}

#[cfg(test)]
mod tests {
    mod regressions;
    use super::*;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{BodyKind, Callee, Place, Providers, TirBuilder, local_flags};
    const LIST: Ty = Ty(9000);
    const AT: NodeIdx = NodeIdx::NONE;

    struct Facts;
    impl Cx for Facts {
        fn list(&self, t: Ty) -> bool {
            t == LIST
        }
        fn tracked(&self, t: Ty) -> bool {
            t == LIST
        }
        fn elems_tracked(&self, _: Ty) -> bool {
            false
        }
        fn elem(&self, t: Ty) -> Option<Ty> {
            (t == LIST).then_some(Ty::I32)
        }
        fn length_name(&self) -> Symbol {
            Symbol::NONE
        }
        fn load_name(&self) -> Symbol {
            Symbol::NONE
        }
        fn tuple(&self, _: Ty) -> bool {
            false
        }
        fn ref_target(&self, ty: Ty) -> Option<(Ty, bool)> {
            match ty {
                Ty(9001) => Some((LIST, false)),
                Ty(9003) => Some((Ty(9002), false)),
                _ => None,
            }
        }
        fn field(&self, ty: Ty, field: u32) -> Option<Ty> {
            (ty == Ty(9002) && field == 0).then_some(LIST)
        }
        fn intrinsic(&self, _: &Callee) -> Option<String> {
            None
        }
        fn call_writes(&self, _: &Callee) -> bool {
            true
        }
    }

    fn case(width: usize, call: bool, checked: bool) -> Result<Body, String> {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let xs = b.local(LIST, Symbol::NONE, local_flags::PARAM, AT);
        let index = b.local(
            super::super::super::usize_ty(),
            Symbol::NONE,
            local_flags::PARAM,
            AT,
        );
        let value = b.local(Ty::I32, Symbol::NONE, local_flags::PARAM, AT);
        let mut reads = Vec::new();
        for _ in 0..width {
            let ix = b.get(index, super::super::super::usize_ty(), AT);
            let target = b.place(&Place {
                root: PlaceRoot::Local(xs),
                proj: vec![Proj::Elem(ix)],
            });
            let v = b.get(value, Ty::I32, AT);
            b.emit(Tag::Store, target, v.0, Ty::VOID, AT);
            if call {
                b.call(
                    &Callee::Item {
                        def: DefId::from_raw(8),
                        targs: hd_types::TyList::EMPTY,
                    },
                    &[],
                    Providers::None,
                    Ty::VOID,
                    AT,
                );
            }
            let ix = b.get(index, super::super::super::usize_ty(), AT);
            let target = b.place(&Place {
                root: PlaceRoot::Local(xs),
                proj: vec![Proj::Elem(ix)],
            });
            let read = b.emit(Tag::Read, target, ReadMode::Copy as u32, Ty::I32, AT);
            reads.push(read.0 as usize);
        }
        let root = b.close_block(root, None, Ty::VOID, AT);
        // These are post-ownership Copy reads; invariant22 is checked-only.
        let mut body = b
            .finish_tolerating(root, &[], &[22])
            .map_err(|e| format!("{e:?}"))?;
        if !checked {
            for read in reads {
                body.uncheck_elem(read, 0);
            }
        }
        Ok(body)
    }

    fn element_reads(b: &Body) -> usize {
        (0..b.len())
            .filter(|&i| {
                b.tags[i] == Tag::Read
                    && b.decode_place(b.data[i][0])
                        .is_some_and(|p| p.proj.iter().any(|s| matches!(s, Proj::Elem(_))))
            })
            .count()
    }

    fn structurally_valid(b: &Body) {
        // Copy reads are owned IR, so the checked-only invariant22 does not apply.
        let errors: Vec<_> = hd_tir::ir::verify_checked(b)
            .into_iter()
            .filter(|error| error.invariant != 22)
            .collect();
        assert_eq!(errors, []);
    }

    #[test]
    fn successful_stores_forward_only_after_existing_bounds_proofs() -> Result<(), String> {
        for (call, checked) in [(false, false), (true, false), (false, true)] {
            let mut b = case(4, call, checked)?;
            run(&mut b, &Facts)?;
            assert_eq!(element_reads(&b), if call || checked { 4 } else { 0 });
            structurally_valid(&b);
        }
        Ok(())
    }

    #[test]
    fn assigning_the_index_invalidates_its_stored_value_fact() -> Result<(), String> {
        let mut b = case(1, true, false)?;
        let at = b
            .tags
            .iter()
            .position(|tag| *tag == Tag::Call)
            .ok_or("missing intervening instruction")?;
        let constant = u32_of(b.consts.len());
        b.consts.push((super::super::super::usize_ty(), 0));
        b.tags[at] = Tag::Store;
        b.data[at] = [1 | place::BARE_LOCAL, hd_tir::ir::Ref::konst(constant).0];
        run(&mut b, &Facts)?;
        assert_eq!(element_reads(&b), 1);
        structurally_valid(&b);
        Ok(())
    }

    #[test]
    fn field_and_reference_prefixes_share_the_typed_place_proof() -> Result<(), String> {
        for (ty, prefix) in [
            (Ty(9001), vec![Proj::Deref]),
            (Ty(9002), vec![Proj::Field(0)]),
            (Ty(9003), vec![Proj::Deref, Proj::Field(0)]),
        ] {
            let mut b = case(1, false, false)?;
            b.local_ty[0] = ty;
            for i in 0..b.len() {
                if !matches!(b.tags[i], Tag::Store | Tag::Read) {
                    continue;
                }
                let Some(mut p) = b.decode_place(b.data[i][0]) else {
                    continue;
                };
                if !p.proj.iter().any(|s| matches!(s, Proj::Elem(_))) {
                    continue;
                }
                let mut proj = prefix.clone();
                proj.extend(p.proj);
                p.proj = proj;
                let words = p.words().ok_or("missing field/reference place")?;
                b.data[i][0] = b.push_record(&words);
                if b.tags[i] == Tag::Read {
                    b.uncheck_elem(i, prefix.len());
                }
            }
            run(&mut b, &Facts)?;
            assert_eq!(element_reads(&b), 0);
            structurally_valid(&b);
        }
        Ok(())
    }

    #[test]
    fn store_forwarding_counts_linear_work_at_two_widths() -> Result<(), String> {
        let mut work = Vec::new();
        for width in [100, 1000] {
            let mut b = case(width, false, false)?;
            let (result, count) = super::super::super::count_scans(|| run(&mut b, &Facts));
            result?;
            assert_eq!(element_reads(&b), 0);
            structurally_valid(&b);
            work.push(count);
        }
        assert!(work[1] <= 10 * work[0]);
        Ok(())
    }
}
