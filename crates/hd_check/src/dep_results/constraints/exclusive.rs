//! Exclusivity (`ref.excl`, stages 7a to 7d2 of
//! `docs/future-work/RETURNED_REFERENCES_PATH.md`, git history at e0d2b88607). Each written `Ref` of
//! a place a local's path reaches is a loan of its own, [`Origin::Site`],
//! which the solver carries with the local's: shared for `&`, exclusive
//! for `&mut`. So is each reference a call takes for a receiver or an
//! argument, which reaches the call's result when the result depends on
//! it. A write to a place that overlaps a site's, or any use of it for an
//! exclusive site, is `conflicting-access` when a binding that holds the
//! site is read after it on some path. The order comes from
//! the block structure: an instruction runs after the earlier ones of its
//! block's statements, and a loop's body runs again, so a read earlier in
//! a loop follows a write later in it when the binding outlives one
//! iteration. An element reference is a loan of its whole collection
//! (`ref.elem.access.length`, `ref.elem.access.mut`): a `&` one conflicts
//! with a change of the collection or of a place holding it, and with a
//! `&mut` into it; a `&mut` one also with any use of the collection or of
//! a place holding it, and with any reference into it. Reads and stores
//! of its elements stay apart.

use hd_base::{DefId, HashMap, NodeIdx, SliceSort as _};
use hd_tir::ir::{
    Body, IntrinsicOp, NONE, PlaceRoot, Proj, Ref, Tag, Topology, Word, local_flags, slots,
};
use hd_types::AdtId;
use hd_types::{Ty, TyData, Types};

use hd_syntax::SyntaxKind;

use super::{Gen, Inputs, Origin, Region, Solution, is_mut, w};

/// Storage identity, independent of the projections that reach a place.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum StorageRoot {
    Local(u32),
    Global(DefId, Ty),
}

impl StorageRoot {
    fn ty(self, s: &Inputs<'_>) -> Ty {
        match self {
            Self::Local(l) => s.b.local_ty[l as usize],
            Self::Global(_, ty) => ty,
        }
    }

    fn name<'a>(self, s: &'a Inputs<'_>) -> &'a str {
        match self {
            Self::Local(l) => s.cx.names.text(s.b.local_name[l as usize]),
            Self::Global(def, _) => {
                s.cx.lookup
                    .item(def)
                    .map_or("$global", |item| s.cx.names.text(item.name))
            }
        }
    }

    fn display(self, s: &Inputs<'_>) -> Option<String> {
        let name = self.name(s);
        (!name.starts_with('$')).then(|| format!("`{name}`"))
    }
}

/// A storage root and its fields, variants, dereferences and elements.
type Path = (StorageRoot, Vec<Proj>);

/// Transparent source words and terminal storage roots in SSA order, as
/// `Body::read_roots` resolves identities. Projection-bearing reads stay
/// as fragments, not copied paths. Cost: O(instructions), eight bytes each,
/// once on first use. Root-only questions never materialize projections.
fn place_words(b: &Body) -> (Vec<u32>, Vec<u32>) {
    let mut words = vec![NONE; b.len()];
    let mut roots = vec![NONE; b.len()];
    crate::work::scan_work(b.len());
    for i in 0..b.len() {
        let source = b.data[i][0];
        let (word, root) = match b.tags[i] {
            Tag::Coerce if b.row_adaptation(i).is_none() => (
                words.get(source as usize).copied().unwrap_or(NONE),
                roots.get(source as usize).copied().unwrap_or(NONE),
            ),
            Tag::Read => {
                let p = b.view(source);
                match p.root {
                    hd_tir::ir::Root::Value(v) => {
                        let previous = words.get(v as usize).copied().unwrap_or(NONE);
                        (
                            if p.whole() || previous == NONE {
                                previous
                            } else {
                                source
                            },
                            roots.get(v as usize).copied().unwrap_or(NONE),
                        )
                    }
                    hd_tir::ir::Root::Local(_) | hd_tir::ir::Root::Global(..) => (source, source),
                    _ => (NONE, NONE),
                }
            }
            _ => (NONE, NONE),
        };
        words[i] = word;
        roots[i] = root;
    }
    (words, roots)
}

/// Storage identity alone, before a root/time query asks for projections.
fn path_root(s: &Inputs<'_>, word: u32) -> Option<StorageRoot> {
    crate::work::scan_work(1);
    let root = match s.b.view(word).root {
        hd_tir::ir::Root::Value(v) => {
            let word = *s
                .place_words
                .get_or_init(|| place_words(s.b))
                .1
                .get(v as usize)?;
            if word == NONE {
                return None;
            }
            s.b.view(word).root
        }
        root => root,
    };
    match root {
        hd_tir::ir::Root::Local(l) => Some(StorageRoot::Local(l)),
        hd_tir::ir::Root::Global(d, t) => Some(StorageRoot::Global(d, t)),
        _ => None,
    }
}

/// The path of `word` through its reads, without native recursion. The
/// lazy index compresses transparent tails (Cranelift `resolve_all_aliases`);
/// each remaining link contributes output projections. Aggregate cost:
/// O(instructions + queries + returned projection words), with no depth cap.
pub(super) fn path_of(s: &Inputs<'_>, word: u32) -> Option<Path> {
    path_from(s.b, word, |v| {
        s.place_words
            .get_or_init(|| place_words(s.b))
            .0
            .get(v as usize)
            .copied()
            .unwrap_or(NONE)
    })
}

fn path_from(b: &Body, mut word: u32, source: impl Fn(u32) -> u32) -> Option<Path> {
    let mut path = Vec::new();
    loop {
        crate::work::scan_work(1);
        let next = match b.view(word).root {
            hd_tir::ir::Root::Value(v) => {
                let next = source(v);
                if next == NONE {
                    return None;
                }
                next
            }
            hd_tir::ir::Root::Local(_) | hd_tir::ir::Root::Global(..) => NONE,
            _ => return None,
        };
        let p = b.decode_place(word)?;
        crate::work::scan_work(p.proj.len());
        path.extend(p.proj.into_iter().rev());
        let root = match p.root {
            PlaceRoot::Local(l) => StorageRoot::Local(l.raw()),
            PlaceRoot::Global(def, ty) => StorageRoot::Global(def, ty),
            PlaceRoot::Value(_) => {
                word = next;
                continue;
            }
            PlaceRoot::Ptr(_) => return None,
        };
        path.reverse();
        return Some((root, path));
    }
}

#[cfg(feature = "testing")]
pub(super) fn testing_paths(b: &Body, words: &[u32]) -> Vec<Option<hd_tir::ir::Place>> {
    let cache = std::cell::OnceCell::new();
    words
        .iter()
        .map(|&word| {
            let (root, proj) = path_from(b, word, |v| {
                cache
                    .get_or_init(|| place_words(b))
                    .0
                    .get(v as usize)
                    .copied()
                    .unwrap_or(NONE)
            })?;
            let root = match root {
                StorageRoot::Local(l) => PlaceRoot::Local(hd_base::LocalId::from_raw(l)),
                StorageRoot::Global(def, ty) => PlaceRoot::Global(def, ty),
            };
            Some(hd_tir::ir::Place { root, proj })
        })
        .collect()
}

/// Follow a local reference's single structural source. A loop binding
/// refers to its element slot; it is not an independently counted copy of
/// that slot's pointer. Keep following only local references, never `*T`.
fn source_path(s: &Inputs<'_>, mut path: Path) -> Path {
    let b = s.b;
    for _ in 0..b.local_ty.len() {
        let (root, steps) = &path;
        let StorageRoot::Local(l) = *root else { break };
        if steps.first() != Some(&Proj::Deref)
            || b.local_flags[l as usize] & local_flags::PARAM != 0
            || super::local_ref(s.pool, b.local_ty[l as usize]).is_none_or(|(counted, _)| counted)
        {
            break;
        }
        let store = s.sole_stores()[l as usize] as usize;
        if store == u32::MAX as usize {
            break;
        }
        let Some(mut v) = Ref(b.data[store][1]).as_inst().map(|v| v.0 as usize) else {
            break;
        };
        while b.same_value_coercion(v) {
            v = b.data[v][0] as usize;
        }
        let Some(tag) = b.tags.get(v) else { break };
        let skip = match tag {
            Tag::Ref => 1,
            Tag::Read if super::local_ref(s.pool, b.ty[v]).is_some_and(|(counted, _)| !counted) => {
                0
            }
            _ => break,
        };
        let Some((root, mut source)) = path_of(s, b.data[v][0]) else {
            break;
        };
        source.extend_from_slice(&steps[skip..]);
        path = (root, source);
    }
    path
}

/// What a site loan excludes (`ref.excl.shared`, `ref.excl.mut`,
/// `ref.elem.access.length`, `ref.elem.access.mut`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Shared,
    Excl,
    /// An element reference, `&mut` when set: a loan of its whole
    /// collection ([`Gen::elem_conflict`]).
    Elem(bool),
}

/// A site loan of `call_conflicts`: its id, its `Ref`, the place a call's
/// result holds after that call, and its place.
type SiteLoan = (u32, u32, Option<(usize, Path)>, Path);

/// What `Gen::call_conflicts` reads of the whole body, built once per
/// body (#2134): each value's first user, and the writes, moves and uses
/// of places, each sorted by where it happens, so the accesses between an
/// argument and its call are one binary search and the window itself.
struct CallTables {
    firsts: Vec<u32>,
    /// `Gen::writes`, by where each write happens.
    writes: Vec<(u32, Path, u32)>,
    /// `Gen::moves`, by instruction.
    moves: Vec<(u32, Path)>,
    /// `Gen::accesses`, by instruction.
    touches: Vec<(u32, u32)>,
}

/// Whether instruction `i` may write a place, as [`Gen::writes`] lists:
/// a store, a `&mut` taken or passed on, or a built-in call that changes
/// its receiver.
pub(in crate::dep_results) fn writes_place(pool: Types<'_>, b: &Body, i: usize) -> bool {
    match b.tags[i] {
        Tag::Store => true,
        Tag::Ref | Tag::Read => is_mut(pool, b.ty[i]),
        Tag::Intrinsic => matches!(
            IntrinsicOp::from_u32(b.data[i][0]),
            Some(
                IntrinsicOp::ListPush
                    | IntrinsicOp::ListFill
                    | IntrinsicOp::ListReserve
                    | IntrinsicOp::MapSet
                    | IntrinsicOp::MapRemove
            )
        ),
        _ => false,
    }
}

