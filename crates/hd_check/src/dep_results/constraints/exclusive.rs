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
//! (`ref.elem.access.length`, `ref.elem.access.exclusive`): a `&` one conflicts
//! with a change of the collection or of a place holding it, and with a
//! `&mut` into it; a `&mut` one also with any use of the collection or of
//! a place holding it, and with any reference into it. Reads and stores
//! of its elements stay apart.

use hd_base::{DefId, HashMap, HashSet, NodeIdx, SliceSort as _};
use hd_tir::ir::{
    Body, Callee, NONE, PlaceRoot, Proj, Ref, Role, Tag, Topology, Word, local_flags, slots,
};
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

/// What a site loan excludes (`ref.excl.shared`, `ref.excl.mut`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Shared,
    Excl,
}

/// A site loan of `call_conflicts`: its id, its `Ref`, the place a call's
/// result holds after that call, and its place.
type SiteLoan = (u32, u32, Option<(usize, Path)>, Path);

/// What `Gen::call_conflicts` reads of the whole body, built once per
/// body (#2134): the writes, moves and uses of places, each sorted by where it happens, so the accesses between an
/// argument and its call are one binary search and the window itself.
struct CallTables {
    /// `Gen::writes`, by where each write happens.
    writes: Vec<(u32, Path, u32)>,
    /// `Gen::moves`, by instruction.
    moves: Vec<(u32, Path)>,
    /// `Gen::accesses`, by instruction.
    touches: Vec<(u32, u32)>,
}

/// Whether instruction `i` may write a place, as [`Gen::writes`] lists:
/// a store, or a `&mut` taken or passed on.
pub(in crate::dep_results) fn writes_place(pool: Types<'_>, b: &Body, i: usize) -> bool {
    match b.tags[i] {
        Tag::Store => true,
        Tag::Ref | Tag::Read => is_mut(pool, b.ty[i]),
        _ => false,
    }
}

/// The entries of `xs`, sorted by `key`, with `lo < key < hi`.
fn window<T>(xs: &[T], key: impl Fn(&T) -> u32, lo: u32, hi: u32) -> &[T] {
    let a = xs.partition_point(|x| key(x) <= lo);
    let b = xs.partition_point(|x| key(x) < hi).max(a);
    crate::work::scan_work(b - a);
    &xs[a..b]
}

/// The site loans one argument holds, as indexes into `call_conflicts`'
/// list, ascending.
#[derive(Clone, Default)]
struct Held {
    sites: Vec<u32>,
}

