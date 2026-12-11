//! A bounds check that an identical earlier one dominates (#2882):
//! `c := xs[j]` then `xs[j] = 0` checks `j < xs.len()` once. The second
//! access's check is redundant when the first runs on every path to it and
//! nothing on the way changes the list's length or the index's value.
//! This is the dominated-check case of Go's `prove.go`, which keeps a fact
//! per `IsInBounds` while walking the dominator tree, with LLVM
//! `EarlyCSE`'s memory generations for the kills: a fact holds while the
//! generation it was found in is current.
//!
//! An eager `Read copy`, `Read borrow`, `Ref` or `Store` whose place starts with
//! an element of a local list, `[$xs [%j] ..]`, of a list a local reaches
//! through fields and at most one leading dereference, `[$t .cells [%j]
//! ..]` or `[*$p .cells [%j] ..]`, or of a value that stands for a list,
//! as the hoisting pass's header `[%h [%j] ..]`, which is never stored
//! again establishes a bound where it runs. Only copy reads and stores receive
//! unchecked marks; a reference or borrow still performs its own check. The index is a value
//! (`%j`), or a read of a scalar local, which names the local, so two reads
//! of an unchanged `j` give the same index. A closure's captures are left
//! alone: a call may write them.
//!
//! Instructions come in the preorder of the block tree ([`Nest`]), in
//! which a dominating access comes first and every path from it to a
//! later access runs only instructions between them, except through a
//! loop's back edge: a loop starts a new generation, so a fact found
//! before it holds in none of its body. In that order:
//! - an instruction that may write memory or run code (a call, an
//!   intrinsic, a drop, a release, a store through a reference) starts a
//!   new generation, but for a call whose write summary says it writes
//!   nothing its caller reaches, a pure intrinsic or a panic, as LLVM's
//!   `EarlyCSE` keeps its generation across a call that only reads;
//! - a store to a local, or a move out of it, changes that local's
//!   version, which each fact's key holds for its list and its index: a
//!   reassigned list or a changed index finds no fact. The proofs read
//!   owned code, where a store drops nothing: the old value's `Release`
//!   after it starts the generation (`Store` in `docs/compiler/tir-v2.md`);
//! - a store of a scalar into an element, or into a field through a
//!   reference, keeps every list's length and every local, and the
//!   ownership pass's `IsUnique` only copies the buffer.
//!
//! A list reached through a parameter reference, `[*$p .cells [%j]]`, is
//! keyed by its field path, so `self.cells[self.position] += 1` checks its
//! index once: the read checks it, and the store after it, with only the
//! `IsUnique` and the sum between, is covered.
//!
//! Each key keeps a stack of the accesses that found it, innermost on
//! top: one that no longer dominates the current instruction never will
//! again in preorder, so it is popped.
//!
//! Cost: one pass over the instructions, a hash lookup and an amortized
//! O(1) pop per access, and one dominance test, O(log children), per
//! lookup. A body with fewer than two such accesses of one list is not
//! walked. Access and store-kill shapes are memoized by immutable place word:
//! added work is O(instructions + distinct projection words), not one path walk
//! per use. Existing dominance queries and proof sorting retain their costs.

use hd_base::HashMap;
use hd_tir::ir::{Body, Nest, PlaceRoot, Proj, ReadMode, Tag, Topology, local_flags};
use hd_types::Ty;

/// What an index is: a value, or a read of a scalar local that stands
/// for its every read while the local keeps its version.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Index {
    Constant(u64),
    Value(u32),
    Local(u32, u32),
}

/// What an access's list is: a local list, or a value standing for a
/// list, as the hoisting pass's header `%h` does (#2175). A value is
/// never stored again, so it needs no version.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum List {
    Local(u32),
    /// The list a reference local refers to, `*$r`.
    Referent(u32),
    /// A list a local reaches through fields, after a dereference or not:
    /// `[$t .cells]`, `[*$p .tape .cells]`, by its path's number in
    /// [`Paths`]. Its key holds the local's version, as a whole local's
    /// does: a store to the local, which may replace the list, changes
    /// it. A write through a dereference starts a generation, as every
    /// write of memory does, but a scalar into an element, which keeps
    /// every list's length (the ownership pass's `IsUnique` before
    /// `place[i] op= v`, which only copies the buffer, included).
    Path(u32),
    Value(u32),
}