/// Whether instruction `i` takes a reference to an element place.
pub(in crate::dep_results) fn elem_ref(b: &Body, i: usize) -> bool {
    b.tags[i] == Tag::Ref
        && b.decode_place(b.data[i][0])
            .is_some_and(|p| p.proj.iter().any(|s| matches!(s, Proj::Elem(_))))
}

/// The receiver read of instruction `c` when `c` is a built-in `push` or
/// map `remove` whose receiver is an element of a collection: the call
/// changes that element in place.
pub(in crate::dep_results) fn elem_receiver(b: &Body, c: usize) -> Option<u32> {
    if b.tags[c] != Tag::Intrinsic
        || !matches!(
            IntrinsicOp::from_u32(b.data[c][0]),
            Some(IntrinsicOp::ListPush | IntrinsicOp::ListFill | IntrinsicOp::MapRemove)
        )
    {
        return None;
    }
    let &recv = (b.data[c][1] != NONE)
        .then(|| b.record(b.data[c][1]))?
        .first()?;
    let p = (b.tags.get(recv as usize) == Some(&Tag::Read))
        .then(|| b.decode_place(b.data[recv as usize][0]))??;
    p.proj
        .iter()
        .any(|s| matches!(s, Proj::Elem(_)))
        .then_some(recv)
}

/// The entries of `xs`, sorted by `key`, with `lo < key < hi`.
fn window<T>(xs: &[T], key: impl Fn(&T) -> u32, lo: u32, hi: u32) -> &[T] {
    let a = xs.partition_point(|x| key(x) <= lo);
    let b = xs.partition_point(|x| key(x) < hi).max(a);
    crate::work::scan_work(b - a);
    &xs[a..b]
}

/// The element and site loans one argument holds, as indexes into
/// `call_conflicts`' lists, each ascending.
#[derive(Clone, Default)]
struct Held {
    elems: Vec<u32>,
    sites: Vec<u32>,
}

/// A loan's place in `call_conflicts`' element or site list.
#[derive(Clone, Copy)]
enum Slot {
    Other,
    Elem(u32),
    Site(u32),
}

/// Call `c`, its argument `v` with the loans it holds, and every
/// argument of the call with theirs (`Gen::elem_arg_conflict`).
type ArgLoans<'x> = (usize, (u32, &'x Held), (&'x [u32], &'x [&'x Held]));

/// The sorted union of `lists`, for a value whose regions reach several
/// components.
fn merge_held<'x>(lists: impl Iterator<Item = &'x Held>) -> Held {
    let mut out = Held::default();
    for h in lists {
        out.elems.extend_from_slice(&h.elems);
        out.sites.extend_from_slice(&h.sites);
    }
    for v in [&mut out.elems, &mut out.sites] {
        v.sort_stable();
        v.dedup();
    }
    out
}

/// What an access that conflicts with an element reference does, for its
/// message: a `Reference` into the collection is `&mut` when set.
#[derive(Clone, Copy)]
enum ElemWhat {
    Resize,
    Replace,
    Reference(bool),
    Use,
}

/// How an instruction accesses a place a loan may cover.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    /// A move of the place or a part of it (`ref.excl.move`).
    Move,
    /// A write (`ref.excl.write`).
    Write,
    /// Any other use, which only an exclusive loan excludes.
    Use,
}

/// Whether an element path then reads through a counted pointer. That
/// pointer slot keeps the pointee alive: replacing it must keep the loan
/// of the root, even though the referent is outside the collection buffer.
fn counted_after_element(s: &Inputs<'_>, root: StorageRoot, path: &[Proj], element: usize) -> bool {
    let mut ty = root.ty(s);
    let mut variant = None;
    for (at, step) in path.iter().enumerate() {
        ty = match *step {
            Proj::Elem(_) => {
                let Some((def, args)) = s.pool.adt(ty) else {
                    return false;
                };
                let known = &s.cx.names.known;
                let slot = if def == known.list {
                    0
                } else if def == known.map {
                    1
                } else {
                    return false;
                };
                let Some(&inner) = s.pool.list_items(args).get(slot) else {
                    return false;
                };
                inner
            }
            Proj::Deref => {
                let TyData::Ref { counted, inner, .. } = s.pool.get(ty) else {
                    return false;
                };
                if at > element {
                    // A copied local reference has its independent source;
                    // later pointer fields do not borrow the element slot.
                    return counted;
                }
                inner
            }
            Proj::Variant(k) => {
                variant = Some(k);
                ty
            }
            Proj::Field(j) => {
                let Some((inner, _)) = s.ls.field_slots(s.cx, ty, variant.take(), j) else {
                    return false;
                };
                inner
            }
        };
    }
    false
}

/// The path before resolving a borrowed slot's local reference source.
fn raw_loan_path(s: &Inputs<'_>, i: u32) -> Option<Path> {
    let (b, i) = (s.b, i as usize);
    let excl = is_mut(s.pool, b.ty[i]);
    match b.tags[i] {
        Tag::Ref => path_of(s, b.data[i][0]),
        Tag::Read
            if excl || super::local_ref(s.pool, b.ty[i]).is_some_and(|(counted, _)| counted) =>
        {
            path_of(s, b.data[i][0]).map(|(l, mut p)| {
                p.push(Proj::Deref);
                (l, p)
            })
        }
        Tag::Coerce if b.same_value_coercion(i) && !excl => {
            let v = b.data[i][0] as usize;
            if b.ty.get(v).is_none()
                || b.tags[v] != Tag::Read
                || !is_mut(s.pool, b.ty[v])
                    && !super::local_ref(s.pool, b.ty[v]).is_some_and(|(counted, _)| counted)
            {
                return None;
            }
            path_of(s, b.data[v][0]).map(|(l, mut p)| {
                p.push(Proj::Deref);
                (l, p)
            })
        }
        _ => None,
    }
}

/// The place loan `i` covers and its kind: a `Ref`'s place, or what a
/// `&mut` binding refers to where a call reads it as `&` or as `&mut`
/// (`ref.excl.call`). An element reference covers the collection its last
/// element step indexes, when only fields follow that step; any other path with an
/// element through a counted pointer still borrows the slot that holds it.
fn loan_path(s: &Inputs<'_>, i: u32) -> Option<(Path, Kind)> {
    let b = s.b;
    let excl = is_mut(s.pool, b.ty[i as usize]);
    let original = raw_loan_path(s, i)?;
    let resolved = source_path(s, original.clone());
    // An element access alone permits slot stores. Its dependent read
    // through a counted pointer is a separate loan protecting that slot.
    let (l, mut path) = if resolved
        .1
        .iter()
        .rposition(|p| matches!(p, Proj::Elem(_)))
        .is_some_and(|k| counted_after_element(s, resolved.0, &resolved.1, k))
    {
        resolved
    } else {
        original
    };
    let Some(k) = path.iter().rposition(|s| matches!(s, Proj::Elem(_))) else {
        return Some(((l, path), if excl { Kind::Excl } else { Kind::Shared }));
    };
    if counted_after_element(s, l, &path, k) {
        return Some(((l, path), if excl { Kind::Excl } else { Kind::Shared }));
    }
    if b.tags[i as usize] != Tag::Ref || !path[k + 1..].iter().all(|s| matches!(s, Proj::Field(_)))
    {
        return None;
    }
    path.truncate(k);
    Some(((l, path), Kind::Elem(excl)))
}

/// The place a call's result holds for loan `i`, a site of `loan_path`:
/// the call that takes `i` and the place extended by the steps the
/// callee's result paths name for that argument (`ref.result.path.caller`).
/// While the call runs, `i` still covers its whole place.
fn held_path(s: &Inputs<'_>, i: u32, (l, path): &Path, kind: Kind) -> Option<(usize, Path)> {
    if matches!(kind, Kind::Elem(_)) {
        return None;
    }
    let (c, steps) = s.held_by(i)?;
    let mut path = path.clone();
    path.extend(steps.iter().copied());
    Some((c as usize, (*l, path)))
}

/// Whether `Ref` `i` is a written `&` or `&mut` that takes a site loan
/// (`ref.excl.place`, `ref.excl.mut`), or a pattern's binding of a
/// payload below a reference, which is such a reference too
/// (`ref.match.borrow`).
pub(super) fn site(s: &Inputs<'_>, i: u32) -> bool {
    let at = s.b.syn[i as usize];
    at != NodeIdx::NONE
        && s.b.tags[i as usize] == Tag::Ref
        && (matches!(
            s.cx.src.parse.tree.node(at).kind(),
            SyntaxKind::RefExpr
                | SyntaxKind::BindingPattern
                | SyntaxKind::NamedPattern
                | SyntaxKind::DataPatternField
        ) || counted_kind_ref(s, i))
        && loan_path(s, i).is_some()
}

/// The existing Ref representation of an implicit counted-to-local lend:
/// the pointee address of an already evaluated counted reference. Its
/// source expression is not necessarily spelled as an explicit `RefExpr`.
fn counted_kind_ref(s: &Inputs<'_>, i: u32) -> bool {
    let b = s.b;
    let place = b.view(b.data[i as usize][0]);
    let hd_tir::ir::Root::Value(source) = place.root else {
        return false;
    };
    let Some(source) = Ref(source).as_inst() else {
        return false;
    };
    let mut steps = place.steps(b);
    steps.next() == Some(Proj::Deref)
        && steps.next().is_none()
        && b.ty
            .get(source.0 as usize)
            .is_some_and(|&ty| super::local_ref(s.pool, ty).is_some_and(|(counted, _)| counted))
        && super::local_ref(s.pool, b.ty[i as usize]).is_some_and(|(counted, _)| !counted)
}

