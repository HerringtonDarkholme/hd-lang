//! The calls that lend a local immutable reference: a `Ref` whose only
//! use, through same-value coercions, is one direct call, with nothing
//! between them that can change storage ([`Calls::lending`]). The effect
//! equations ([`super::EffectIndex::equation_in`]) keep each such
//! reference's write as an edge of its call, so a read-only callee
//! spares it.

use super::{OwnCx, Role, Tri, derive, operands};
use crate::ir::{Body, NONE, Proj, ReadMode, Root, Tag, ref_word, u32_of};

/// Immutable def-use census, shared across effect-summary queries.
pub(super) struct Calls {
    counts: Vec<u32>,
    last: Vec<u32>,
}

impl Calls {
    pub(super) fn new(b: &Body) -> Self {
        let mut counts = vec![0; b.len()];
        let mut last = vec![NONE; b.len()];
        let mut ops = Vec::new();
        for i in 0..b.len() {
            crate::ir::flow::charge(1);
            operands(b, i, &mut ops);
            for op in &ops {
                crate::ir::flow::charge(1);
                if op.role != Role::Dropped {
                    counts[op.value as usize] += 1;
                    last[op.value as usize] = u32_of(i);
                }
            }
        }
        Self { counts, last }
    }

    /// Structural loans with their policy-dependent consumer call. The effect
    /// equations retain this dependency instead of freezing an SCC's current
    /// optimistic call policy into the structural index.
    pub(super) fn lending(&self, b: &Body, cx: &dyn OwnCx) -> Vec<u32> {
        let calls = derive::local_lending_calls(b, cx, &self.counts, &self.last);
        let mut out = vec![NONE; b.len()];
        for block in 0..b.len() {
            crate::ir::flow::charge(1);
            if b.tags[block] != Tag::Block {
                continue;
            }
            let mut endpoint = NONE;
            for &word in b.record(b.data[block][0]).iter().rev() {
                crate::ir::flow::charge(1);
                let i = word as usize;
                match b.tags[i] {
                    Tag::Call => {
                        endpoint = if b.callee(i).is_some() { word } else { NONE };
                    }
                    Tag::Ref
                        if endpoint != NONE
                            && calls[i] == endpoint
                            && b.data[i][1] & ref_word::MUT == 0 =>
                    {
                        out[i] = endpoint;
                    }
                    // A read, scalar operation or same-value coercion cannot
                    // change the buffer. Pointer reads may move their target.
                    Tag::Read
                        if !cx.counted(b.ty[i])
                            && cx.holds_drop(b.ty[i]) == Tri::No
                            && b.data[i][1] != ReadMode::Move as u32
                            && !matches!(b.view(b.data[i][0]).root, Root::Ptr(_))
                            && !b
                                .view(b.data[i][0])
                                .steps(b)
                                .any(|step| matches!(step, Proj::Deref)) => {}
                    // A loan's statements change no buffer.
                    Tag::Prim | Tag::LoanBegin | Tag::LoanClose | Tag::OwnLoans => {}
                    Tag::Coerce if b.same_value_coercion(i) => {}
                    _ => endpoint = NONE,
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::Callee;
    use crate::ir::{BodyKind, Coercion, Place, PlaceRoot, Providers, TirBuilder, local_flags};
    use crate::own::WriteEffects;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_types::{Ty, TyList};
    use std::cell::Cell;

    const LOCAL_REF: Ty = Ty(1_000_004);
    struct Cx(Cell<bool>);
    crate::own::test_cx::own_cx!(
        Cx,
        [temporary_owner_name, parts],
        lent = [pass, pass_value, received, holds_coll],
        {
            fn counted(&self, ty: Ty) -> bool {
                ty == Ty::STRING
            }
            fn holds_drop(&self, ty: Ty) -> Tri {
                if ty == Ty::I32 { Tri::No } else { Tri::Maybe }
            }
            fn may_write(&self, c: &Callee) -> bool {
                self.0.get() || matches!(c, Callee::Item { def, .. } if *def == DefId::from_raw(9))
            }

            fn holds_ref(&self, ty: Ty) -> bool {
                ty == LOCAL_REF
            }
            fn suspending(&self, _: DefId) -> bool {
                false
            }
        }
    );
    fn call(b: &mut TirBuilder, def: u32, arg: &[crate::ir::Ref], ty: Ty) {
        b.call(
            &Callee::Item {
                def: DefId::from_raw(def),
                targs: TyList::EMPTY,
            },
            arg,
            Providers::None,
            ty,
            NodeIdx::from_raw(1),
        );
    }
    fn body(width: usize, depth: usize, control: usize) -> Result<(Body, Vec<usize>), String> {
        let n = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let block = b.open_block();
        let local = b.local(Ty::STRING, Symbol::NONE, local_flags::PARAM, n);
        let mut refs = Vec::new();
        for _ in 0..width {
            let place = b.place(&Place {
                root: PlaceRoot::Local(local),
                proj: vec![],
            });
            let mut r = b.emit(
                Tag::Ref,
                place,
                ref_word::LOCAL | if control == 1 { ref_word::MUT } else { 0 },
                LOCAL_REF,
                n,
            );
            refs.push(r.0 as usize);
            for _ in 0..depth {
                r = b.coerce(Coercion::Identity, NONE, r, LOCAL_REF, n);
            }
            if control == 4 {
                let changed = b.const_str("changed");
                b.set(local, changed, n);
            }
            if control == 7 {
                b.get(local, crate::ir::ReadMode::Copy, Ty::STRING, n);
            }
            if control == 6 {
                call(&mut b, 8, &[], Ty::VOID);
            }
            call(
                &mut b,
                if control == 5 { 9 } else { 8 },
                &[r],
                if control == 3 { LOCAL_REF } else { Ty::VOID },
            );
            if control == 2 {
                call(&mut b, 8, &[r], Ty::VOID);
            }
        }
        let root = b.close_block(block, None, Ty::VOID, n);
        Ok((b.finish(root, &[]).map_err(|e| format!("{e:?}"))?, refs))
    }
    #[test]
    fn integrated_effect_queries_count_linear_work_across_width_and_coercion_depth()
    -> Result<(), String> {
        for (width, depth) in [(1, 1), (1000, 1), (1, 20), (1000, 20)] {
            let (body, _) = body(width, depth, 0)?;
            let cx = Cx(Cell::new(false));
            let writes = |effects: &WriteEffects<'_>| {
                (effects.equation_in(&cx, &[], &[]))
                    .evaluate(|callee| cx.call_writes(callee))
                    .any()
            };
            let (effects, work) = crate::ir::flow::work::measure(|| {
                let effects = WriteEffects::new(&body);
                assert!(!writes(&effects));
                effects
            });
            assert!(
                work <= 16 * body.len() + body.local_ty.len(),
                "{width}x{depth}: {work}"
            );
            cx.0.set(true);
            assert!(
                writes(&effects),
                "cached index must not freeze callee effects"
            );
        }
        Ok(())
    }
}