/// The field paths [`List::Path`] numbers: the root local, whether a
/// dereference leads, and the field indices.
#[derive(Default)]
struct Paths {
    ids: HashMap<(u32, bool, Vec<u32>), u32>,
    places: HashMap<u32, Option<Access>>,
    stores: HashMap<u32, Stored>,
}

type Access = (List, Option<u32>, u32);
type Stored = (Option<hd_base::LocalId>, bool, bool);

impl Paths {
    fn number(&mut self, local: u32, deref: bool, fields: &[u32]) -> u32 {
        // Charge the clone, hash and equality walk of this interned field path.
        super::scans(3 * fields.len());
        let next = hd_tir::ir::u32_of(self.ids.len());
        *self
            .ids
            .entry((local, deref, fields.to_vec()))
            .or_insert(next)
    }

    /// Immutable kill shape; versions and droplessness are decided per store.
    fn stored(&mut self, b: &Body, word: u32) -> Stored {
        super::scans(1);
        if word & hd_tir::ir::place::BARE_LOCAL != 0 {
            return (
                Some(hd_base::LocalId::from_raw(
                    word & !hd_tir::ir::place::BARE_LOCAL,
                )),
                false,
                false,
            );
        }
        if let Some(&shape) = self.stores.get(&word) {
            return shape;
        }
        let view = b.view(word);
        // Decode, dereference search and element search, each at most once.
        super::scans(3 * (view.to - view.from) as usize);
        let p = b.decode_place(word);
        let local = p.as_ref().and_then(|p| match p.root {
            PlaceRoot::Local(l) if !p.proj.contains(&Proj::Deref) => Some(l),
            _ => None,
        });
        let in_elem = p.as_ref().is_some_and(|p| {
            !matches!(p.root, PlaceRoot::Ptr(_))
                && p.proj.iter().any(|s| matches!(s, Proj::Elem(_)))
        });
        let in_field = p.as_ref().is_some_and(|p| {
            !matches!(p.root, PlaceRoot::Ptr(_)) && matches!(p.proj.last(), Some(Proj::Field(_)))
        });
        let shape = (local, in_elem, in_field);
        self.stores.insert(word, shape);
        shape
    }
}

/// A fact's key: the list at a version, and the index.
type Key = (List, u32, Index);

pub(super) fn scalar(ty: Ty) -> bool {
    // The primitive scalar IDs precede String, the first counted primitive.
    ty.0 < Ty::STRING.0
}

/// The locals a closure captures, whose stores this walk cannot see.
pub(super) fn captured(b: &Body) -> Vec<bool> {
    let mut out: Vec<bool> = b
        .local_flags
        .iter()
        .map(|&f| f & (local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED) != 0)
        .collect();
    for l in &b.cap_local {
        out[l.idx()] = true;
    }
    out
}

fn index(b: &Body, blocked: &[bool], version: &[u32], ix: u32) -> Index {
    match super::read_local(b, ix) {
        Some(k) if !blocked[k] && scalar(b.local_ty[k]) => {
            Index::Local(hd_tir::ir::u32_of(k), version[k])
        }
        _ => Index::Value(ix),
    }
}