/// Whether instruction `i` reborrows a `&mut`, a site loan like the
/// explicit `&mut *c` or `&*c` (`ref.move.reborrow.excl`): a read that a
/// typed `let`, an assignment or a field declared `&mut` reborrows, or a
/// conversion of a `&mut` to `&`. A call's argument takes the same loan
/// in [`Gen::call_loans`].
pub(super) fn reborrow(s: &Inputs<'_>, i: u32) -> bool {
    let (b, iu) = (s.b, i as usize);
    let read = match b.tags[iu] {
        Tag::Read => s.reborrows.contains(&i),
        Tag::Coerce if b.row_adaptation(iu).is_none() => {
            let v = b.data[iu][0] as usize;
            b.ty.get(v).is_some()
                && b.tags[v] == Tag::Read
                && crate::moves::is_mut_ref(s.pool, b.ty[v])
        }
        _ => false,
    };
    read && loan_path(s, i).is_some()
}

/// Whether call argument `v` takes a site loan (`ref.excl.call`).
pub(super) fn call_site(s: &Inputs<'_>, v: u32) -> bool {
    loan_path(s, v).is_some()
}

/// Whether instruction `i` may take a run-time loan
/// (`ref.excl.alias.loan`): a `Ref`, or a `Read` a call lends, whose place
/// may cross an object a pointer, a shared variable's cell or a top-level
/// binding's slot holds: a dereference on its path or on the path of the
/// read it is rooted at, a global root, a captured local's root, or a
/// `Read` of a pointer. The backend takes the loans of the crossings that
/// hold a counted object; one with none takes nothing.
pub(super) fn runtime_site(s: &Inputs<'_>, i: u32) -> bool {
    crate::dep_results::runtime_site(s.b, &s.runtime, i)
}

/// Whether argument `u` passes local `root` itself as a counted pointer,
/// `*T` or `*mut T`, through any same-value coercion.
fn passes_pointer(s: &Inputs<'_>, u: u32, root: StorageRoot) -> bool {
    let b = s.b;
    let counted = |t: Ty| matches!(s.pool.get(t), TyData::Ref { counted: true, .. });
    if b.ty.get(u as usize).is_none_or(|&t| !counted(t)) {
        return false;
    }
    let mut v = u;
    while (v as usize) < b.tags.len()
        && b.tags[v as usize] == Tag::Coerce
        && b.row_adaptation(v as usize).is_none()
    {
        v = b.data[v as usize][0];
    }
    (v as usize) < b.tags.len()
        && b.tags[v as usize] == Tag::Read
        && path_of(s, b.data[v as usize][0]).is_some_and(|(r, path)| r == root && path.is_empty())
}

/// Whether two key values are one key: one constant, or reads of one
/// `:=` binding, which nothing reassigns.
fn same_key(b: &Body, x: u32, y: u32) -> bool {
    let strip = |mut v: u32| {
        while (v as usize) < b.tags.len()
            && b.tags[v as usize] == Tag::Coerce
            && b.row_adaptation(v as usize).is_none()
        {
            v = b.data[v as usize][0];
        }
        v
    };
    let (x, y) = (strip(x), strip(y));
    let short = |v: u32| {
        let at = b.data.get(v as usize)?[0];
        let p = b
            .decode_place(at)
            .filter(|_| b.tags[v as usize] == Tag::Read)?;
        match p.root {
            PlaceRoot::Local(l) if p.proj.is_empty() => {
                (b.local_flags[l.idx()] & local_flags::SHORT != 0).then_some(l)
            }
            _ => None,
        }
    };
    // A constant, with a string's text in place of its number.
    let value = |v: u32| {
        let (t, bits) = *b.consts.get((v & !Ref::CONST_BIT) as usize)?;
        let text = (t == Ty::STRING).then(|| b.strings.get(usize::try_from(bits).ok()?));
        Some(match text {
            Some(s) => (t, 0, Some(s?)),
            None => (t, bits, None),
        })
    };
    match (Ref(x).as_inst(), Ref(y).as_inst()) {
        (None, None) => value(x).is_some() && value(x) == value(y),
        (Some(_), Some(_)) => short(x).is_some_and(|l| short(y) == Some(l)),
        _ => false,
    }
}

/// Whether two paths of one local overlap: no step of the one is a field
/// other than the other's at the same depth (`ref.excl.place`).
fn overlap(a: &[Proj], b: &[Proj]) -> bool {
    !a.iter()
        .zip(b)
        .any(|p| matches!(p, (Proj::Field(x), Proj::Field(y)) if x != y))
}

/// Marks reads/coercions used only as another place's root. Every
/// coercion chain stops at an already marked tail: O(body + chain nodes).
pub(super) fn terminal_bases(b: &Body) -> Vec<bool> {
    crate::work::scan_work(b.len());
    let mut base = vec![false; b.tags.len()];
    for i in 0..b.tags.len() {
        if let Tag::Read | Tag::Ref | Tag::Store = b.tags[i]
            && let hd_tir::ir::Root::Value(v) = b.view(b.data[i][0]).root
        {
            let mut v = v as usize;
            while v < b.tags.len()
                && !base[v]
                && b.tags[v] == Tag::Coerce
                && b.row_adaptation(v).is_none()
            {
                crate::work::scan_work(1);
                base[v] = true;
                v = b.data[v][0] as usize;
            }
            if let Some(x) = base.get_mut(v) {
                *x = true;
            }
        }
    }
    base
}

impl Gen<'_, '_> {
    /// The writes of the body: each instruction that writes a place
    /// (`ref.excl.write`), the place, and where the write happens. A
    /// `&mut` a call takes writes at the call, a bound one where it is
    /// taken.
    fn writes(&self, users: &[u32]) -> Vec<(u32, Path, u32)> {
        let (b, pool) = (self.s.b, self.s.pool);
        let mut out = Vec::new();
        for (i, &u) in users.iter().enumerate() {
            let [a, d] = b.data[i];
            let (u, calls) = (u as usize, |t: Option<&Tag>| {
                matches!(t, Some(Tag::Call | Tag::CallValue | Tag::Await))
            });
            // The place, where it is written, and whether through a `&mut`.
            let (word, at, through) = match b.tags[i] {
                Tag::Store if !self.declares(i) => (a, i, false),
                // A `&mut` a call takes or a binding keeps, or a `&mut`
                // binding a call reborrows.
                Tag::Ref if is_mut(pool, b.ty[i]) => {
                    (a, if calls(b.tags.get(u)) { u } else { i }, false)
                }
                Tag::Read if is_mut(pool, b.ty[i]) && calls(b.tags.get(u)) => (a, u, true),
                Tag::Intrinsic
                    if matches!(
                        IntrinsicOp::from_u32(a),
                        Some(
                            IntrinsicOp::ListPush
                                | IntrinsicOp::ListFill
                                | IntrinsicOp::ListReserve
                                | IntrinsicOp::MapSet
                                | IntrinsicOp::MapRemove
                        )
                    ) =>
                {
                    match b.record(d).first() {
                        Some(&c) if b.tags.get(c as usize) == Some(&Tag::Read) => {
                            (b.data[c as usize][0], i, false)
                        }
                        _ => continue,
                    }
                }
                _ => continue,
            };
            if let Some((l, mut p)) = path_of(self.s, word) {
                if through {
                    p.push(Proj::Deref);
                }
                out.push((w(i), (l, p), w(at)));
            }
        }
        out
    }

    /// The instruction that first takes each value as an operand.
    fn users(&self) -> Vec<u32> {
        let b = self.s.b;
        crate::work::scan_work(b.tags.len());
        let mut users = vec![NONE; b.tags.len()];
        for j in 0..b.tags.len() {
            slots(b, j, |_, v, word| {
                if matches!(word, Word::Value(_)) && (v as usize) < j && users[v as usize] == NONE {
                    users[v as usize] = w(j);
                }
            });
        }
        users
    }

    /// Whether store `i` declares the local it stores: a new place, which
    /// no reference points into yet, as in a loop's next iteration.
    fn declares(&self, i: usize) -> bool {
        let b = self.s.b;
        let (Some(p), at) = (b.decode_place(b.data[i][0]), b.syn[i]) else {
            return false;
        };
        let PlaceRoot::Local(l) = p.root else {
            return false;
        };
        let decl = b.local_syn[l.idx()];
        if !p.proj.is_empty() || at == NodeIdx::NONE || decl == NodeIdx::NONE {
            return false;
        }
        let (lo, hi) = super::super::range(self.s.cx.src.parse.tree.node(at));
        lo <= decl.raw() && decl.raw() < hi
    }

    /// The instructions that read each local: a read, a reference or a
    /// store through it, and a closure that captures it; and the stores
    /// of each whole local.
    fn reads(&self) -> (Vec<Vec<u32>>, Vec<Vec<u32>>) {
        let b = self.s.b;
        let mut out = vec![Vec::new(); self.locals as usize];
        let mut sets = vec![Vec::new(); self.locals as usize];
        for i in 0..b.tags.len() {
            let tag = b.tags[i];
            if tag == Tag::Store
                && let Some(p) = b.decode_place(b.data[i][0])
                && let (PlaceRoot::Local(l), true) = (p.root, p.proj.is_empty())
            {
                sets[l.idx()].push(w(i));
            }
            if let Tag::Read | Tag::Ref | Tag::Store = tag
                && let Some(p) = b.decode_place(b.data[i][0])
                && let PlaceRoot::Local(l) = p.root
                && (tag != Tag::Store || p.proj.first() == Some(&Proj::Deref))
            {
                out[l.idx()].push(w(i));
            }
            if tag == Tag::Closure
                && !b.is_instantiation(i)
                && let [start, len, ..] = *b.record(b.data[i][1])
            {
                for c in start..start.saturating_add(len) {
                    if let Some(l) = b.cap_local.get(c as usize) {
                        out[l.idx()].push(w(i));
                    }
                }
            }
        }
        (out, sets)
    }

    /// The moves of the body (`ref.excl.move`): each read that moves a
    /// binding or a part of it, and the place it moves.
    fn moves(&self) -> Vec<(u32, Path)> {
        let b = self.s.b;
        let mut out: Vec<(u32, Path)> = (self.s.moves.iter())
            .filter_map(|&i| Some((i, path_of(self.s, b.data[i as usize][0])?)))
            .collect();
        out.sort_stable_by_key(|x| x.0);
        out
    }

