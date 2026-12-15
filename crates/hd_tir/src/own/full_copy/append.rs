//! Infer append-only arguments within one call graph component. Like
//! LLVM `FunctionAttrs`' argument graph, start optimistically and remove a
//! property when a use contradicts it. A cycle preserves the property
//! only when *all* its uses, including outgoing edges, preserve it.
//!
//! The complement of "only appends" is a may-effect. Reuse the write
//! solver's argument substitution and delta queue for that complement.
//! At most 64 invalidations per function, one transfer per lost bit per
//! edge, O(functions + argument words + 64 * edges) time, linear space.
use crate::ir::{Body, Proj, Role, Tag, local_flags, local_words, ref_word, u32_of};
use crate::own::memory_effects::{Call, Equation, Origin, Transfer, Writes, solve};
use crate::own::operands;

/// Local obligations for one member. The driver discharges calls to
/// completed components and records edges to members of this one.
pub struct Append {
    eligible: u64,
    equation: Equation,
}

impl Append {
    #[must_use]
    pub fn new(eligible: u64) -> Self {
        Self {
            eligible,
            equation: Equation {
                direct: Writes::default(),
                calls: Vec::new(),
            },
        }
    }

    /// A read, escape or unknown use of a candidate.
    pub fn observe(&mut self, parameter: u32) {
        if parameter < 64 {
            self.equation.direct.join(Writes::parameter(parameter));
        }
    }

    /// Each slot names the caller parameter passed unchanged to this
    /// callee position, or None for an unrelated argument. A missing
    /// proof beyond the mask's width cannot justify forwarding.
    pub fn call(&mut self, callee: usize, arguments: &[Option<u32>]) {
        let mut roots = Vec::new();
        for (i, &parameter) in arguments.iter().enumerate() {
            if i < 64 {
                roots.push(
                    parameter
                        .filter(|&p| p < 64)
                        .map_or(Origin::Private, Origin::Parameter),
                );
            } else if let Some(p) = parameter {
                self.observe(p);
            }
        }
        self.equation.calls.push(Call {
            callee,
            transfer: Transfer::Arguments(roots),
        });
    }

    /// Use dense callee ordinals from the enclosing SCC. Ineligible
    /// positions count as failed preconditions at each incoming edge.
    #[must_use]
    pub fn component(members: Vec<Self>) -> Vec<u64> {
        let eligible: Vec<_> = members.iter().map(|m| m.eligible).collect();
        let mut equations: Vec<_> = members.into_iter().map(|m| m.equation).collect();
        for equation in &mut equations {
            let mut failed = Writes::default();
            for call in &equation.calls {
                let Transfer::Arguments(roots) = &call.transfer else {
                    continue;
                };
                for (k, root) in roots.iter().enumerate() {
                    if let Origin::Parameter(p) = root
                        && eligible[call.callee] & (1 << k) == 0
                    {
                        failed.join(Writes::parameter(*p));
                    }
                }
            }
            equation.direct.join(failed);
        }
        solve(&equations)
            .into_iter()
            .zip(eligible)
            .map(|(lost, start)| {
                if lost.external {
                    0
                } else {
                    start & !lost.parameters
                }
            })
            .collect()
    }
}

/// A direct call either has a position in this SCC or a completed
/// summary. Unknown and dynamic calls have no proven positions.
#[derive(Clone, Copy)]
pub enum Target {
    Member(usize),
    Known(u64),
}

