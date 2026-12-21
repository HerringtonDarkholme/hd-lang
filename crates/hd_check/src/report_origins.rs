//! One known construction cause per value/local. Unknown joins are absent,
//! never a set of possible roots. Diagnostic lookup does no IR/type walk.
use hd_base::{HashMap, LocalId, NodeIdx};
use hd_tir::ir::Ref;
use hd_types::Ty;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cause {
    pub node: NodeIdx,
    pub root: Ty,
}
const _: () = assert!(core::mem::size_of::<Cause>() == 8);

#[derive(Clone, Copy, PartialEq)]
enum Undo {
    Value(Ref, Option<Cause>),
    Local(LocalId, Option<(Cause, u32)>),
    Barrier(u32),
}

#[derive(Default, Clone, PartialEq)]
pub(crate) struct Origins {
    values: HashMap<Ref, Cause>,
    locals: HashMap<LocalId, (Cause, u32)>,
    /// An opaque reference write may replace any earlier rooted value.
    /// SSA order supplies a watermark, not a new traversal/generation pass.
    invalid_before: u32,
    undo: Vec<Undo>,
    scopes: u32,
}

impl Origins {
    pub fn value(&self, value: Ref) -> Option<Cause> {
        crate::work::scan_work(1);
        (value.0 >= self.invalid_before)
            .then(|| self.values.get(&value).copied())
            .flatten()
    }

    pub fn local(&self, local: LocalId) -> Option<Cause> {
        crate::work::scan_work(1);
        self.locals
            .get(&local)
            .filter(|(_, at)| *at >= self.invalid_before)
            .map(|(cause, _)| *cause)
    }

    pub fn local_after(&self, local: LocalId, floor: u32) -> Option<Cause> {
        crate::work::scan_work(1);
        self.locals
            .get(&local)
            .filter(|(_, at)| *at >= self.invalid_before.max(floor))
            .map(|(cause, _)| *cause)
    }

    pub fn set_value(&mut self, value: Ref, cause: Option<Cause>, trial: bool) {
        crate::work::scan_work(1);
        if value.as_inst().is_none() || self.values.get(&value).copied() == cause {
            return;
        }
        let old = match cause {
            Some(cause) => self.values.insert(value, cause),
            None => self.values.remove(&value),
        };
        if trial || self.scopes != 0 {
            self.undo.push(Undo::Value(value, old));
        }
    }

    pub fn set_local(&mut self, local: LocalId, cause: Option<Cause>, at: u32, trial: bool) {
        crate::work::scan_work(1);
        let cause = cause.map(|cause| (cause, at));
        if self.locals.get(&local).copied() == cause {
            return;
        }
        let old = match cause {
            Some(cause) => self.locals.insert(local, cause),
            None => self.locals.remove(&local),
        };
        if trial || self.scopes != 0 {
            self.undo.push(Undo::Local(local, old));
        }
    }

    /// Constant-work conservative fallback for a write through a reference
    /// whose storage identity this early checker does not prove. Future
    /// constructions retain their own origins; older values become unknown.
    pub fn invalidate_before(&mut self, at: u32, trial: bool) {
        crate::work::scan_work(1);
        if at <= self.invalid_before {
            return;
        }
        if trial || self.scopes != 0 {
            self.undo.push(Undo::Barrier(self.invalid_before));
        }
        self.invalid_before = at;
    }

    pub fn mark(&self) -> usize {
        self.undo.len()
    }

    pub fn rollback(&mut self, mark: usize) {
        let start = mark.min(self.undo.len());
        // cost: visit each suffix entry once, in reverse; draining to the
        // existing end neither allocates nor moves the retained prefix.
        for undo in self.undo.drain(start..).rev() {
            crate::work::scan_work(1);
            match undo {
                Undo::Barrier(old) => self.invalid_before = old,
                Undo::Value(key, Some(cause)) => {
                    self.values.insert(key, cause);
                }
                Undo::Value(key, None) => {
                    self.values.remove(&key);
                }
                Undo::Local(key, Some(cause)) => {
                    self.locals.insert(key, cause);
                }
                Undo::Local(key, None) => {
                    self.locals.remove(&key);
                }
            }
        }
    }

    pub fn begin_scope(&mut self) -> usize {
        let mark = self.mark();
        self.scopes += 1;
        mark
    }

    pub fn end_scope(&mut self, mark: usize, trial: bool) {
        self.rollback(mark);
        self.scopes -= 1;
        if !trial {
            self.committed();
        }
    }