    /// The uses of a place for an exclusive loan (`ref.excl.mut`): each
    /// read, reference and store of it but a declaring one, and each
    /// closure that captures its local. A read that only roots a longer
    /// place is that place's use.
    fn accesses(&self) -> Vec<(u32, u32)> {
        let b = self.s.b;
        let base = terminal_bases(b);
        crate::work::scan_work(b.len());
        let mut out = Vec::new();
        for i in (0..b.tags.len()).filter(|&i| !base[i]) {
            match b.tags[i] {
                Tag::Read | Tag::Ref => {}
                Tag::Store if !self.declares(i) => {}
                Tag::Closure if !b.is_instantiation(i) => {
                    if let [start, len, ..] = *b.record(b.data[i][1]) {
                        for c in start..start.saturating_add(len) {
                            if let Some(l) = b.cap_local.get(c as usize) {
                                out.push((w(i), l.raw() | hd_tir::ir::place::BARE_LOCAL));
                            }
                        }
                    }
                    continue;
                }
                _ => continue,
            }
            out.push((w(i), b.data[i][0]));
        }
        out
    }

    /// A call asks only the terminal accesses in its argument window and
    /// with its raw root. Cost: O(window + returned projection words).
    fn touched_paths<'a>(
        &'a self,
        t: &'a CallTables,
        lo: u32,
        hi: u32,
        root: StorageRoot,
    ) -> impl Iterator<Item = (u32, Path)> + 'a {
        window(&t.touches, |x| x.0, lo, hi)
            .iter()
            .filter(move |(_, word)| path_root(self.s, *word) == Some(root))
            .filter_map(move |&(i, word)| Some((i, path_of(self.s, word)?)))
    }

    /// `ref.excl.call`: each reference a call takes for a receiver
    /// or an argument is a site loan, which the call's result holds when
    /// it depends on that argument.
    pub(super) fn call_loans(&mut self) {
        let b = self.s.b;
        for c in 0..b.tags.len() {
            if !matches!(b.tags[c], Tag::Call | Tag::CallValue | Tag::Await) {
                continue;
            }
            let mut args = Vec::new();
            slots(b, c, |_, v, word| {
                if matches!(word, Word::Value(_)) && (v as usize) < c {
                    args.push(v);
                }
            });
            for v in args {
                let Some(&top) = self.val(v).as_ref().and_then(|x| x.0.first()) else {
                    continue;
                };
                if call_site(self.s, v) {
                    self.seed(top, Origin::Site(v));
                }
            }
        }
    }

    /// `ref.excl.shared`, `ref.excl.mut`: each write to a place that
    /// overlaps a site's, or each use of one for an exclusive site, while
    /// a binding that holds the site is still read.
    pub(super) fn conflicts(&self, sol: &Solution) -> Vec<(NodeIdx, String)> {
        let b = self.s.b;
        if !self.loans.iter().any(|o| matches!(o, Origin::Site(_))) {
            return Vec::new();
        }
        let has = |v: &[Region], loan: u32| v.iter().any(|&g| sol.holds(g, loan));
        let (topo, (reads, sets)) = (Topology::new(b), self.reads());
        let order = Order {
            b,
            t: &topo,
            cx: self,
            loops: std::cell::OnceCell::new(),
        };
        // Each site: its `Ref`, its place, the bindings that hold it, each
        // with its stores of a value that does not, and an element
        // reference loop's loop.
        let mut sites: Vec<Site> = Vec::new();
        // The locals that hold each loan, ascending, read from each
        // local's regions' loan sets in one pass, not by asking every
        // local about every site.
        let mut held_by: Vec<Vec<u32>> = vec![Vec::new(); self.loans.len()];
        for h in 0..self.locals {
            for g in self.local(h).0 {
                for loan in sol.loans(g) {
                    let list = &mut held_by[loan as usize];
                    if list.last() != Some(&h) {
                        list.push(h);
                    }
                }
            }
        }
        for (loan, o) in self.loans.iter().enumerate() {
            let Origin::Site(i) = *o else { continue };
            let Some((mut place, mut kind)) = loan_path(self.s, i) else {
                continue;
            };
            // Global accesses outside one call retain their run-time checks
            // (`ref.excl.alias.global`); only call argument overlaps are static.
            if matches!(place.0, StorageRoot::Global(..)) {
                continue;
            }
            // A frozen loan lets no store reach its place, an element's
            // included (`ref.frozen.write`): it is a shared loan of the
            // element's own place.
            if let Kind::Elem(false) = kind
                && (self.s.frozen.iter()).any(|&h| has(&self.local(h).0, w(loan)))
                && let Some(own) = raw_loan_path(self.s, i)
            {
                (place, kind) = (own, Kind::Shared);
            }
            let is_rooted = !matches!(kind, Kind::Elem(_))
                && raw_loan_path(self.s, i).is_some_and(|original| original != place);
            if let Some((_, p)) = held_path(self.s, i, &place, kind) {
                place = p;
            }
            let holders: Vec<(u32, Vec<u32>)> = held_by[loan]
                .iter()
                .copied()
                .filter(|&h| StorageRoot::Local(h) != place.0)
                .map(|h| {
                    let other = (sets[h as usize].iter().copied())
                        .filter(|&s| {
                            !self
                                .val(b.data[s as usize][1])
                                .is_some_and(|v| has(&v.0, w(loan)))
                        })
                        .collect();
                    (h, other)
                })
                .collect();
            let lp = matches!(kind, Kind::Elem(_))
                .then(|| order.ref_loop(i))
                .flatten();
            sites.push((i, place, kind, holders, lp, is_rooted));
        }
        if sites.iter().all(|s| s.3.is_empty() && s.4.is_none()) {
            return Vec::new();
        }
        let users = self.users();
        let mut out: Vec<(NodeIdx, String)> = Vec::new();
        // An access: the instruction, its place, where it happens, and
        // whether it writes or moves its place. A move comes first, so its
        // error says so.
        let moves = self
            .moves()
            .into_iter()
            .map(|(i, p)| (i, p, i, Access::Move));
        let writes = self
            .writes(&users)
            .into_iter()
            .map(|(i, p, at)| (i, p, at, Access::Write));
        let index = self.site_index(&order, &sites, &reads);
        let needs_uses = sites
            .iter()
            .any(|s| matches!(s.2, Kind::Excl | Kind::Elem(true)));
        let touches = needs_uses
            .then(|| self.accesses())
            .into_iter()
            .flatten()
            .filter_map(|(i, word)| {
                let root = path_root(self.s, word)?;
                // Only a local uncounted reference can change storage root.
                let resolves = index.any_rooted
                    && matches!(root, StorageRoot::Local(l)
                    if b.local_flags[l as usize] & local_flags::PARAM == 0
                    && super::local_ref(self.s.pool, b.local_ty[l as usize])
                        .is_some_and(|(counted, _)| !counted));
                if !resolves
                    && !index
                        .candidates(&order, b, i, root, index.any_rooted.then_some(root))
                        .iter()
                        .any(|&k| {
                            sites[k as usize].1.0 == root
                                && matches!(sites[k as usize].2, Kind::Excl | Kind::Elem(true))
                        })
                {
                    return None;
                }
                Some((i, path_of(self.s, word)?, i, Access::Use))
            });
        // One error for a node, or a node inside or around it.
        let range = |n: NodeIdx| super::super::range(self.s.cx.src.parse.tree.node(n));
        let nests = |(a, b): (u32, u32), (c, d): (u32, u32)| a <= c && d <= b || c <= a && b <= d;
        // The first conflict of one access (`place`, at `at`) with the sites
        // `cands`, in site order.
        let first_conflict = |wi: u32,
                              place: &Path,
                              at: u32,
                              access: Access,
                              resolved: &Option<Path>,
                              cands: &[u32],
                              node: NodeIdx|
         -> Option<String> {
            for &k in cands {
                let (i, (r, sp), kind, holders, lp, is_rooted) = &sites[k as usize];
                // A rooted loan's source resolves through the binding that
                // holds it; `resolved` is computed whenever any loan is rooted.
                let (root, path) = match resolved {
                    Some(source) if *is_rooted => source,
                    _ => place,
                };
                let root = *root;
                if *r != root
                    || !overlap(sp, path)
                    || *i == wi
                    || access == Access::Use && !matches!(kind, Kind::Excl | Kind::Elem(true))
                {
                    continue;
                }
                if let Kind::Elem(excl) = *kind
                    && (!self.elem_conflict(excl, access, wi, path.len(), sp.len(), *i)
                        || access == Access::Use
                            && self.map_element_operand(wi, &users, path.len() == sp.len()))
                {
                    continue;
                }
                for (h, other) in holders {
                    let (i, h) = (*i, *h);
                    if !order.hop(i, at, h) || order.kills(other, i, at) {
                        continue;
                    }
                    let live =
                        |u: u32| order.hop(at, u, h) && !order.kills(&sets[h as usize], at, u);
                    // A closure parameter at a call's lifetime holds its
                    // loan until the call ends, so for the rest of the
                    // closure's body (`fn.closure.lifetime.call`).
                    let held = (self.bound.iter())
                        .any(|x| x.0 == h && (x.2.0..x.2.1).contains(&node.raw()));
                    if held || reads[h as usize].iter().any(|&u| live(u)) {
                        let inner = matches!(kind, Kind::Elem(_))
                            && sp.iter().any(|s| matches!(s, Proj::Field(_)));
                        let msg = if access == Access::Move {
                            self.move_message(root, h, *kind, inner)
                        } else if let Kind::Elem(excl) = *kind {
                            let what = self.elem_what(excl, access, wi, path.len() <= sp.len());
                            self.elem_message(root, Some(h), what, inner)
                        } else {
                            self.conflict_message(root, h, *kind, inner)
                        };
                        return Some(msg);
                    }
                }
                // A loop over element references is one access for the
                // whole loop (`flow.for.ref.access`), whatever its binding
                // still reads, a wildcard's included.
                if let (Kind::Elem(excl), Some(l)) = (*kind, *lp)
                    && access != Access::Move
                    && order.chain(at).contains(&l)
                {
                    let inner = sp.iter().any(|s| matches!(s, Proj::Field(_)));
                    let what = self.elem_what(excl, access, wi, path.len() <= sp.len());
                    let h = holders.first().map(|x| x.0);
                    let msg = self.elem_message(root, h, what, inner);
                    let msg = match msg.split_once(" and is used later; ") {
                        Some((head, _)) => {
                            format!("{head} in a loop over its elements; do it after the loop")
                        }
                        None => msg,
                    };
                    return Some(msg);
                }
                // A mutable source reference is the loop's loan, even
                // when none of its yielded bindings is read afterward.
                if let (Kind::Excl, Some(l), Some(_)) =
                    (*kind, order.source_loop(*i), holders.first())
                    && order.chain(at).contains(&l)
                {
                    let name = root.name(self.s);
                    let place = if name.starts_with('$') {
                        "the borrowed collection".to_owned()
                    } else {
                        format!("`{name}`")
                    };
                    return Some(format!(
                        "this accesses {place} while its `&mut` borrowing loop is active; use the loop binding or wait until the loop ends"
                    ));
                }
            }
            None
        };
        for (wi, place, at, access) in moves.chain(writes).chain(touches) {
            let resolved = index.any_rooted.then(|| source_path(self.s, place.clone()));
            let node = b.syn[wi as usize];
            if node == NodeIdx::NONE || out.iter().any(|x| nests(range(x.0), range(node))) {
                continue;
            }
            let cands = index.candidates(&order, b, at, place.0, resolved.as_ref().map(|p| p.0));
            crate::work::loan_pairs(cands.len());
            if let Some(msg) = first_conflict(wi, &place, at, access, &resolved, &cands, node) {
                out.push((node, msg));
            }
        }
        out
    }

    /// `ref.excl.args`: a `&mut` a call takes against the call's other
    /// arguments and receiver. One that holds a loan of an overlapping
    /// place conflicts, and so does a use of one after a written `&mut`.
    /// `ref.excl.args.shared`: a `&` a call takes against a write or a
    /// move of an overlapping place in a later argument. `ref.elem.conflict`: an
    /// element reference argument or a built-in call's element receiver
    /// against a length change of its collection. A call that holds an
    /// error of `found` already gets no other.
    pub(super) fn call_conflicts(
        &self,
        sol: &Solution,
        found: &[(NodeIdx, String)],
    ) -> Vec<(NodeIdx, String)> {
        let b = self.s.b;
        let range = |n: NodeIdx| super::super::range(self.s.cx.src.parse.tree.node(n));
        // Each site loan: its id, its `Ref`, its place, and whether it is
        // an element reference's.
        let (elems, sites): (Vec<_>, Vec<_>) = (self.loans.iter().enumerate())
            .filter_map(|(loan, o)| match *o {
                Origin::Site(i) => loan_path(self.s, i).map(|(p, k)| (w(loan), i, p, k)),
                _ => None,
            })
            .partition(|x| matches!(x.3, Kind::Elem(_)));
        let elems: Vec<(u32, u32, Path, bool)> = (elems.into_iter())
            .map(|x| (x.0, x.1, x.2, x.3 == Kind::Elem(true)))
            .collect();
        // A site a call's result holds covers only its result path after
        // that call.
        let sites: Vec<SiteLoan> = (sites.into_iter())
            .map(|(loan, i, p, k)| (loan, i, held_path(self.s, i, &p, k), p))
            .collect();
        // Each loan's place in `elems` or `sites`, so an argument's loans
        // are read from its regions' values, never by a scan of every
        // loan per argument.
        let mut slot = vec![Slot::Other; self.loans.len()];
        for (k, e) in elems.iter().enumerate() {
            slot[e.0 as usize] = Slot::Elem(w(k));
        }
        for (k, x) in sites.iter().enumerate() {
            slot[x.0 as usize] = Slot::Site(w(k));
        }
        // Per solved component an argument reaches, the loans its value
        // holds: `lists[by_comp[c]]`.
        let (mut by_comp, mut lists): (HashMap<u32, u32>, Vec<Held>) = Default::default();
        let mut tables: Option<CallTables> = None;
        let mut out: Vec<(NodeIdx, String)> = Vec::new();
        let tables_of = || {
            let firsts = self.users();
            let mut writes = self.writes(&firsts);
            writes.sort_stable_by_key(|x| x.2);
            CallTables {
                firsts,
                writes,
                moves: self.moves(),
                touches: self.accesses(),
            }
        };
        for c in 0..b.tags.len() {
            let receiver = elem_receiver(b, c);
            if !(receiver.is_some() || matches!(b.tags[c], Tag::Call | Tag::CallValue | Tag::Await))
                || b.syn[c] == NodeIdx::NONE
            {
                continue;
            }
            let (lo, hi) = range(b.syn[c]);
            if found.iter().any(|x| (lo..hi).contains(&range(x.0).0)) {
                continue;
            }
            if let Some(recv) = receiver {
                let t = tables.get_or_insert_with(tables_of);
                if let Some(e) = self.elem_receiver_conflict(c, recv, t)
                    && !out.iter().any(|x| x.0 == e.0)
                {
                    out.push(e);
                }
                continue;
            }
            let mut args = Vec::new();
            slots(b, c, |_, v, word| {
                if matches!(word, Word::Value(_)) && (v as usize) < c {
                    args.push(v);
                }
            });
            // An element reference falls under `ref.elem.conflict`.
            let elem = |j: u32, _: &Path| {
                loan_path(self.s, j).is_some_and(|(_, kind)| matches!(kind, Kind::Elem(_)))
            };
            if args.is_empty() {
                continue;
            }
            let t = tables.get_or_insert_with(tables_of);
            // Each argument's loans: its one component's list as it is,
            // or the sorted union of its components' lists.
            let comps: Vec<Vec<u32>> = (args.iter())
                .map(|&u| self.held_lists(sol, u, &slot, (&mut by_comp, &mut lists)))
                .collect();
            let merged: Vec<Held> = (comps.iter())
                .map(|ks| match ks.as_slice() {
                    [_] => Held::default(),
                    _ => merge_held(ks.iter().map(|&k| &lists[k as usize])),
                })
                .collect();
            let held: Vec<&Held> = (comps.iter().zip(&merged))
                .map(|(ks, m)| match ks.as_slice() {
                    [k] => &lists[*k as usize],
                    _ => m,
                })
                .collect();
            for (a, &v) in args.iter().enumerate() {
                let arg = (c, (v, held[a]), (&args[..], &held[..]));
                if let Some(e) = self.elem_arg_conflict(arg, &elems, &sites, t) {
                    if !out.iter().any(|x| x.0 == e.0) {
                        out.push(e);
                    }
                    break;
                }
                // An element reference falls under `ref.elem.conflict`.
                let ((root, path), excl) = match loan_path(self.s, v) {
                    Some((p, Kind::Shared)) => (p, false),
                    Some((p, Kind::Excl)) => (p, true),
                    _ => continue,
                };
                let hit = |q: &Path| q.0 == root && overlap(&path, &q.1);
                let mut hits = Vec::new();
                let cw = w(c);
                // A `&`: a write or a move in a later argument, in the
                // order the body lists them.
                let mut moving = false;
                if !excl {
                    let mut later: Vec<(u32, u32)> = window(&t.writes, |x| x.2, v, cw)
                        .iter()
                        .filter(|(i, q, _)| !elem(*i, q) && hit(q))
                        .map(|x| (x.0, x.2))
                        .collect();
                    later.sort_stable_by_key(|x| x.0);
                    hits.extend(later.into_iter().flat_map(|(i, at)| [i, at]));
                    if let Some((i, _)) = window(&t.moves, |x| x.0, v, cw)
                        .iter()
                        .find(|(i, q)| hit(q) && b.syn[*i as usize] != NodeIdx::NONE)
                    {
                        hits.insert(0, *i);
                        moving = true;
                    }
                }
                for (u, h) in args.iter().zip(&held).filter(|x| excl && *x.0 != v) {
                    if h.sites.iter().any(|&k| {
                        let (_, i, after, q) = &sites[k as usize];
                        let q = after.as_ref().filter(|x| x.0 != c).map_or(q, |x| &x.1);
                        *i != v && hit(q)
                    }) {
                        hits.push(*u);
                    }
                }
                // A pointer argument accesses its whole pointee for the
                // call (`ref.excl.args.pointer`): a `*T` beside a `&mut` of
                // a place behind it reads that place.
                if excl && b.tags[v as usize] == Tag::Ref && path.first() == Some(&Proj::Deref) {
                    hits.extend(
                        (args.iter())
                            .filter(|&&u| u != v && passes_pointer(self.s, u, root))
                            .copied(),
                    );
                }
                if excl && site(self.s, v) {
                    hits.extend(
                        self.touched_paths(t, v, cw, root)
                            .filter(|(j, q)| !elem(*j, q) && hit(q))
                            .map(|x| x.0),
                    );
                }
                // One error for a call.
                let node = hits
                    .iter()
                    .map(|&u| b.syn[u as usize])
                    .find(|&n| n != NodeIdx::NONE);
                if let Some(node) = node.filter(|n| !out.iter().any(|x| x.0 == *n)) {
                    let n = root.name(self.s);
                    let place = if n.starts_with('$') {
                        "a temporary".to_owned()
                    } else {
                        format!("`{n}`")
                    };
                    out.push((node, if excl {
                        format!("this uses {place} while the same call takes `&mut` of it; copy what this argument needs into a local before the call")
                    } else if moving {
                        format!("this moves {place} while the same call takes `&` of it; move it after the call")
                    } else {
                        format!("this writes {place} while the same call takes `&` of it; compute this argument into a local before the call")
                    }));
                    break;
                }
            }
        }
        out
    }

    /// The lists of the element and site loans value `u` holds, one per
    /// solved component its regions reach, as indexes into `lists`. A
    /// component's list is made once, from its value's loans and `slot`,
    /// each loan's place in `call_conflicts`' element or site list, so its
    /// loans are read once per body.
    fn held_lists(
        &self,
        sol: &Solution,
        u: u32,
        slot: &[Slot],
        (by_comp, lists): (&mut HashMap<u32, u32>, &mut Vec<Held>),
    ) -> Vec<u32> {
        let mut out: Vec<u32> = (self.val(u).map_or_default(|x| x.0).into_iter())
            .map(|g| {
                *by_comp.entry(sol.component(g)).or_insert_with(|| {
                    let mut h = Held::default();
                    crate::work::scan_work(1);
                    for l in sol.loans(g) {
                        match slot[l as usize] {
                            Slot::Elem(k) => h.elems.push(k),
                            Slot::Site(k) => h.sites.push(k),
                            Slot::Other => {}
                        }
                    }
                    lists.push(h);
                    w(lists.len() - 1)
                })
            })
            .collect();
        out.sort_stable();
        out.dedup();
        out
    }

    /// `ref.elem.conflict`, `ref.elem.access.mut`: argument `v` of call
    /// `c`, whose arguments are `args`, holds an element reference of
    /// `elems`. It conflicts with a move of its collection or of a place
    /// holding it in a later argument, a change of one in a later argument
    /// or by the call ([`Self::elem_conflict`]), and a `&mut` into the
    /// collection in any argument. A `&mut` element reference also
    /// conflicts with any reference into the collection in another
    /// argument, and with a use of the collection or of a place holding it
    /// in a later one.
    fn elem_arg_conflict(
        &self,
        (c, (v, held_v), (args, held)): ArgLoans<'_>,
        elems: &[(u32, u32, Path, bool)],
        sites: &[SiteLoan],
        t: &CallTables,
    ) -> Option<(NodeIdx, String)> {
        let b = self.s.b;
        let cw = w(c);
        let name = |r: StorageRoot, sp: &[Proj]| {
            let n = r.name(self.s);
            let place = if n.starts_with('$') {
                "a temporary".to_owned()
            } else {
                format!("`{n}`")
            };
            let inner = sp.iter().any(|s| matches!(s, Proj::Field(_)));
            (place, inner)
        };
        let node_of = |xs: &[u32]| {
            xs.iter()
                .map(|&x| b.syn[x as usize])
                .find(|&n| n != NodeIdx::NONE)
        };
        for &k in &held_v.elems {
            let (loan, i, (root, sp), excl) = &elems[k as usize];
            let (mut place, inner) = name(*root, sp);
            let what = if inner {
                "an element of a collection in it"
            } else {
                "an element of it"
            };
            for (mi, (r, q)) in window(&t.moves, |x| x.0, v, cw) {
                let node = b.syn[*mi as usize];
                if r == root && q.len() <= sp.len() && overlap(sp, q) && node != NodeIdx::NONE {
                    return Some((
                        node,
                        format!(
                            "this moves {place} while another argument of the same call refers to {what}; move it after the call"
                        ),
                    ));
                }
            }
            if inner {
                place = format!("a collection in {place}");
            }
            // The first such write the body lists: a write at the call
            // itself counts too.
            let mut first: Option<(NodeIdx, String)> = None;
            let mut first_at = u32::MAX;
            for &(wi, (r, ref q), at) in window(&t.writes, |x| x.2, v, cw + 1) {
                if wi >= first_at || at == cw && wi == v || r != *root || !overlap(sp, q) {
                    continue;
                }
                let whole = q.len() <= sp.len();
                let into = !whole && b.tags[wi as usize] == Tag::Ref;
                if !(into
                    || whole && self.elem_conflict(false, Access::Write, wi, q.len(), sp.len(), *i))
                {
                    continue;
                }
                let Some(node) = node_of(&[wi, at]) else {
                    continue;
                };
                let msg = if into {
                    format!(
                        "this takes `&mut` of an element of {place} while another argument of the same call refers to an element of it; pass the indexes instead, or take one reference outside the call"
                    )
                } else {
                    format!(
                        "this may change {place} while another argument of the same call refers to an element of it; pass the element's index instead, or make the change outside the call"
                    )
                };
                (first, first_at) = (Some((node, msg)), wi);
            }
            if first.is_some() {
                return first;
            }
            if !excl {
                continue;
            }
            // A `&mut` element reference: another reference into the
            // collection, or a later use of it or of a place holding it.
            let into = |u: u32, h: &Held| {
                if b.tags[u as usize] == Tag::Ref
                    && let Some((r, q)) = path_of(self.s, b.data[u as usize][0])
                {
                    return r == *root && overlap(sp, &q);
                }
                let other_elem = h.elems.iter().any(|&k2| {
                    let (l2, _, (r, q), _) = &elems[k2 as usize];
                    l2 != loan && r == root && overlap(sp, q)
                });
                let other_site = h.sites.iter().any(|&k2| {
                    let (_, _, after, q) = &sites[k2 as usize];
                    let q = after.as_ref().filter(|x| x.0 != c).map_or(q, |x| &x.1);
                    q.0 == *root && overlap(sp, &q.1)
                });
                other_elem || other_site
            };
            if let Some(node) = node_of(
                &(args.iter().zip(held))
                    .filter(|&(&u, h)| u != v && into(u, h))
                    .map(|x| *x.0)
                    .collect::<Vec<_>>(),
            ) {
                return Some((
                    node,
                    format!(
                        "this refers to {place} while another argument of the same call refers to an element of it as `&mut`; pass the indexes instead, or copy what this argument needs into a local before the call"
                    ),
                ));
            }
            let later: Vec<u32> = self
                .touched_paths(t, v, cw, *root)
                .filter(|(j, (_, q))| {
                    q.len() <= sp.len()
                        && overlap(sp, q)
                        && !self.map_element_operand(*j, &t.firsts, q.len() == sp.len())
                })
                .map(|x| x.0)
                .collect();
            if let Some(node) = node_of(&later) {
                return Some((
                    node,
                    format!(
                        "this uses {place} while another argument of the same call refers to an element of it as `&mut`; copy what this argument needs into a local before the call"
                    ),
                ));
            }
        }
        None
    }

    /// `ref.elem.access.live`, `fn.method.eval-order`: the element
    /// receiver read `recv` of built-in call `c` accesses its collection
    /// from that read until the call, so a change of the collection or of
    /// a place holding it in an argument conflicts. One binary search in
    /// `t.writes` and the writes between the two.
    fn elem_receiver_conflict(
        &self,
        c: usize,
        recv: u32,
        t: &CallTables,
    ) -> Option<(NodeIdx, String)> {
        let b = self.s.b;
        let (root, mut sp) = path_of(self.s, b.data[recv as usize][0])?;
        sp.truncate(sp.iter().rposition(|s| matches!(s, Proj::Elem(_)))?);
        let (wi, at) = window(&t.writes, |x| x.2, recv, w(c))
            .iter()
            .filter(|(wi, (r, q), _)| {
                *r == root
                    && q.len() <= sp.len()
                    && overlap(&sp, q)
                    && self.elem_conflict(false, Access::Write, *wi, q.len(), sp.len(), recv)
            })
            .map(|x| (x.0, x.2))
            .min()?;
        let node = [wi, at]
            .into_iter()
            .map(|x| b.syn[x as usize])
            .find(|&n| n != NodeIdx::NONE)?;
        let n = root.name(self.s);
        let place = if n.starts_with('$') {
            "a temporary".to_owned()
        } else {
            format!("`{n}`")
        };
        Some((
            node,
            format!(
                "this may change {place} while the call's receiver is an element of it; make the change before the call"
            ),
        ))
    }

    /// Whether access `wi` of a place `len` steps long conflicts with the
    /// element reference `site` of a collection `sp` steps long, `&mut`
    /// when `excl`, whose place it overlaps. A move of the collection or
    /// of a place holding it conflicts, and so does a change of one but a
    /// map store of the key the reference refers to, which writes that
    /// element (`ref.elem.access.length`); a `&mut` into the collection
    /// conflicts too. For a `&mut` reference, so does any use of the
    /// collection or of a place holding it, and any reference into it
    /// (`ref.elem.access.mut`). Reads and stores of its elements do not.
    fn elem_conflict(
        &self,
        excl: bool,
        access: Access,
        wi: u32,
        len: usize,
        sp: usize,
        site: u32,
    ) -> bool {
        let whole = len <= sp;
        let reference = self.s.b.tags[wi as usize] == Tag::Ref;
        match access {
            Access::Move => whole,
            Access::Write if whole => !self.writes_entry(wi, len == sp, site),
            Access::Write => reference,
            Access::Use => excl && (whole || reference),
        }
    }

    /// Whether read `wi` is the map operand of an access of one of its
    /// elements (a lookup, an entry's number, or a store), `own` when the
    /// map is the collection an element reference indexes: that access
    /// reads or writes an element, not the map (`ref.elem.access.mut`).
    fn map_element_operand(&self, wi: u32, users: &[u32], own: bool) -> bool {
        let b = self.s.b;
        let u = users.get(wi as usize).copied().unwrap_or(NONE) as usize;
        own && b.tags[wi as usize] == Tag::Read
            && b.tags.get(u) == Some(&Tag::Intrinsic)
            && matches!(
                IntrinsicOp::from_u32(b.data[u][0]),
                Some(IntrinsicOp::MapGet | IntrinsicOp::MapEntry | IntrinsicOp::MapSet)
            )
    }

    /// What an access that [`Self::elem_conflict`] found does, for its
    /// message.
    fn elem_what(&self, excl: bool, access: Access, wi: u32, whole: bool) -> ElemWhat {
        let tag = self.s.b.tags[wi as usize];
        match (access, whole, tag) {
            (_, false, _) => ElemWhat::Reference(excl),
            (Access::Write, true, Tag::Store) => ElemWhat::Replace,
            (Access::Write, true, _) => ElemWhat::Resize,
            _ => ElemWhat::Use,
        }
    }

    /// The message of an element reference's conflict on local `root`,
    /// held by local `holder` if any, `inner` when the collection is a
    /// part of it.
    fn elem_message(
        &self,
        root: StorageRoot,
        holder: Option<u32>,
        what: ElemWhat,
        inner: bool,
    ) -> String {
        let (b, names) = (self.s.b, &self.s.cx.names);
        let name = |l: u32| {
            let n = names.text(b.local_name[l as usize]);
            (!n.starts_with('$')).then(|| format!("`{n}`"))
        };
        let mut place = root
            .display(self.s)
            .unwrap_or_else(|| "a temporary".to_owned());
        if inner {
            place = format!("a collection in {place}");
        }
        let (h, after) = match holder.and_then(name) {
            Some(h) => (h.clone(), format!("{h}'s last use")),
            None => ("a reference".to_owned(), "that use".to_owned()),
        };
        let mutable = if matches!(what, ElemWhat::Use | ElemWhat::Reference(true)) {
            " as `&mut`"
        } else {
            ""
        };
        let does = match what {
            ElemWhat::Resize => format!("may change the length of {place}"),
            ElemWhat::Replace => format!("replaces {place}"),
            ElemWhat::Reference(_) => format!("takes a reference into {place}"),
            ElemWhat::Use => format!("uses {place}"),
        };
        format!(
            "this {does} while {h} refers to an element of it{mutable} and is used later; do it after {after}"
        )
    }

    /// Whether write `i`, `own` when it writes the collection element
    /// reference `site` indexes, writes only that element: a map store of
    /// the key `site` refers to.
    fn writes_entry(&self, i: u32, own: bool, site: u32) -> bool {
        let b = self.s.b;
        let [op, rec] = b.data[i as usize];
        match (b.tags[i as usize], IntrinsicOp::from_u32(op)) {
            (Tag::Intrinsic, Some(IntrinsicOp::MapSet)) if own => {
                let entry = b.decode_place(b.data[site as usize][0]).and_then(|p| {
                    p.proj.iter().rev().find_map(|s| match s {
                        Proj::Elem(e) => Some(e.as_inst().map(|e| e.0 as usize)),
                        _ => None,
                    })?
                });
                let key = entry
                    .filter(|&e| b.tags.get(e) == Some(&Tag::Intrinsic))
                    .filter(|&e| IntrinsicOp::from_u32(b.data[e][0]) == Some(IntrinsicOp::MapEntry))
                    .and_then(|e| b.record(b.data[e][1]).get(1).copied());
                matches!((key, b.record(rec).get(1)), (Some(k), Some(&s)) if same_key(b, k, s))
            }
            _ => false,
        }
    }

    /// The message of a move of local `root` or a part of it while a
    /// loan of it is live (`ref.excl.move`), `inner` when an element
    /// reference's collection is a part of it.
    fn move_message(&self, root: StorageRoot, holder: u32, kind: Kind, inner: bool) -> String {
        let (b, names) = (self.s.b, &self.s.cx.names);
        let name = |l: u32| {
            let n = names.text(b.local_name[l as usize]);
            (!n.starts_with('$')).then(|| format!("`{n}`"))
        };
        let place = root
            .display(self.s)
            .unwrap_or_else(|| "a temporary".to_owned());
        let what = match (kind, inner) {
            (Kind::Elem(_), true) => "an element of a collection in it",
            (Kind::Elem(_), false) => "an element of it",
            _ => "it",
        };
        match name(holder) {
            Some(h) => format!(
                "this moves {place} while {h} refers to {what} and is used later; move it after {h}'s last use"
            ),
            None => format!(
                "this moves {place} while a reference to {what} is used later; move it after that use"
            ),
        }
    }

    /// The message of a conflict on local `root`, `inner` when the
    /// collection is a part of it.
    fn conflict_message(&self, root: StorageRoot, holder: u32, kind: Kind, inner: bool) -> String {
        let (b, names) = (self.s.b, &self.s.cx.names);
        let name = |l: u32| {
            let n = names.text(b.local_name[l as usize]);
            (!n.starts_with('$')).then(|| format!("`{n}`"))
        };
        let mut place = root
            .display(self.s)
            .unwrap_or_else(|| "a temporary".to_owned());
        if inner {
            place = format!("a collection in {place}");
        }
        match (name(holder), kind) {
            (_, Kind::Elem(_)) => self.elem_message(root, Some(holder), ElemWhat::Resize, inner),
            (Some(h), Kind::Excl) => format!(
                "this uses {place} while {h} refers to it as `&mut` and is used later; use {place} after {h}'s last use, or through {h}"
            ),
            (None, Kind::Excl) => format!(
                "this uses {place} while a `&mut` reference to it is used later; use {place} after that use"
            ),
            (Some(h), Kind::Shared) => format!(
                "this changes {place} while {h} refers to it and is used later; make the change after {h}'s last use"
            ),
            (None, Kind::Shared) => format!(
                "this changes {place} while a reference to it is used later; make the change after that use"
            ),
        }
    }
}