/// The logical list and index of an eager element access. Reference and
/// borrow leaders retain their own check; only copies and stores are followers.
fn access(b: &Body, captured: &[bool], paths: &mut Paths, i: usize) -> Option<Access> {
    super::scans(1);
    match b.tags[i] {
        Tag::Read
            if b.data[i][1] == ReadMode::Copy as u32 || b.data[i][1] == ReadMode::Borrow as u32 => {
        }
        Tag::Ref | Tag::Store => {}
        _ => return None,
    }
    let word = b.data[i][0];
    if word & hd_tir::ir::place::BARE_LOCAL != 0 {
        return None;
    }
    if let Some(&answer) = paths.places.get(&word) {
        return answer;
    }
    // Cost: decode each distinct place once per proof phase, including misses.
    // Like EarlyCSE's value-keyed tables, this caches shape, not mutable facts.
    let view = b.view(word);
    super::scans((view.to - view.from) as usize);
    let answer = (|| {
        let p = b.decode_place(word)?;
        let (list, root, ix) = match (p.root, p.proj.as_slice()) {
            (PlaceRoot::Local(l), proj) if !captured[l.idx()] => {
                let deref = proj.first() == Some(&Proj::Deref);
                let rest = &proj[usize::from(deref)..];
                // The field indices up to the first other step, which must be
                // the list's element.
                let path: Vec<u32> = rest
                    .iter()
                    .map_while(|s| match s {
                        Proj::Field(k) => Some(*k),
                        _ => None,
                    })
                    .collect();
                super::scans(path.len());
                let Some(Proj::Elem(ix)) = rest.get(path.len()) else {
                    return None;
                };
                let list = match (deref, path.is_empty()) {
                    (false, true) => List::Local(l.raw()),
                    (true, true) => List::Referent(l.raw()),
                    _ => List::Path(paths.number(l.raw(), deref, &path)),
                };
                (list, Some(l.raw()), ix)
            }
            (PlaceRoot::Value(v), [Proj::Elem(ix), ..]) if v.as_inst().is_some() => {
                (List::Value(v.0), None, ix)
            }
            _ => return None,
        };
        (b.value_ty(ix.0) == Some(Ty::prim(hd_types::Prim::Usize))).then_some((list, root, ix.0))
    })();
    paths.places.insert(word, answer);
    answer
}

/// The backend consumes unchecked marks on these eager access forms.
fn follower(b: &Body, i: usize) -> bool {
    b.tags[i] == Tag::Store || b.tags[i] == Tag::Read && b.data[i][1] == ReadMode::Copy as u32
}

/// Whether `b` has two accesses ([`access`]) of one list, the least for
/// a proof here.
pub(super) fn candidates(b: &Body) -> bool {
    let captured = captured(b);
    let mut paths = Paths::default();
    let mut seen = hd_base::HashSet::default();
    (0..b.len()).any(|i| {
        access(b, &captured, &mut paths, i).is_some_and(|(list, _, _)| {
            let previous = !seen.insert(list);
            previous && follower(b, i)
        })
    })
}

