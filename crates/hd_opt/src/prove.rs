//! The counters a loop steps by one, for the unroller ([`unroll`]), and
//! the questions the proofs ask of the driver ([`Cx`]). The proofs
//! themselves run in the ownership stage (`selfhost/src/opt/prove`).

use hd_tir::ir::{Body, Callee, LocalStores, NONE, Nest, Proj, ReadMode, Ref, Tag, Topology};
use hd_tir::replay::Names;
use hd_types::Ty;

mod induction;
pub(crate) mod unroll;

/// The type and call facts the proofs read, which the backend's layout
/// decides: the driver answers them from `hd_layout` and the call record.
pub trait Cx {
    /// The run's tables, by which a recording names its ids
    /// (`hd_tir::replay`); `None` records nothing.
    fn names(&self) -> Option<Names<'_>> {
        None
    }
    /// The build's Wasm target: the width of `usize`, which bounds what a
    /// proof may assume of one (`types.usize.behavior`).
    fn target(&self) -> hd_base::WasmTarget;
    /// Whether the ownership passes track a value of `t`.
    fn tracked(&self, t: Ty) -> bool;
    /// Whether releasing a value can run a finalizer or release storage.
    /// A record holding only local references can be tracked but uncounted.
    fn release_effect(&self, t: Ty) -> bool {
        self.tracked(t)
    }
    /// The name of a hidden local holding a load hoisted out of a loop.
    fn load_name(&self) -> hd_base::Symbol;
    /// Whether `t` is a tuple.
    fn tuple(&self, t: Ty) -> bool;
    /// The type reference type `t` refers to, and whether it is fat.
    fn ref_target(&self, t: Ty) -> Option<(Ty, bool)>;
    /// The type of struct, tuple or newtype field `k` of `t`; `None`
    /// proves nothing behind a field.
    fn field(&self, _t: Ty, _k: u32) -> Option<Ty> {
        None
    }
    /// The intrinsic `callee` names, if it names one.
    fn intrinsic(&self, callee: &Callee) -> Option<String>;
    /// Whether `t` is a shared local reference, `&T`. This describes
    /// the borrow kind, not immutability against aliases outside parameters.
    fn shared_ref(&self, _t: Ty) -> bool {
        false
    }
    /// Whether `t` is a mutable local reference, `&mut T`, rather than
    /// a counted pointer. Distinct borrowed parameters are disjoint.
    fn mutable_ref(&self, _t: Ty) -> bool {
        false
    }
    /// Whether a call of `callee` may write memory its caller reaches
    /// (`hd_tir::own::Summary::writes`).
    fn call_writes(&self, callee: &Callee) -> bool;
    /// The lane count of `std.simd` vector or mask type `t`; `None`
    /// proves nothing of its accesses.
    fn vector_lanes(&self, _t: Ty) -> Option<u32> {
        None
    }
    /// Whether the place `word` of `b` names a `Buffer`'s room pointer, its
    /// `ptr` or that pointer's `address` (`hd_tir::own::OwnCx::room_pointer`).
    fn room_pointer(&self, _b: &Body, _word: u32) -> bool {
        false
    }
    /// Whether `b`'s integer `+`, `-`, `*` and unary `-` panic on overflow
    /// (`types.arith.checked`) rather than wrap: a debug or test build,
    /// outside the runtime modules, whose arithmetic always wraps.
    /// A value after such an operation is then its exact result.
    fn checked_arithmetic(&self, _b: &Body) -> bool {
        false
    }
    /// The largest value field `k` of a value of type `t` can hold, where a
    /// library invariant bounds it below its type's range; `None` for any
    /// other field. A `List[T]`'s `len` is at most its capacity, whose
    /// room of `size_of[T]()` bytes each fits the heap (`std.rt.memory`'s
    /// `room`), as Rust's `RawVec` keeps a capacity of at most `isize::MAX`
    /// bytes.
    fn field_max(&self, _t: Ty, _k: u32) -> Option<u64> {
        None
    }
}

/// Each local's stores and empties, and the locals a `Ref` names.
/// One pass over the body; reference shapes walk each distinct place once.
struct Sets {
    /// Each local's stores, with the value of a store into all of it
    /// (`NONE` for a field's).
    stores: LocalStores,
    /// Each local's `move` reads and `Drop`s of a place rooted at it, in
    /// instruction order.
    empties: Vec<Vec<u32>>,
    referenced: Vec<bool>,
    /// Each block's number of `Break`s to its label.
    breaks: Vec<u32>,
}