/// The order of a body's instructions by its blocks.
struct Order<'x, 's, 'a> {
    b: &'x Body,
    t: &'x Topology,
    cx: &'x Gen<'s, 'a>,
    /// The first loop whose written source is each node, indexed once on
    /// first use ([`Order::source_loop`]).
    loops: std::cell::OnceCell<HashMap<u32, u32>>,
}

impl Order<'_, '_, '_> {
    /// The instruction that holds `x`: the one that runs its block, else
    /// the block that lists it.
    fn up(&self, x: u32) -> Option<u32> {
        let (t, i) = (self.t, x as usize);
        if i >= t.blk.len() || t.is_root[i] {
            return None;
        }
        let p = if t.owner[i] == NONE {
            t.blk[i]
        } else {
            t.owner[i]
        };
        (p != NONE).then_some(p)
    }

    /// A loop whose written source expression made reference `i`.
    /// Its exclusive source loan covers every iteration's whole body.
    fn source_loop(&self, i: u32) -> Option<u32> {
        let b = self.b;
        let at = b.syn[i as usize];
        if at == NodeIdx::NONE || b.tags[i as usize] != Tag::Ref {
            return None;
        }
        let pool = self.cx.s.pool;
        let TyData::Ref { inner, .. } = pool.get(b.ty[i as usize]) else {
            return None;
        };
        if !matches!(pool.get(inner), TyData::Adt(AdtId::Declared(def), _) if def == self.cx.s.cx.names.known.map)
        {
            return None;
        }
        let loops = self.loops.get_or_init(|| {
            let tree = &self.cx.s.cx.src.parse.tree;
            let mut out = HashMap::default();
            for l in 0..b.tags.len() {
                if b.tags[l] != Tag::Loop || b.syn[l] == NodeIdx::NONE {
                    continue;
                }
                let node = tree.node(b.syn[l]);
                if node.kind() != SyntaxKind::ForExpr {
                    continue;
                }
                if let Some(source) = node.children().nth(1) {
                    let source = crate::elem_refs::strip_parens(source);
                    out.entry(source.index().raw()).or_insert(w(l));
                }
            }
            out
        });
        loops.get(&at.raw()).copied()
    }

    /// The loop of `for p in &xs` or `for p in &mut xs` whose element
    /// reference `Ref` `i` is: the innermost loop around it, when its
    /// place starts at a read of `xs` made before that loop, once.
    fn ref_loop(&self, i: u32) -> Option<u32> {
        let b = self.b;
        let p = b.decode_place(b.data[i as usize][0])?;
        let PlaceRoot::Value(r) = p.root else {
            return None;
        };
        let r = r.as_inst()?.0;
        if b.tags.get(r as usize) != Some(&Tag::Read) {
            return None;
        }
        let l = (self.chain(i).into_iter()).find(|&a| b.tags[a as usize] == Tag::Loop)?;
        (!self.chain(r).contains(&l)).then_some(l)
    }

    fn chain(&self, x: u32) -> Vec<u32> {
        std::iter::successors(Some(x), |&y| self.up(y))
            .take(self.t.blk.len())
            .collect()
    }

    /// Whether `y` may run after `x` along a path through local `h`'s
    /// lifetime: later in the block structure, or in a later iteration of
    /// a loop that holds both and that `h` was declared outside.
    fn hop(&self, x: u32, y: u32, h: u32) -> bool {
        let (cx, cy) = (self.chain(x), self.chain(y));
        let Some(k) = cy.iter().position(|a| cx.contains(a)) else {
            return x < y;
        };
        let lca = cy[k];
        let again = cy[k..]
            .iter()
            .any(|&l| self.b.tags[l as usize] == Tag::Loop && self.outside(h, l));
        let before = x < y || self.decides(&cx, &cy, k, lca);
        again || before && !self.apart(&cx, &cy, k, lca) && !self.ends(&cx, lca)
    }

    /// Whether `x` lies in the block that decides match `lca` and `y` in
    /// one of its arms, which runs after it whatever their order in the
    /// body: a pattern's binding (`ref.match.borrow`) is made there.
    fn decides(&self, cx: &[u32], cy: &[u32], k: usize, lca: u32) -> bool {
        let b = self.b;
        if b.tags[lca as usize] != Tag::Match || k == 0 {
            return false;
        }
        let Some(j) = cx.iter().position(|&a| a == lca).filter(|&j| j > 0) else {
            return false;
        };
        let first = b.record(b.data[lca as usize][1]).first().copied();
        Some(cx[j - 1]) == first && Some(cy[k - 1]) != first
    }

    /// Whether one of the stores `sets` of a binding runs on every path
    /// from `x` forward to `y`: a statement between theirs in a block that
    /// holds both. What the binding holds after it, it read after `x`.
    fn kills(&self, sets: &[u32], x: u32, y: u32) -> bool {
        let (cx, cy) = (self.chain(x), self.chain(y));
        let at = |c: &[u32], blk: u32| {
            let k = c.iter().position(|&a| a == blk)?;
            k.checked_sub(1).map(|j| self.t.pos[c[j] as usize])
        };
        x < y && sets.iter().any(|&s| {
            let (blk, pos) = (self.t.blk[s as usize], self.t.pos[s as usize]);
            blk != NONE
                && matches!((at(&cx, blk), at(&cy, blk)), (Some(a), Some(b)) if a < pos && pos < b)
        })
    }

    /// Whether `x` and `y` lie in two arms of a branch.
    fn apart(&self, cx: &[u32], cy: &[u32], k: usize, lca: u32) -> bool {
        let Some(j) = cx.iter().position(|&a| a == lca) else {
            return false;
        };
        if j == 0 || k == 0 {
            return false;
        }
        let (bx, by) = (cx[j - 1], cy[k - 1]);
        let b = self.b;
        match b.tags[lca as usize] {
            Tag::If | Tag::SwitchTag | Tag::SwitchInt => bx != by,
            // A match's first block decides, and its arms follow it.
            Tag::Match => {
                let first = b.record(b.data[lca as usize][1]).first().copied();
                bx != by && Some(bx) != first && Some(by) != first
            }
            _ => false,
        }
    }

    /// Whether a statement after `x`'s, in a block between `x` and `lca`,
    /// never finishes and leaves no way out of that block forward: a
    /// `return`, a `continue`, a call that never returns.
    fn ends(&self, cx: &[u32], lca: u32) -> bool {
        let b = self.b;
        cx.windows(2)
            .take_while(|p| p[0] != lca && p[1] != lca)
            .any(|p| {
                let (c, blk) = (p[0], p[1] as usize);
                b.tags[blk] == Tag::Block
                    && self.t.blk[c as usize] == p[1]
                    && (b.record(b.data[blk][0]).iter())
                        .skip(self.t.pos[c as usize] as usize + 1)
                        .any(|&s| {
                            let tag = b.tags.get(s as usize);
                            matches!(tag, Some(Tag::Return | Tag::Continue | Tag::Call))
                                && b.ty[s as usize] == Ty::NEVER
                        })
            })
    }

    /// Whether local `h` was declared outside loop `l`, so that it keeps
    /// what an iteration put in it.
    fn outside(&self, h: u32, l: u32) -> bool {
        let b = self.b;
        let decl = b.local_syn[h as usize];
        if b.local_flags[h as usize] & local_flags::PARAM != 0 || decl == NodeIdx::NONE {
            return true;
        }
        let at = b.syn[l as usize];
        if at == NodeIdx::NONE {
            return true;
        }
        let (lo, hi) = super::super::range(self.cx.s.cx.src.parse.tree.node(at));
        !(lo <= decl.raw() && decl.raw() < hi)
    }
}