    pub fn committed(&mut self) {
        if self.scopes == 0 {
            self.undo.clear();
        }
    }
}

#[cfg(feature = "testing")]
pub(crate) mod tests {
    use super::{Cause, LocalId, NodeIdx, Origins, Ref, Ty};

    pub fn trials_restore_alias_roots_and_recycled_instruction_ids() {
        let mut origins = Origins::default();
        let original = Cause {
            node: NodeIdx::from_raw(3),
            root: Ty::I32,
        };
        let replacement = Cause {
            node: NodeIdx::from_raw(7),
            root: Ty::STRING,
        };
        let local = LocalId::from_raw(0);
        origins.set_value(Ref(0), Some(original), false);
        origins.set_local(local, Some(original), 0, false);
        let outer = origins.mark();
        origins.set_value(Ref(1), origins.value(Ref(0)), true);
        origins.set_local(local, Some(replacement), 1, true);
        let inner = origins.mark();
        origins.set_value(Ref(1), Some(replacement), true);
        origins.set_local(local, None, 0, true);
        assert_eq!(origins.local(local), None, "unknown has no unrelated root");
        origins.rollback(inner);
        assert_eq!(origins.value(Ref(1)), Some(original));
        assert_eq!(origins.local(local), Some(replacement));
        origins.rollback(outer);
        assert_eq!(
            origins.value(Ref(1)),
            None,
            "rolled-back instruction may be reused"
        );
        assert_eq!(origins.local(local), Some(original));
        origins.set_value(Ref(1), Some(replacement), false);
        assert_eq!(origins.value(Ref(1)), Some(replacement));
        let scope = origins.begin_scope();
        origins.invalidate_before(2, false);
        origins.set_local(local, Some(replacement), 2, false);
        assert_eq!(origins.local_after(local, 2), Some(replacement));
        origins.end_scope(scope, false);
        assert_eq!(origins.value(Ref(1)), Some(replacement));
        assert_eq!(origins.local(local), Some(original));
    }

    pub fn opaque_store_invalidation_is_constant_and_rollback_restores_it() {
        let measure = |width: u32| {
            let mut origins = Origins::default();
            for value in 0..width {
                let cause = Cause {
                    node: NodeIdx::from_raw(value + 1),
                    root: Ty::I32,
                };
                origins.set_value(Ref(value), Some(cause), false);
                origins.set_local(LocalId::from_raw(value), Some(cause), value, false);
            }
            let mark = origins.mark();
            let ((), work) =
                crate::work::count_scan_work(|| origins.invalidate_before(width, true));
            assert_eq!(origins.value(Ref(0)), None);
            assert_eq!(origins.local(LocalId::from_raw(width - 1)), None);
            let fresh = Cause {
                node: NodeIdx::from_raw(width + 1),
                root: Ty::STRING,
            };
            origins.set_value(Ref(width), Some(fresh), true);
            assert_eq!(origins.value(Ref(width)), Some(fresh));
            origins.rollback(mark);
            assert!(origins.value(Ref(0)).is_some());
            assert!(origins.local(LocalId::from_raw(width - 1)).is_some());
            assert_eq!(origins.value(Ref(width)), None);
            work
        };
        assert_eq!(
            measure(100),
            measure(1_000),
            "opaque write never scans stored roots"
        );
    }

    pub fn alias_lookup_work_is_linear_in_width_at_twenty_hops() {
        let measure = |width: u32| {
            let ((), work) = crate::work::count_scan_work(|| {
                let mut origins = Origins::default();
                for root in 0..width {
                    let cause = Cause {
                        node: NodeIdx::from_raw(root + 1),
                        root: Ty::I32,
                    };
                    let mut previous = Ref(root * 21);
                    origins.set_value(previous, Some(cause), false);
                    for depth in 1..=20 {
                        let next = Ref(root * 21 + depth);
                        let inherited = origins.value(previous);
                        origins.set_value(next, inherited, false);
                        previous = next;
                    }
                    let local = LocalId::from_raw(root);
                    origins.set_local(local, origins.value(previous), previous.0, false);
                    assert_eq!(origins.local(local), Some(cause));
                    let mark = origins.mark();
                    origins.set_local(local, None, 0, true);
                    assert_eq!(origins.local(local), None);
                    origins.rollback(mark);
                    assert_eq!(origins.local(local), Some(cause));
                }
            });
            assert!(work <= u64::from(width) * 60, "width{width}: {work}");
            work
        };
        let small = measure(100);
        let large = measure(1_000);
        assert!(large <= small * 11, "100→1000 roots: {small}→{large}");
    }
}