impl Sets {
    fn new(b: &Body) -> Self {
        let locals = b.local_ty.len();
        let mut empties = vec![Vec::new(); locals];
        let mut referenced = vec![false; locals];
        let mut breaks = vec![0; b.len()];
        let mut shapes = hd_base::HashMap::default();
        for i in 0..b.len() {
            if b.tags[i] == Tag::Break
                && let Some(&blk) = b.label_inst.get(b.data[i][0] as usize)
                && let Some(n) = breaks.get_mut(blk as usize)
            {
                *n += 1;
            }
            let empties_place = b.tags[i] == Tag::Drop
                || b.tags[i] == Tag::Read && b.data[i][1] == ReadMode::Move as u32;
            if empties_place && let Some(l) = b.view(b.data[i][0]).local() {
                empties[l as usize].push(hd_tir::ir::u32_of(i));
            }
            if b.tags[i] == Tag::Ref {
                scans(1);
                let word = b.data[i][0];
                let view = b.view(word);
                let local = if view.whole() {
                    view.local()
                } else {
                    *shapes.entry(word).or_insert_with(|| {
                        scans((view.to - view.from) as usize);
                        view.local()
                            .filter(|_| view.steps(b).all(|s| matches!(s, Proj::Field(_))))
                    })
                };
                if let Some(l) = local {
                    referenced[l as usize] = true;
                }
            }
        }
        Sets {
            stores: LocalStores::new(b),
            empties,
            referenced,
            breaks,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Counter {
    Local(usize),
    Field(induction::Field),
}

/// A unit recurrence guarded by a strict same-width integer comparison.
struct Induction {
    initial: u32,
    test: u32,
    outcome: bool,
    /// The whole local or its independently updated field.
    current: Counter,
    /// The store of `i + 1`.
    step: u32,
    /// The bound's source.
    len: u32,
}

/// What each pass of a prove run reads of a body: its blocks, loop
/// forest, stores and the sub-bodies with an await. A splice makes it
/// stale, so each pass builds its own.
struct BodyFacts {
    topo: Topology,
    nest: Nest,
    sets: Sets,
    awaits: Vec<bool>,
    counters: std::cell::OnceCell<induction::Counters>,
}

// Folding keeps a constant if for the backend. Its selected block is
// unconditional just like a scope, even if it ends with a transfer.
fn selected_arm(b: &Body, i: usize) -> Option<u32> {
    let [cond, arms] = b.data[i];
    if b.tags[i] != Tag::If || cond & Ref::CONST_BIT == 0 {
        return None;
    }
    let &(Ty::BOOL, bit @ 0..=1) = b.consts.get((cond & !Ref::CONST_BIT) as usize)? else {
        return None;
    };
    b.record(arms)
        .get(usize::from(bit == 0))
        .copied()
        .filter(|&arm| arm != NONE)
}

fn loop_guard(b: &Body, l: u32) -> Option<(u32, bool, u32)> {
    if let Some((test, _, [first, second])) = hd_tir::own::loop_test(b, l)
        && first != second
        // A literal outer branch may wrap the actual induction test.
        // Follow its selected arm in the same prefix walk as a scope.
        && selected_arm(b, test as usize).is_none()
    {
        return Some((test, first, l));
    }
    let mut block = b.data[l as usize][0];
    'prefix: loop {
        for &x in b.record(b.data[block as usize][0]) {
            scans(1);
            let [a, w] = b.data[x as usize];
            match b.tags[x as usize] {
                // A store falls through. Its value still participates in the
                // same place census that rules out clobbered inductions.
                Tag::Store | Tag::Block | Tag::Read | Tag::Coerce | Tag::Prim => {}
                Tag::Scope if b.record(w).is_empty() => {
                    block = a;
                    continue 'prefix;
                }
                Tag::If => {
                    if let Some(arm) = selected_arm(b, x as usize) {
                        block = arm;
                        continue 'prefix;
                    }
                    let arms = b.record(w);
                    let exits = |arm: usize| {
                        let &blk = arms.get(arm).filter(|&&v| v != NONE)?;
                        let &[exit] = b.record(b.data[blk as usize][0]) else {
                            return None;
                        };
                        (b.tags[exit as usize] == Tag::Break)
                            .then(|| b.label_inst[b.data[exit as usize][0] as usize])
                    };
                    let (first, target) = match (exits(0), exits(1)) {
                        (Some(target), None) => (true, target),
                        (None, Some(target)) => (false, target),
                        _ => return None,
                    };
                    return Some((x, first, target));
                }
                _ => return None,
            }
        }
        return None;
    }
}

impl BodyFacts {
    fn new(b: &Body) -> Self {
        let topo = Topology::new(b);
        let (nest, sets) = (Nest::new(b, &topo), Sets::new(b));
        scans(2 * b.len());
        let mut awaits = vec![false; b.sub_root.len()];
        for i in (0..b.len()).filter(|&i| b.tags[i].is_await()) {
            awaits[topo.sub[i] as usize] = true;
        }
        Self {
            topo,
            nest,
            sets,
            awaits,
            counters: std::cell::OnceCell::new(),
        }
    }
}

/// A local's two stores (`Sets::sets`), the one `in_loop` rejects first:
/// an induction variable's start and step, when it has exactly two.
fn init_and_step(
    stores: &[(u32, u32)],
    in_loop: impl FnOnce(u32) -> bool,
) -> Option<[(u32, u32); 2]> {
    let [a, c] = stores else { return None };
    Some(if in_loop(a.0) { [*c, *a] } else { [*a, *c] })
}

thread_local! {
    static SCANS: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

fn scans(n: usize) {
    hd_base::work::add(hd_base::work::Counter::LoopScans, n as u64);
    hd_base::work::tally(&SCANS, n);
}

/// Counts the scans of `run` on this thread.
#[cfg(test)]
fn count_scans<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&SCANS, run)
}