/// A site loan checked by [`Gen::conflicts`]: its `Ref`, its place, its
/// kind, the locals that hold it each with its stores of a value that does
/// not, an element reference loop's loop, and whether its source resolves
/// through the binding that holds it.
type Site = (u32, Path, Kind, Vec<(u32, Vec<u32>)>, Option<u32>, bool);

/// A static index over intervals `(lo, hi, item)`: the items whose
/// interval holds a point, in `O((found + 1) log n)`, by a maximum tree
/// over the items sorted by `lo`.
#[derive(Default)]
struct Stab {
    lo: Vec<u32>,
    items: Vec<u32>,
    /// `hi + 1` of each leaf, the maximum of its children above, 0 for none.
    top: Vec<u32>,
    leaves: usize,
}

impl Stab {
    fn new(mut spans: Vec<(u32, u32, u32)>) -> Stab {
        spans.sort_stable();
        let leaves = spans.len().next_power_of_two();
        let mut top = vec![0u32; 2 * leaves];
        for (j, s) in spans.iter().enumerate() {
            top[leaves + j] = s.1.saturating_add(1);
        }
        for j in (1..leaves).rev() {
            top[j] = top[2 * j].max(top[2 * j + 1]);
        }
        Stab {
            lo: spans.iter().map(|s| s.0).collect(),
            items: spans.iter().map(|s| s.2).collect(),
            top,
            leaves,
        }
    }