/// The sorted union of `lists`, for a value whose regions reach several
/// components.
fn merge_held<'x>(lists: impl Iterator<Item = &'x Held>) -> Held {
    let mut out = Held::default();
    for h in lists {
        out.sites.extend_from_slice(&h.sites);
    }
    out.sites.sort_stable();
    out.sites.dedup();
    out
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

/// The place `Ref` or `Read` `i` borrows.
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
/// (`ref.excl.call`).
fn loan_path(s: &Inputs<'_>, i: u32) -> Option<(Path, Kind)> {
    let excl = is_mut(s.pool, s.b.ty[i as usize]);
    let path = raw_loan_path(s, i)?;
    Some((path, if excl { Kind::Excl } else { Kind::Shared }))
}

/// The place a call's result holds for loan `i`, a site of `loan_path`:
/// the call that takes `i` and the place extended by the steps the
/// callee's result paths name for that argument (`ref.result.path.caller`).
/// While the call runs, `i` still covers its whole place.
fn held_path(s: &Inputs<'_>, i: u32, (l, path): &Path) -> Option<(usize, Path)> {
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
    passed_pointer(s, u).is_some_and(|(_, found)| found == root)
}

/// A passed pointer's normalized read and storage root, independent of
/// which other argument lends its pointee.
fn passed_pointer(s: &Inputs<'_>, u: u32) -> Option<(u32, StorageRoot)> {
    let b = s.b;
    if !matches!(
        s.pool.get(*b.ty.get(u as usize)?),
        TyData::Ref { counted: true, .. }
    ) {
        return None;
    }
    let read = pointer_read(b, u);
    if b.tags.get(read as usize) != Some(&Tag::Read) {
        return None;
    }
    let (root, path) = path_of(s, b.data[read as usize][0])?;
    path.is_empty().then_some((read, root))
}

/// Argument `u` past its coercions: the read a passed pointer is.
fn pointer_read(b: &Body, u: u32) -> u32 {
    let mut v = u;
    while (v as usize) < b.tags.len()
        && b.tags[v as usize] == Tag::Coerce
        && b.row_adaptation(v as usize).is_none()
    {
        v = b.data[v as usize][0];
    }
    v
}

/// Whether call `c` passes argument `u` to a parameter whose declared
/// type is a type parameter whose bounds, supertraits included, declare
/// no method: the callee can only move, store or drop the value, so a
/// pointer passed there reaches nothing (`ref.excl.args.pointer.opaque`).
/// A lifetime or a marker trait such as `Copy` is no such bound.
fn opaque_param(s: &Inputs<'_>, c: usize, u: u32) -> bool {
    use hd_resolve::ItemData;
    let b = s.b;
    let mut at = None;
    slots(b, c, |_, v, word| {
        if v == u
            && let Word::Value(Role::Arg(k)) = word
        {
            at = Some(k as usize);
        }
    });
    // A function value's call names no declaration.
    if !matches!(b.tags[c], Tag::Call | Tag::Await) {
        return false;
    }
    let def = match b.callee(c) {
        Some(Callee::Item { def, .. }) => def,
        Some(Callee::TraitMethod { method, .. }) => method,
        None => return false,
    };
    let find = |d: DefId| s.cx.lookup.item(d);
    let Some((k, sig)) = at.zip(find(def).and_then(|it| it.sig())) else {
        return false;
    };
    let Some(&(_, declared)) = sig.params.get(k) else {
        return false;
    };
    let TyData::Param(p) = s.pool.get(declared) else {
        return false;
    };
    let Some(item) = find(p.owner) else {
        return false;
    };
    let is_trait = matches!(item.data, ItemData::Trait(_));
    // A trait's `Self` is bounded by the trait itself.
    if is_trait && p.index == 0 {
        return !hd_resolve::iface::trait_declares_methods(s.pool, &find, p.owner);
    }
    let generics = item.sig().map_or(&item.generics[..], |g| &g.generics[..]);
    let Some(g) = generics.get(usize::from(p.index) - usize::from(is_trait)) else {
        return false;
    };
    !g.row
        && g.bounds.iter().all(|&bound| {
            s.pool
                .trait_value(bound)
                .is_some_and(|(d, _)| !hd_resolve::iface::trait_declares_methods(s.pool, &find, d))
        })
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
            let a = b.data[i][0];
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
    /// Per loan, the temporaries that hold it, each with its last user:
    /// the values no store keeps, such as a call's result, whose regions
    /// hold a site loan (`ref.excl.call`, `ref.excl.live`). Each solved
    /// component's site loans are listed once.
    /// Cost: one pass over the body, plus the loans each value holds.
    fn temporaries(&self, sol: &Solution) -> Vec<Vec<(u32, u32)>> {
        let b = self.s.b;
        crate::work::scan_work(b.tags.len());
        let mut last_user = vec![NONE; b.tags.len()];
        for j in 0..b.tags.len() {
            slots(b, j, |_, v, word| {
                if matches!(word, Word::Value(_)) && (v as usize) < j {
                    last_user[v as usize] = w(j);
                }
            });
        }
        let is_site: Vec<bool> = (self.loans.iter())
            .map(|o| matches!(o, Origin::Site(_)))
            .collect();
        let mut by_comp: HashMap<u32, Vec<u32>> = HashMap::default();
        let mut out = vec![Vec::new(); self.loans.len()];
        for (u, &user) in last_user.iter().enumerate() {
            // A value a store keeps is held by the place's local instead.
            if user == NONE || b.tags[u] == Tag::Store || b.tags[user as usize] == Tag::Store {
                continue;
            }
            let Some((regions, _)) = self.val(w(u)) else {
                continue;
            };
            for g in regions {
                let sites = by_comp
                    .entry(sol.component(g))
                    .or_insert_with(|| (sol.loans(g)).filter(|&l| is_site[l as usize]).collect());
                for &l in sites.iter() {
                    let held: &mut Vec<(u32, u32)> = &mut out[l as usize];
                    if held.last().map(|x| x.0) != Some(w(u)) {
                        held.push((w(u), user));
                    }
                }
            }
        }
        out
    }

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
    /// a binding or a temporary that holds the site is still read.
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
        };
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
        let temps_by = self.temporaries(sol);
        for (loan, o) in self.loans.iter().enumerate() {
            let Origin::Site(i) = *o else { continue };
            let Some((mut place, kind)) = loan_path(self.s, i) else {
                continue;
            };
            // Global accesses outside one call retain their run-time checks
            // (`ref.excl.alias.global`); only call argument overlaps are static.
            if matches!(place.0, StorageRoot::Global(..)) {
                continue;
            }
            if let Some((_, p)) = held_path(self.s, i, &place) {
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
            let temps: Vec<(u32, u32)> = (temps_by[loan].iter())
                .copied()
                .filter(|&(v, _)| v != i)
                .collect();
            if holders.is_empty() && temps.is_empty() {
                continue;
            }
            sites.push(Site {
                at: i,
                place,
                kind,
                holders,
                temps,
            });
        }
        if sites.is_empty() {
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
        let needs_uses = sites.iter().any(|s| s.kind == Kind::Excl);
        let touches = needs_uses
            .then(|| self.accesses())
            .into_iter()
            .flatten()
            .filter_map(|(i, word)| {
                let root = path_root(self.s, word)?;
                if !index.candidates(&order, b, i, root).iter().any(|&k| {
                    let s = &sites[k as usize];
                    s.place.0 == root && s.kind == Kind::Excl
                }) {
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
                              (root, path): &Path,
                              at: u32,
                              access: Access,
                              cands: &[u32]| {
            for &k in cands {
                let Site {
                    at: i,
                    place: (r, sp),
                    kind,
                    holders,
                    temps,
                } = &sites[k as usize];
                let (i, kind) = (*i, *kind);
                if r != root
                    || !overlap(sp, path)
                    || i == wi
                    || access == Access::Use && kind != Kind::Excl
                {
                    continue;
                }
                for (h, other) in holders {
                    let h = *h;
                    if !order.hop(i, at, h) || order.kills(other, i, at) {
                        continue;
                    }
                    let live =
                        |u: u32| order.hop(at, u, h) && !order.kills(&sets[h as usize], at, u);
                    // A closure parameter at a call's lifetime holds its
                    // loan until the call ends, so for the rest of the
                    // closure's body (`fn.closure.lifetime.call`).
                    let held = (self.bound.iter())
                        .any(|x| x.0 == h && (x.2.0..x.2.1).contains(&b.syn[wi as usize].raw()));
                    if held || reads[h as usize].iter().any(|&u| live(u)) {
                        return Some(if access == Access::Move {
                            self.move_message(*root, Some(h))
                        } else {
                            self.conflict_message(*root, Some(h), kind)
                        });
                    }
                }
                // A temporary that holds the site, such as a receiver an
                // `index_mut` call returned, holds it from its evaluation
                // to its last use, within one evaluation: an access in
                // between conflicts (`ref.excl.call`, `ref.excl.live`).
                if temps.iter().any(|&(v, user)| {
                    v != wi && order.flows(i, v) && order.flows(v, at) && order.before_use(at, user)
                }) {
                    return Some(if access == Access::Move {
                        self.move_message(*root, None)
                    } else {
                        self.conflict_message(*root, None, kind)
                    });
                }
            }
            None
        };
        for (wi, place, at, access) in moves.chain(writes).chain(touches) {
            let node = b.syn[wi as usize];
            if node == NodeIdx::NONE || out.iter().any(|x| nests(range(x.0), range(node))) {
                continue;
            }
            let cands = index.candidates(&order, b, at, place.0);
            crate::work::loan_pairs(cands.len());
            if let Some(msg) = first_conflict(wi, &place, at, access, &cands) {
                out.push((node, msg));
            }
        }
        out
    }

    pub(super) fn call_conflicts(
        &self,
        sol: &Solution,
        found: &[(NodeIdx, String)],
    ) -> Vec<(NodeIdx, String)> {
        let b = self.s.b;
        let range = |n: NodeIdx| super::super::range(self.s.cx.src.parse.tree.node(n));
        // Each site loan: its id, its `Ref`, the place a call's result
        // holds after that call, which covers only its result path, and
        // its place.
        let sites: Vec<SiteLoan> = (self.loans.iter().enumerate())
            .filter_map(|(loan, o)| match *o {
                Origin::Site(i) => {
                    let (p, _) = loan_path(self.s, i)?;
                    Some((w(loan), i, held_path(self.s, i, &p), p))
                }
                _ => None,
            })
            .collect();
        // Each loan's place in `sites`, so an argument's loans are read
        // from its regions' values, never by a scan of every loan per
        // argument.
        let mut slot = vec![None; self.loans.len()];
        for (k, x) in sites.iter().enumerate() {
            slot[x.0 as usize] = Some(w(k));
        }
        // Per solved component an argument reaches, the loans its value
        // holds: `lists[by_comp[c]]`.
        let (mut by_comp, mut lists): (HashMap<u32, u32>, Vec<Held>) = Default::default();
        let mut tables: Option<CallTables> = None;
        let mut out: Vec<(NodeIdx, String)> = Vec::new();
        let tables_of = || {
            let mut writes = self.writes(&self.users());
            writes.sort_stable_by_key(|x| x.2);
            CallTables {
                writes,
                moves: self.moves(),
                touches: self.accesses(),
            }
        };
        // Activation facts identify a local `&mut self` borrow, not an
        // ordinary counted value. Index once per body, not per argument.
        let receivers: HashMap<u32, u32> = self
            .s
            .lent
            .iter()
            .filter_map(|&(arg, mutable, call)| (mutable && call != NONE).then_some((call, arg)))
            .collect();
        for c in 0..b.tags.len() {
            if !matches!(b.tags[c], Tag::Call | Tag::CallValue | Tag::Await)
                || b.syn[c] == NodeIdx::NONE
            {
                continue;
            }
            let (lo, hi) = range(b.syn[c]);
            if found.iter().any(|x| (lo..hi).contains(&range(x.0).0)) {
                continue;
            }
            let mut args = Vec::new();
            slots(b, c, |_, v, word| {
                if matches!(word, Word::Value(_)) && (v as usize) < c {
                    args.push(v);
                }
            });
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
            // Membership only: classify each argument once per call;
            // diagnostics still follow argument order. Each member is an
            // empty-path counted-pointer read. Root filtering stays below.
            let opaque: HashSet<u32> = args
                .iter()
                .filter_map(|&u| {
                    let (read, _) = passed_pointer(self.s, u)?;
                    opaque_param(self.s, c, u).then_some(read)
                })
                .collect();
            for &v in &args {
                let Some(((root, path), kind)) = loan_path(self.s, v) else {
                    continue;
                };
                // A pointer passed where the callee cannot dereference it
                // lends nothing (`ref.excl.args.pointer.opaque`).
                if b.tags[pointer_read(b, v) as usize] == Tag::Read
                    && passes_pointer(self.s, v, root)
                    && opaque.contains(&pointer_read(b, v))
                {
                    continue;
                }
                let excl = kind == Kind::Excl;
                let hit = |q: &Path| q.0 == root && overlap(&path, &q.1);
                let mut hits = Vec::new();
                let cw = w(c);
                // A `&`: a write or a move in a later argument, in the
                // order the body lists them.
                let mut moving = false;
                if !excl {
                    let mut later: Vec<(u32, u32)> = window(&t.writes, |x| x.2, v, cw)
                        .iter()
                        .filter(|(_, q, _)| hit(q))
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
                // A pointer passed to a type parameter with no method to
                // call is no access, so neither is its read of the
                // pointer (`ref.excl.args.pointer.opaque`).
                // Preserve written/field references. A Read gains this
                // check only as this call's borrowed receiver of exactly
                // this pointer's pointee, never as a counted value argument
                // or a receiver reached through a separate pointer field.
                let receiver = receivers.get(&w(c)).copied() == Some(v) && path.len() == 1;
                let pointers = excl
                    && path.first() == Some(&Proj::Deref)
                    && (b.tags[v as usize] == Tag::Ref || receiver);
                if pointers {
                    hits.extend(
                        (args.iter())
                            .filter(|&&u| {
                                u != v
                                    && passes_pointer(self.s, u, root)
                                    && !opaque.contains(&pointer_read(b, u))
                            })
                            .copied(),
                    );
                }
                if excl && site(self.s, v) {
                    hits.extend(
                        self.touched_paths(t, v, cw, root)
                            .filter(|(i, q)| hit(q) && !(pointers && opaque.contains(i)))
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

    /// The lists of the site loans value `u` holds, one per solved
    /// component its regions reach, as indexes into `lists`. A
    /// component's list is made once, from its value's loans and `slot`,
    /// each loan's place in `call_conflicts`' site list, so its loans are
    /// read once per body.
    fn held_lists(
        &self,
        sol: &Solution,
        u: u32,
        slot: &[Option<u32>],
        (by_comp, lists): (&mut HashMap<u32, u32>, &mut Vec<Held>),
    ) -> Vec<u32> {
        let mut out: Vec<u32> = (self.val(u).map_or_default(|x| x.0).into_iter())
            .map(|g| {
                *by_comp.entry(sol.component(g)).or_insert_with(|| {
                    let mut h = Held::default();
                    crate::work::scan_work(1);
                    h.sites
                        .extend(sol.loans(g).filter_map(|l| slot[l as usize]));
                    lists.push(h);
                    w(lists.len() - 1)
                })
            })
            .collect();
        out.sort_stable();
        out.dedup();
        out
    }

    /// The message of a move of local `root` or a part of it while a
    /// loan of it that `holder`, or a temporary, holds is live
    /// (`ref.excl.move`).
    fn move_message(&self, root: StorageRoot, holder: Option<u32>) -> String {
        let (b, names) = (self.s.b, &self.s.cx.names);
        let name = |l: Option<u32>| {
            let n = names.text(b.local_name[l? as usize]);
            (!n.starts_with('$')).then(|| format!("`{n}`"))
        };
        let place = root
            .display(self.s)
            .unwrap_or_else(|| "a temporary".to_owned());
        match name(holder) {
            Some(h) => format!(
                "this moves {place} while {h} refers to it and is used later; move it after {h}'s last use"
            ),
            None => format!(
                "this moves {place} while a reference to it is used later; move it after that use"
            ),
        }
    }

    /// The message of a conflict on local `root` with a loan of kind
    /// `kind` that `holder`, or a temporary, holds.
    fn conflict_message(&self, root: StorageRoot, holder: Option<u32>, kind: Kind) -> String {
        let (b, names) = (self.s.b, &self.s.cx.names);
        let name = |l: Option<u32>| {
            let n = names.text(b.local_name[l? as usize]);
            (!n.starts_with('$')).then(|| format!("`{n}`"))
        };
        let place = root
            .display(self.s)
            .unwrap_or_else(|| "a temporary".to_owned());
        match (name(holder), kind) {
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

    fn chain(&self, x: u32) -> Vec<u32> {
        std::iter::successors(Some(x), |&y| self.up(y))
            .take(self.t.blk.len())
            .collect()
    }

    /// Whether `y` may run after `x` along a path through local `h`'s
    /// lifetime: later in the block structure, or in a later iteration of
    /// a loop that holds both and that `h` was declared outside.
    fn hop(&self, x: u32, y: u32, h: u32) -> bool {
        self.after(x, y, |l| self.outside(h, l))
    }

    /// Whether `y` may run after `x` in one evaluation: later in the block
    /// structure, with no loop iteration between them, as a temporary
    /// lives from its evaluation to its last use.
    fn flows(&self, x: u32, y: u32) -> bool {
        self.after(x, y, |_| false)
    }

    /// [`Self::hop`] where `carries(l)` says whether loop `l` carries what
    /// one iteration made into the next.
    fn after(&self, x: u32, y: u32, carries: impl Fn(u32) -> bool) -> bool {
        let (cx, cy) = (self.chain(x), self.chain(y));
        let Some(k) = cy.iter().position(|a| cx.contains(a)) else {
            return x < y;
        };
        let lca = cy[k];
        let again = cy[k..]
            .iter()
            .any(|&l| self.b.tags[l as usize] == Tag::Loop && carries(l) && !self.leaves(&cx, l));
        // A match's arms run after the block that decides it, wherever
        // the body lists them.
        let before = if self.decides(&cx, &cy, k, lca) {
            true
        } else if let Some(j) = cx.iter().position(|&a| a == lca)
            && self.decides(&cy, &cx, j, lca)
        {
            false
        } else {
            x < y
        };
        again || before && !self.apart(&cx, &cy, k, lca) && !self.ends(&cx, lca)
    }

    /// Whether access `at` runs before instruction `user` uses its operand:
    /// earlier in the block structure, and not in a block `user` runs
    /// after it has taken the operand, as a `match` takes its scrutinee
    /// before its arms and an `if` its condition before its branches.
    fn before_use(&self, at: u32, user: u32) -> bool {
        if !self.flows(at, user) {
            return false;
        }
        let chain = self.chain(at);
        let Some(j) = chain.iter().position(|&c| c == user) else {
            return true;
        };
        let b = self.b;
        j > 0
            && b.tags[user as usize] == Tag::Match
            && b.record(b.data[user as usize][1]).first() == Some(&chain[j - 1])
    }

    /// Whether a statement after `x`'s, in a block between `x` and loop
    /// `l`, leaves `l` on every path: a `return`, a call that never
    /// returns, or a `break` with no inner loop between it and `l`. Such
    /// an `x` never reaches `l`'s next iteration.
    fn leaves(&self, cx: &[u32], l: u32) -> bool {
        let b = self.b;
        let Some(end) = cx.iter().position(|&a| a == l) else {
            return false;
        };
        (0..end.saturating_sub(1)).any(|j| {
            let (c, blk) = (cx[j], cx[j + 1] as usize);
            let inner = cx[j + 1..end]
                .iter()
                .any(|&a| b.tags[a as usize] == Tag::Loop);
            b.tags[blk] == Tag::Block
                && self.t.blk[c as usize] == cx[j + 1]
                && (b.record(b.data[blk][0]).iter())
                    .skip(self.t.pos[c as usize] as usize + 1)
                    .any(|&s| {
                        b.ty[s as usize] == Ty::NEVER
                            && match b.tags[s as usize] {
                                Tag::Return | Tag::Call => true,
                                Tag::Break => !inner,
                                _ => false,
                            }
                    })
        })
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
    /// from `x` forward to `y` (`ref.excl.live`): a statement before `y`'s
    /// in a block that holds `y`, and after `x`'s when that block holds
    /// `x` earlier than `y`. A path enters a block at its first statement,
    /// so one from outside it, or one that reaches `y` in a later
    /// iteration of a loop around it, runs the store first. What the
    /// binding holds after it, it read after `x`, as an assignment kills
    /// the loans of the local it overwrites in Rust's NLL. Cost: the two
    /// chains, then each store once.
    fn kills(&self, sets: &[u32], x: u32, y: u32) -> bool {
        let (cx, cy) = (self.chain(x), self.chain(y));
        let at = |c: &[u32], blk: u32| {
            let k = c.iter().position(|&a| a == blk)?;
            k.checked_sub(1).map(|j| self.t.pos[c[j] as usize])
        };
        sets.iter().any(|&s| {
            let (blk, pos) = (self.t.blk[s as usize], self.t.pos[s as usize]);
            blk != NONE
                && match (at(&cx, blk), at(&cy, blk)) {
                    (Some(a), Some(b)) if a < b => a < pos && pos < b,
                    (Some(a), Some(b)) => a > b && pos < b,
                    (None, Some(b)) => !cx.contains(&blk) && pos < b,
                    _ => false,
                }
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
    /// what an iteration put in it. A local declared at the loop itself,
    /// such as a `for` loop's cursor, is set before its first iteration.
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
        decl == at || !(lo <= decl.raw() && decl.raw() < hi)
    }
}

/// A site loan checked by [`Gen::conflicts`].
struct Site {
    /// Its `Ref`.
    at: u32,
    place: Path,
    kind: Kind,
    /// The locals that hold it, each with its stores of a value that does
    /// not.
    holders: Vec<(u32, Vec<u32>)>,
    /// The temporaries that hold it, each with its last user.
    temps: Vec<(u32, u32)>,
}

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
    /// By the root a site covers: the sites, by the span from the site to
    /// its holders' last read.
    plain: HashMap<StorageRoot, Stab>,
    /// By loop: the sites a holder outside it ties to accesses inside it.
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
    ) -> Vec<u32> {
        let mut out = Vec::new();
        if let Some(stab) = self.plain.get(&root) {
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
        let mut plain: HashMap<StorageRoot, Vec<_>> = HashMap::default();
        // The loops and matches around each local's reads.
        let mut around: HashMap<u32, Vec<u32>> = HashMap::default();
        let is_container = |c: u32| matches!(b.tags[c as usize], Tag::Loop | Tag::Match);
        for (k, site) in sites.iter().enumerate() {
            let (k, i, root) = (w(k), site.at, site.place.0);
            let (holders, temps) = (&site.holders, &site.temps);
            let chain = order.chain(i);
            let mine: Vec<u32> = chain.iter().copied().filter(|&c| is_container(c)).collect();
            // In a match's scrutinee block, which runs before its arms.
            for (j, &c) in chain.iter().enumerate().skip(1) {
                if b.tags[c as usize] == Tag::Match
                    && b.record(b.data[c as usize][1]).first() == Some(&chain[j - 1])
                {
                    index.arms.entry(c).or_default().push(k);
                }
            }
            let mut last: Option<u32> = temps.iter().map(|x| x.1).max();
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
            if let Some(hi) = last {
                plain.entry(root).or_default().push((i, hi, k));
            }
        }
        index.plain = plain.into_iter().map(|(r, v)| (r, Stab::new(v))).collect();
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