/// The accesses whose first element step an identical dominating check
/// covers ([`self`]). Sub-bodies with an await point (`awaits`) are
/// skipped: a resume enters their blocks in the middle.
pub(super) fn proofs(
    b: &Body,
    topo: &Topology,
    nest: &Nest,
    awaits: &[bool],
    call_writes: &dyn Fn(usize) -> bool,
) -> Vec<usize> {
    let captured = captured(b);
    let mut paths = Paths::default();
    let mut version = vec![0u32; b.local_ty.len()];
    let mut generation = 0u32;
    let mut facts: HashMap<Key, Vec<(u32, u32)>> = HashMap::default();
    let mut out = Vec::new();
    super::scans(nest.preorder().len());
    for &x in nest.preorder() {
        let i = x as usize;
        if awaits[topo.sub[i] as usize] {
            continue;
        }
        if let Some((l, root, ix)) = access(b, &captured, &mut paths, i) {
            let index = index(b, &captured, &version, ix);
            let at = root.map_or(0, |r| version[r as usize]);
            let stack = facts.entry((l, at, index)).or_default();
            while stack
                .last()
                .is_some_and(|&(_, d)| !nest.dominates(topo, d, x))
            {
                stack.pop();
            }
            if stack.last().is_some_and(|&(g, _)| g == generation) {
                if follower(b, i) {
                    out.push(i);
                }
            } else {
                stack.push((generation, x));
            }
        }
        match b.tags[i] {
            Tag::Read => {
                // A move out of a local empties it.
                if b.data[i][1] == ReadMode::Move as u32
                    && let Some(l) = b.local_read(i)
                {
                    version[l.idx()] += 1;
                }
            }
            Tag::Store => {
                let (local, in_elem, in_field) = paths.stored(b, b.data[i][0]);
                let dropless = b.value_ty(b.data[i][1]).is_some_and(scalar);
                // A scalar element or referenced scalar field changes no length.
                match local {
                    _ if dropless && in_elem => {}
                    None if dropless && in_field => {}
                    Some(l) => version[l.idx()] += 1,
                    None => generation += 1,
                }
            }
            // Values, references, control and an `IsUnique`, which only
            // copies a buffer: none writes a list or a local.
            Tag::Prim
            | Tag::And
            | Tag::Or
            | Tag::Is
            | Tag::Coerce
            | Tag::NewStruct
            | Tag::CopyStruct
            | Tag::NewVariant
            | Tag::NewTuple
            | Tag::NewList
            | Tag::NewMap
            | Tag::RefIdentity
            | Tag::Ref
            | Tag::IsUnique
            | Tag::Retain
            | Tag::LoanBegin
            | Tag::LoanEnd
            | Tag::LoanClose
            | Tag::Block
            | Tag::Scope
            | Tag::If
            | Tag::Match
            | Tag::SwitchTag
            | Tag::SwitchInt
            | Tag::Guard
            | Tag::ToArm
            | Tag::Break
            | Tag::Continue
            | Tag::Return
            | Tag::Unreachable => {}
            // A call that writes nothing its caller reaches changes no
            // list and no local.
            Tag::Call if !call_writes(i) => {}
            _ => generation += 1,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prove::{BodyFacts, count_scans, usize_ty};
    use hd_base::{DefId, LocalId, NodeIdx, Symbol};
    use hd_tir::ir::{BodyKind, NONE, Place, PrimOp, TirBuilder};

    const LIST: Ty = Ty(9000);
    const AT: NodeIdx = NodeIdx::NONE;

    /// Between two accesses of `xs[j]`.
    #[derive(Clone, Copy)]
    enum Between {
        Nothing,
        /// `j = j + 1`.
        IndexStored,
        /// `xs = xs`: a store of the whole list.
        ListStored,
        /// `ys = xs`: a store of a counted value to another local, which
        /// drops nothing; a `Release` after it would.
        OtherStored,
        /// A call, which may write anything.
        Call,
        /// The first access only in an arm, the second after the `if`.
        FirstInArm,
        /// The second access in a loop's body.
        SecondInLoop,
    }

    struct Case {
        body: Body,
        /// The accesses, in order.
        accesses: Vec<usize>,
    }

    fn access(b: &mut TirBuilder, xs: LocalId, j: LocalId, store: bool) -> usize {
        let index = b.get(j, usize_ty(), AT);
        let word = b.place(&Place {
            root: PlaceRoot::Local(xs),
            proj: vec![Proj::Elem(index)],
        });
        let at = if store {
            let value = b.const_value(Ty::I32, 0);
            b.emit(Tag::Store, word, value.0, Ty::VOID, AT)
        } else {
            b.emit(Tag::Read, word, ReadMode::Copy as u32, Ty::I32, AT)
        };
        at.as_inst().expect("an instruction").0 as usize
    }

    /// `pairs` times: `c := xs[j]`, what `between` says, `xs[j] = 0`.
    fn case(pairs: usize, between: Between) -> Case {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let xs = b.local(LIST, Symbol::NONE, local_flags::PARAM, AT);
        let j = b.local(usize_ty(), Symbol::NONE, local_flags::PARAM, AT);
        let one = b.const_value(usize_ty(), 1);
        let condition = b.const_value(Ty::BOOL, 1);
        let mut accesses = Vec::new();
        for _ in 0..pairs {
            if let Between::FirstInArm = between {
                let yes = b.open_block();
                accesses.push(access(&mut b, xs, j, false));
                let yes = b.close_block(yes, None, Ty::VOID, AT);
                let no = b.open_block();
                let no = b.close_block(no, None, Ty::VOID, AT);
                let arms = b.refs_record(&[yes, no]);
                b.emit(Tag::If, condition.0, arms, Ty::VOID, AT);
            } else {
                accesses.push(access(&mut b, xs, j, false));
            }
            match between {
                Between::IndexStored => {
                    let before = b.get(j, usize_ty(), AT);
                    let step = b.prim(PrimOp::Add as u32, &[before, one], usize_ty(), AT);
                    b.set(j, step, AT);
                }
                Between::ListStored => {
                    let whole = b.get(xs, LIST, AT);
                    b.set(xs, whole, AT);
                }
                Between::OtherStored => {
                    let ys = b.local(LIST, Symbol::NONE, 0, AT);
                    let whole = b.get(xs, LIST, AT);
                    b.set(ys, whole, AT);
                }
                Between::Call => {
                    let callee = hd_tir::ir::Callee::Item {
                        def: DefId::from_raw(7),
                        targs: hd_types::TyList::EMPTY,
                    };
                    b.call(&callee, &[], hd_tir::ir::Providers::None, Ty::VOID, AT);
                }
                Between::Nothing | Between::FirstInArm | Between::SecondInLoop => {}
            }
            if let Between::SecondInLoop = between {
                let lp = b.open_loop();
                let block = b.open_block();
                accesses.push(access(&mut b, xs, j, true));
                b.emit(Tag::Break, lp.0.raw(), NONE, Ty::NEVER, AT);
                let block = b.close_block(block, None, Ty::NEVER, AT);
                b.close_loop(lp, block, Ty::VOID, AT);
            } else {
                accesses.push(access(&mut b, xs, j, true));
            }
        }
        let root = b.close_block(root, None, Ty::VOID, AT);
        let body = b
            .finish_tolerating(root, &[], &[22])
            .expect("structural TIR");
        Case { body, accesses }
    }

    fn proven(body: &Body) -> Vec<usize> {
        assert!(candidates(body));
        let f = BodyFacts::new(body);
        proofs(body, &f.topo, &f.nest, &f.awaits, &|_| true)
    }

    #[test]
    fn an_unchanged_list_and_index_are_checked_once_on_each_path() {
        let c = case(3, Between::Nothing);
        assert_eq!(proven(&c.body), c.accesses[1..].to_vec());
    }

    #[test]
    fn a_change_or_a_check_off_the_path_keeps_the_second_check() {
        for between in [
            Between::IndexStored,
            Between::ListStored,
            Between::Call,
            Between::FirstInArm,
            Between::SecondInLoop,
        ] {
            let c = case(1, between);
            assert_eq!(proven(&c.body), Vec::<usize>::new());
        }
    }

    #[test]
    fn a_counted_store_to_another_local_keeps_the_fact() {
        let c = case(1, Between::OtherStored);
        assert_eq!(proven(&c.body), c.accesses[1..].to_vec());
    }

    #[test]
    fn a_call_that_writes_nothing_keeps_the_fact() {
        let c = case(1, Between::Call);
        let f = BodyFacts::new(&c.body);
        let found = proofs(&c.body, &f.topo, &f.nest, &f.awaits, &|_| false);
        assert_eq!(found, c.accesses[1..].to_vec());
    }

    /// `c := p.cells[j]`, a store to `[*$p .field]` of a scalar or of a
    /// list as `list` says, then `p.cells[j] = 0`: the accesses.
    fn through_reference(between: Option<bool>) -> (Body, Vec<usize>) {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let p = b.local(Ty(9001), Symbol::NONE, local_flags::PARAM, AT);
        let j = b.local(usize_ty(), Symbol::NONE, local_flags::PARAM, AT);
        let xs = b.local(LIST, Symbol::NONE, local_flags::PARAM, AT);
        let access = |b: &mut TirBuilder, store: bool| {
            let index = b.get(j, usize_ty(), AT);
            let word = b.place(&Place {
                root: PlaceRoot::Local(p),
                proj: vec![Proj::Deref, Proj::Field(1), Proj::Elem(index)],
            });
            let at = if store {
                let value = b.const_value(Ty::I32, 0);
                b.emit(Tag::Store, word, value.0, Ty::VOID, AT)
            } else {
                b.emit(Tag::Read, word, ReadMode::Copy as u32, Ty::I32, AT)
            };
            at.as_inst().expect("an instruction").0 as usize
        };
        let first = access(&mut b, false);
        if let Some(list) = between {
            let (field, value) = if list {
                (1, b.get(xs, LIST, AT))
            } else {
                (0, b.const_value(Ty::I32, 7))
            };
            let word = b.place(&Place {
                root: PlaceRoot::Local(p),
                proj: vec![Proj::Deref, Proj::Field(field)],
            });
            b.emit(Tag::Store, word, value.0, Ty::VOID, AT);
        }
        let second = access(&mut b, true);
        let root = b.close_block(root, None, Ty::VOID, AT);
        let body = b
            .finish_tolerating(root, &[], &[22])
            .expect("structural TIR");
        (body, vec![first, second])
    }

    #[test]
    fn a_list_field_through_a_reference_is_checked_once_until_a_list_store() {
        for (between, kept) in [(None, true), (Some(false), true), (Some(true), false)] {
            let (body, accesses) = through_reference(between);
            let want = if kept { vec![accesses[1]] } else { Vec::new() };
            assert_eq!(proven(&body), want, "{between:?}");
        }
    }

    /// Each access costs a lookup: twice the accesses, at most twice the
    /// instructions the walk lists.
    #[test]
    fn dominated_checks_cost_linear_work() {
        let mut work = Vec::new();
        for pairs in [64, 128] {
            let c = case(pairs, Between::Nothing);
            let (found, scanned) = count_scans(|| proven(&c.body));
            assert_eq!(found.len(), 2 * pairs - 1);
            work.push(scanned);
        }
        assert!(work[1] <= 2 * work[0] + 64, "{work:?}");
    }

    #[test]
    fn eager_aggregate_and_reference_leaders_cover_copy_and_store_followers() {
        for (tag, mode) in [
            (Tag::Read, ReadMode::Copy as u32),
            (Tag::Read, ReadMode::Borrow as u32),
            (Tag::Ref, hd_tir::ir::ref_word::LOCAL),
        ] {
            for copy in [false, true] {
                let mut c = case(1, Between::Nothing);
                let [first, second] = [c.accesses[0], c.accesses[1]];
                c.body.tags[first] = tag;
                c.body.data[first][1] = mode;
                c.body.ty[first] = Ty(9002);
                if copy {
                    c.body.tags[second] = Tag::Read;
                    c.body.data[second][1] = ReadMode::Copy as u32;
                    c.body.ty[second] = Ty(9002);
                }
                assert_eq!(proven(&c.body), vec![second]);
            }
        }
    }

    #[test]
    fn eager_leaders_preserve_versions_writers_and_control_boundaries() {
        for between in [
            Between::IndexStored,
            Between::ListStored,
            Between::Call,
            Between::FirstInArm,
            Between::SecondInLoop,
        ] {
            let mut c = case(1, between);
            let first = c.accesses[0];
            c.body.tags[first] = Tag::Ref;
            c.body.data[first][1] = hd_tir::ir::ref_word::LOCAL;
            c.body.ty[first] = Ty(9002);
            assert_eq!(proven(&c.body), Vec::<usize>::new());
        }
    }

    #[test]
    fn borrow_followers_and_move_leaders_keep_their_checks() {
        for (tag, mode) in [
            (Tag::Read, ReadMode::Borrow as u32),
            (Tag::Ref, hd_tir::ir::ref_word::LOCAL),
        ] {
            let mut c = case(1, Between::Nothing);
            let second = c.accesses[1];
            c.body.tags[second] = tag;
            c.body.data[second][1] = mode;
            c.body.ty[second] = Ty(9002);
            assert!(!candidates(&c.body), "leaders alone need no proof walk");
            let f = BodyFacts::new(&c.body);
            assert!(proofs(&c.body, &f.topo, &f.nest, &f.awaits, &|_| true).is_empty());
        }
        let mut c = case(1, Between::Nothing);
        c.body.data[c.accesses[0]][1] = ReadMode::Move as u32;
        let f = BodyFacts::new(&c.body);
        assert!(proofs(&c.body, &f.topo, &f.nest, &f.awaits, &|_| true).is_empty());
    }

    fn shared_path_case(
        queries: usize,
        depth: usize,
        valid: bool,
        store: bool,
    ) -> Result<Body, String> {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let p = b.local(Ty(9001), Symbol::NONE, local_flags::PARAM, AT);
        let j = b.local(usize_ty(), Symbol::NONE, local_flags::PARAM, AT);
        let ix = b.get(j, usize_ty(), AT);
        let mut proj = vec![Proj::Deref];
        proj.extend(std::iter::repeat_n(Proj::Field(0), depth));
        if !valid {
            proj.push(Proj::Deref);
        }
        proj.push(Proj::Elem(ix));
        let word = b.place(&Place {
            root: PlaceRoot::Local(p),
            proj,
        });
        let zero = b.const_value(Ty::I32, 0);
        for _ in 0..queries {
            if store {
                b.emit(Tag::Store, word, zero.0, Ty::VOID, AT);
            } else {
                b.emit(Tag::Read, word, ReadMode::Copy as u32, Ty(9002), AT);
            }
        }
        let root = b.close_block(root, None, Ty::VOID, AT);
        b.finish_tolerating(root, &[], &[22])
            .map_err(|e| format!("{e:?}"))
    }

    #[test]
    fn shared_reference_leaders_have_one_counted_shape_census() -> Result<(), String> {
        for depth in [20, 1000] {
            let mut work = Vec::new();
            for n in [250, 1000] {
                let mut body = shared_path_case(n, depth, true, false)?;
                let last = body
                    .tags
                    .iter()
                    .rposition(|&t| t == Tag::Read)
                    .ok_or("missing follower")?;
                for i in 0..last {
                    if body.tags[i] == Tag::Read && body.ty[i] == Ty(9002) {
                        body.tags[i] = Tag::Ref;
                    }
                }
                let (found, scanned) = count_scans(|| {
                    assert!(candidates(&body));
                    let f = BodyFacts::new(&body);
                    proofs(&body, &f.topo, &f.nest, &f.awaits, &|_| true)
                });
                assert_eq!(found, vec![last]);
                let linear = 8 * u64::try_from(body.len()).map_err(|e| e.to_string())?
                    + 16 * u64::try_from(depth + 4).map_err(|e| e.to_string())?;
                assert!(scanned <= linear, "{depth}/{n}: {scanned}");
                eprintln!("dominated Ref work: queries={n}, depth={depth}, work={scanned}");
                work.push(scanned);
            }
            assert!(work[1] <= 4 * work[0] + 64, "{depth}: {work:?}");
        }
        Ok(())
    }

    #[test]
    fn shared_projection_queries_and_misses_have_linear_counted_work() -> Result<(), String> {
        for store in [false, true] {
            for valid in [false, true] {
                let mut work = Vec::new();
                for n in [250, 1000] {
                    let body = shared_path_case(n, 20, valid, store)?;
                    let (found, scanned) = count_scans(|| {
                        assert_eq!(candidates(&body), valid);
                        let f = BodyFacts::new(&body);
                        proofs(&body, &f.topo, &f.nest, &f.awaits, &|_| true)
                    });
                    assert_eq!(found.len(), if valid { n - 1 } else { 0 });
                    // Two bounded matcher phases, one decoding/interning per word.
                    let linear =
                        6 * u64::try_from(body.len()).map_err(|e| e.to_string())? + 16 * 24;
                    assert!(scanned <= linear, "{valid}: {scanned}");
                    eprintln!(
                        "dominated place work: store={store}, valid={valid}, queries={n}, depth=20, work={scanned}"
                    );
                    work.push(scanned);
                }
                assert!(work[1] <= 4 * work[0] + 64, "{valid}: {work:?}");
            }
            let mut work = Vec::new();
            for depth in [20, 1000] {
                let body = shared_path_case(1000, depth, true, store)?;
                let (_, scanned) = count_scans(|| {
                    assert!(candidates(&body));
                    let f = BodyFacts::new(&body);
                    proofs(&body, &f.topo, &f.nest, &f.awaits, &|_| true)
                });
                eprintln!(
                    "dominated depth work: store={store}, queries=1000, depth={depth}, work={scanned}"
                );
                work.push(scanned);
            }
            // Each extra field is walked only in the two distinct-place misses,
            // plus one cached store-kill walk, never one walk per query.
            assert!(work[1] <= work[0] + 16 * (1000 - 20) + 64, "{work:?}");
        }
        Ok(())
    }
}