    /// Adds to `out` each item whose interval holds `at`.
    fn query(&self, at: u32, out: &mut Vec<u32>) {
        let end = self.lo.partition_point(|&l| l <= at);
        let mut stack = vec![(1usize, 0usize, self.leaves)];
        while let Some((node, l, r)) = stack.pop() {
            if l >= end || self.top[node] <= at {
                continue;
            }
            if r - l == 1 {
                out.push(self.items[l]);
                continue;
            }
            let mid = usize::midpoint(l, r);
            stack.push((2 * node + 1, mid, r));
            stack.push((2 * node, l, mid));
        }
    }
}

/// Which sites an access can conflict with (`Gen::conflicts`), so it reads
/// those and not every site. A conflict needs a holder read after the
/// access ([`Order::hop`]), so a site is a candidate by its interval, from
/// its `Ref` to its holders' last read, among the sites of the access's
/// root. `hop` also holds out of order in a loop that a holder outlives, in
/// a `match` whose scrutinee holds one side and an arm the other, and an
/// element loop or a `&mut` source loop is one access for its whole body:
/// each of those containers lists the sites it can make candidates.
#[derive(Default)]
struct SiteIndex {
    /// By the root a site covers: the sites that compare it with their
    /// accesses' own root, and the rooted ones, with their sources'.
    plain: HashMap<StorageRoot, Stab>,
    rooted: HashMap<StorageRoot, Stab>,
    any_rooted: bool,
    /// By loop: the sites a holder outside it, or an element or source
    /// loop of it, ties to accesses inside it.
    loops: HashMap<u32, Vec<u32>>,
    /// By `match`: the sites made in its scrutinee block.
    arms: HashMap<u32, Vec<u32>>,
    /// By `match`: its scrutinee block, and the sites whose holders are
    /// read inside it, for accesses in that block.
    firsts: HashMap<u32, (u32, Vec<u32>)>,
}