impl Append {
    /// Follow whole mutable references. Neither a projected read nor
    /// storing the address counts as forwarding. In particular, a read
    /// of the used length between two calls defeats the proof even if
    /// the function never returns the length to its caller.
    #[must_use]
    pub fn infer(
        body: &Body,
        mutable: impl Fn(hd_types::Ty) -> bool,
        mut target: impl FnMut(usize) -> Target,
    ) -> Self {
        let mut locals = vec![None; body.local_ty.len()];
        let mut eligible = 0;
        for (k, l) in crate::own::params(body).into_iter().take(64).enumerate() {
            let l = l as usize;
            if body.local_flags[l] & local_flags::CAPTURED == 0 && mutable(body.local_ty[l]) {
                eligible |= 1 << k;
                locals[l] = Some(u32_of(k));
            }
        }
        let mut result = Self::new(eligible);
        if eligible == 0 {
            return result;
        }
        let mut values = vec![None; body.len()];
        let mut ops = Vec::new();
        let mut args = Vec::new();
        for i in 0..body.len() {
            let [a, w] = body.data[i];
            let tag = body.tags[i];
            let pass = match tag {
                Tag::Read => body.local_read(i).and_then(|l| locals[l.idx()]),
                Tag::Ref if w & ref_word::MUT != 0 && w & ref_word::LOCAL != 0 => {
                    let p = body.view(a);
                    p.local()
                        .and_then(|l| locals[l as usize])
                        .filter(|_| p.steps(body).eq([Proj::Deref]))
                }
                _ => None,
            };
            local_words(body, i, &mut |l| {
                if let Some(p) = locals[l as usize]
                    && Some(p) != pass
                {
                    result.observe(p);
                }
            });
            values[i] = pass;
            operands(body, i, &mut ops);
            let mut forwards = false;
            for op in &ops {
                let Some(p) = values[op.value as usize] else {
                    continue;
                };
                if tag == Tag::Call && matches!(op.role, Role::Arg(_)) {
                    forwards = true;
                } else {
                    result.observe(p);
                }
            }
            if !forwards {
                continue;
            }
            args.clear();
            args.extend(
                body.call_args(i)
                    .iter()
                    .map(|&v| values.get(v as usize).copied().flatten()),
            );
            match target(i) {
                Target::Member(k) => result.call(k, &args),
                Target::Known(mask) => {
                    for (k, &p) in args.iter().enumerate() {
                        if let Some(p) = p
                            && (k >= 64 || mask & (1 << k) == 0)
                        {
                            result.observe(p);
                        }
                    }
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_forwarding_to_proved_callees_preserves_a_parameter() {
        use crate::ir::{BodyKind, Callee, Place, PlaceRoot, Providers, ReadMode, TirBuilder};
        use hd_base::{DefId, NodeIdx, Symbol};
        use hd_types::{Ty, TyList};
        const AT: NodeIdx = NodeIdx::NONE;
        enum Use {
            Forward,
            Inspect,
            Store,
            Indirect,
        }
        for (usage, expected) in [
            (Use::Forward, 1),
            (Use::Inspect, 0),
            (Use::Store, 0),
            (Use::Indirect, 0),
        ] {
            let mut b = TirBuilder::new(DefId::from_raw(7), BodyKind::Fn);
            let out = b.local(Ty::I32, Symbol::NONE, local_flags::PARAM, AT);
            let block = b.open_block();
            let invoke = |b: &mut TirBuilder| {
                let arg = b.get(out, ReadMode::Borrow, Ty::I32, AT);
                let callee = Callee::Item {
                    def: DefId::from_raw(8),
                    targs: TyList::EMPTY,
                };
                b.call(&callee, &[arg], Providers::None, Ty::VOID, AT);
            };
            invoke(&mut b);
            match usage {
                Use::Forward => {}
                Use::Inspect => {
                    let place = b.place(&Place {
                        root: PlaceRoot::Local(out),
                        proj: vec![Proj::Deref, Proj::Field(1)],
                    });
                    b.emit(Tag::Read, place, ReadMode::Copy as u32, Ty::I32, AT);
                }
                Use::Store => {
                    let local = b.local(Ty::I32, Symbol::NONE, 0, AT);
                    let arg = b.get(out, ReadMode::Borrow, Ty::I32, AT);
                    b.set(local, arg, AT);
                }
                Use::Indirect => {
                    let arg = b.get(out, ReadMode::Borrow, Ty::I32, AT);
                    let args = b.call_args_record(&[arg], Providers::None);
                    let func = b.const_value(Ty::I32, 0);
                    b.emit(Tag::CallValue, func.0, args, Ty::VOID, AT);
                }
            }
            invoke(&mut b);
            let root = b.close_block(block, None, Ty::VOID, AT);
            let body = b.finish(root, &[]).expect("valid call graph");
            for (target, mask) in [
                (Target::Member(0), expected),
                (Target::Known(1), expected),
                (Target::Known(0), 0),
            ] {
                let member = Append::infer(&body, |_| true, |_| target);
                assert_eq!(Append::component(vec![member]), [mask]);
            }
        }
    }

    #[test]
    fn recursive_forwarding_needs_every_use_to_preserve_the_argument() {
        for (observer, expected) in [(false, vec![1, 2]), (true, vec![0, 0])] {
            let mut first = Append::new(1);
            first.call(1, &[None, Some(0)]);
            let mut second = Append::new(2);
            second.call(0, &[Some(1)]);
            if observer {
                second.observe(1);
            }
            assert_eq!(Append::component(vec![first, second]), expected);
        }
    }

    #[test]
    fn ineligible_and_untracked_arguments_do_not_forward() {
        let mut member = Append::new(3);
        let mut args = [None; 65];
        args[2] = Some(0);
        args[64] = Some(1);
        member.call(0, &args);
        assert_eq!(Append::component(vec![member]), [0]);
    }

    #[test]
    fn observations_follow_each_argument_once_across_a_wide_component() {
        for width in [100, 1000] {
            let mut root = Append::new(u64::MAX);
            let mut members = Vec::new();
            let args = (0..64).map(Some).collect::<Vec<_>>();
            for i in 0..width {
                let mut callee = Append::new(u64::MAX);
                callee.observe(63);
                callee.call(width, &args);
                root.call(i, &args);
                members.push(callee);
            }
            members.push(root);
            let (masks, work) = crate::own::flow::work::measure(|| Append::component(members));
            assert_eq!(masks, vec![u64::MAX >> 1; width + 1]);
            assert!((width..=10 * width).contains(&work));
        }
    }

    #[test]
    fn one_observer_invalidates_a_deep_cycle_linearly() {
        for size in [100, 1000] {
            let mut members = Vec::new();
            for i in 0..size {
                let mut member = Append::new(3);
                member.call((i + 1) % size, &[Some(0), Some(1)]);
                members.push(member);
            }
            members[0].observe(0);
            let (masks, work) = crate::own::flow::work::measure(|| Append::component(members));
            assert_eq!(masks, vec![2; size]);
            assert!((size..=6 * size).contains(&work));
        }
    }
}