impl SiteIndex {
    /// The candidate sites of an access at `at` to `place`, ascending.
    fn candidates(
        &self,
        order: &Order<'_, '_, '_>,
        b: &Body,
        at: u32,
        root: StorageRoot,
        resolved: Option<StorageRoot>,
    ) -> Vec<u32> {
        let mut out = Vec::new();
        if let Some(stab) = self.plain.get(&root) {
            stab.query(at, &mut out);
        }
        if let Some(stab) = resolved.and_then(|r| self.rooted.get(&r)) {
            stab.query(at, &mut out);
        }
        let chain = order.chain(at);
        // Only a loop or a `match` on the chain lists sites of its own.
        for &c in &chain {
            let tag = b.tags[c as usize];
            if tag == Tag::Loop {
                out.extend(self.loops.get(&c).into_iter().flatten());
            } else if tag == Tag::Match {
                out.extend(self.arms.get(&c).into_iter().flatten());
                if let Some((first, sites)) = self.firsts.get(&c)
                    && chain.contains(first)
                {
                    out.extend(sites);
                }
            }
        }
        out.sort_stable();
        out.dedup();
        out
    }
}

impl Gen<'_, '_> {
    /// The [`SiteIndex`] of `sites`; `reads` are each local's reads.
    /// Cost: each site's and each holder's reads' chains once, and the
    /// sites' holders: linear in them times the nesting depth.
    fn site_index(
        &self,
        order: &Order<'_, '_, '_>,
        sites: &[Site],
        reads: &[Vec<u32>],
    ) -> SiteIndex {
        let b = self.s.b;
        let bound: hd_base::HashSet<u32> = self.bound.iter().map(|x| x.0).collect();
        let mut index = SiteIndex::default();
        let (mut plain, mut rooted): (HashMap<StorageRoot, Vec<_>>, HashMap<StorageRoot, Vec<_>>) =
            Default::default();
        // The loops and matches around each local's reads.
        let mut around: HashMap<u32, Vec<u32>> = HashMap::default();
        let is_container = |c: u32| matches!(b.tags[c as usize], Tag::Loop | Tag::Match);
        for (k, (i, (root, _), _, holders, lp, is_rooted)) in sites.iter().enumerate() {
            let k = w(k);
            let chain = order.chain(*i);
            let mine: Vec<u32> = chain.iter().copied().filter(|&c| is_container(c)).collect();
            // In a match's scrutinee block, which runs before its arms.
            for (j, &c) in chain.iter().enumerate().skip(1) {
                if b.tags[c as usize] == Tag::Match
                    && b.record(b.data[c as usize][1]).first() == Some(&chain[j - 1])
                {
                    index.arms.entry(c).or_default().push(k);
                }
            }
            let mut last: Option<u32> = None;
            for (h, _) in holders {
                let end = if bound.contains(h) {
                    Some(u32::MAX)
                } else {
                    reads[*h as usize].iter().max().copied()
                };
                last = last.max(end);
                let theirs = around.entry(*h).or_insert_with(|| {
                    let mut all: Vec<u32> = (reads[*h as usize].iter())
                        .flat_map(|&u| order.chain(u))
                        .filter(|&c| is_container(c))
                        .collect();
                    all.sort_stable();
                    all.dedup();
                    all
                });
                for &c in theirs.iter() {
                    if b.tags[c as usize] == Tag::Match {
                        let first = b.record(b.data[c as usize][1]).first().copied();
                        let entry = index.firsts.entry(c);
                        entry
                            .or_insert_with(|| (first.unwrap_or(NONE), Vec::new()))
                            .1
                            .push(k);
                    }
                }
                for &c in theirs.iter().chain(&mine) {
                    if b.tags[c as usize] == Tag::Loop && order.outside(*h, c) {
                        index.loops.entry(c).or_default().push(k);
                    }
                }
            }
            for l in [*lp, order.source_loop(*i).filter(|_| !holders.is_empty())]
                .into_iter()
                .flatten()
            {
                index.loops.entry(l).or_default().push(k);
            }
            if let Some(hi) = last {
                let into = if *is_rooted { &mut rooted } else { &mut plain };
                into.entry(*root).or_default().push((*i, hi, k));
            }
            index.any_rooted |= *is_rooted;
        }
        index.plain = plain.into_iter().map(|(r, v)| (r, Stab::new(v))).collect();
        index.rooted = rooted.into_iter().map(|(r, v)| (r, Stab::new(v))).collect();
        for l in index.loops.values_mut() {
            l.sort_stable();
            l.dedup();
        }
        for l in index.arms.values_mut() {
            l.sort_stable();
            l.dedup();
        }
        for (_, l) in index.firsts.values_mut() {
            l.sort_stable();
            l.dedup();
        }
        index
    }
}
