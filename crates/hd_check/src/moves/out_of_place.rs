//! Moves out of a place behind a reference (`ref.move.out-of-place`,
//! #1144): a read of a value that is not copied, through a `&T` or a
//! `&mut T`, where the value moves, is `move-out-of-place` (Rust's
//! "cannot move out of `*r`"). The reference does not own the value, so
//! the read would give a second copy of a `&mut`. A borrow, `&*r`, or a
//! site that reborrows (`ref.move.reborrow`) reads nothing out. So is a read
//! that moves a binding or a field of one out of the closure that captures it
//! (`ref.move.out-of-place.capture`): a closure may run any number of times.
//! So is one out of a top-level binding (`ref.move.out-of-place.global`),
//! which every function may read.

use hd_base::{HashMap, HashSet, LocalId, SliceSort as _};
use hd_diag::Code;
use hd_resolve::ItemData;
use hd_tir::ir::paths::{PathId, Paths};
use hd_tir::ir::{Body, NONE, Place, PlaceRoot, Proj, Role, Tag, Word, slots};
use hd_types::AdtId;
use hd_types::{Ty, TyData};

use super::{Uses, local_of, w};
use crate::body::Ck;
use hd_base::StageResult;

/// Each value's users, with the role of each use.
pub(super) fn users_of(b: &Body) -> Vec<Vec<(u32, Role)>> {
    let n = b.len();
    let mut users: Vec<Vec<(u32, Role)>> = vec![Vec::new(); n];
    for i in 0..n {
        slots(b, i, |_, v, word| {
            if let Word::Value(role) = word
                && hd_tir::ir::Ref(v).as_inst().is_some()
                && (v as usize) < n
            {
                users[v as usize].push((w(i), role));
            }
        });
    }
    users
}

/// The reads of each whole hidden local, and the hidden locals a `Ref`
/// lends whole: a new object that holds its value for a borrow, as a
/// `&self` receiver's or an `==` operand's does.
pub(super) fn hidden_reads_of(
    b: &Body,
    hidden: &[bool],
) -> (HashMap<LocalId, Vec<u32>>, HashSet<LocalId>) {
    let mut reads: HashMap<LocalId, Vec<u32>> = HashMap::default();
    let mut held = HashSet::default();
    for i in 0..b.len() {
        let whole = |i: usize| match local_of(b, b.data[i][0]) {
            Some((l, true)) if hidden[l.idx()] => Some(l),
            _ => None,
        };
        // Only whole-local reads and references matter here.
        let tag = b.tags[i];
        if tag != Tag::Read && tag != Tag::Ref {
            continue;
        }
        let Some(l) = whole(i) else { continue };
        if tag == Tag::Read {
            reads.entry(l).or_default().push(w(i));
        } else {
            held.insert(l);
        }
    }
    (reads, held)
}

/// What a place reads through: a binding, read directly or through a
/// value that reads it whole, a top-level binding, or another value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Root {
    Local(LocalId),
    Global(hd_base::DefId),
    Value(u32),
}

fn root_of(b: &Body, root: PlaceRoot) -> Root {
    let whole = |i: usize| {
        (i < b.len() && b.tags[i] == Tag::Read)
            .then(|| local_of(b, b.data[i][0]))
            .flatten()
    };
    match root {
        PlaceRoot::Local(l) => Root::Local(l),
        PlaceRoot::Value(r) => match whole(r.0 as usize) {
            Some((l, true)) => Root::Local(l),
            _ => Root::Value(r.0),
        },
        PlaceRoot::Global(def, _) => Root::Global(def),
        PlaceRoot::Ptr(_) => Root::Value(NONE),
    }
}

/// Where a read that must not move reads from.
#[derive(Clone, Copy)]
enum From {
    /// A place behind a reference of this kind.
    Reference(RefKind),
    /// A binding the read's closure captures.
    Capture,
    /// A binding a closure shares through a cell, read in its scope.
    Cell,
    /// A guard's twin of its arm's binding (`flow.match.guard.borrow`).
    Guard,
    /// An earlier parameter in a default expression, which its call lends
    /// (`fn.default.earlier-borrows`).
    Earlier,
    /// A top-level binding, which every function may read.
    Global(hd_base::DefId),
}

/// The reference a place is behind: `&T`, `&mut T`, or a counted `*T`
/// or `*mut T`.
#[derive(Clone, Copy)]
struct RefKind {
    mutable: bool,
    counted: bool,
}

impl RefKind {
    /// The reference as written: `&`, `&mut`, `*` or `*mut`.
    fn spelling(self) -> &'static str {
        match (self.counted, self.mutable) {
            (false, false) => "&",
            (false, true) => "&mut",
            (true, false) => "*",
            (true, true) => "*mut",
        }
    }
}

/// Each closure's captures, as (sub-body, local), sorted.
/// A crossing closure runs once, so moving out of its captures is
/// allowed (`fn.crossing.move-out`); it is left out.
fn captures_of(b: &Body, crossing: &[u32]) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for i in 0..b.len() {
        if b.tags[i] == Tag::Closure
            && !b.is_instantiation(i)
            && !crossing.contains(&w(i))
            && let [start, len, ..] = *b.record(b.data[i][1])
        {
            for c in start..start.saturating_add(len) {
                if let Some(&l) = b.cap_local.get(c as usize) {
                    out.push((b.data[i][0], w(l.idx())));
                }
            }
        }
    }
    out.sort_stable();
    out.dedup();
    out
}

/// The locals a closure captures that own their value: one whose value
/// is not copied lives in a cell the closure shares (`fn.capture.cell`;
/// the checker's capture modes), so its scope reads it there too. A
/// local reference is captured as itself.
/// A crossing closure's captures are copied or moved, never shared
/// (`fn.crossing.mode`).
pub(super) fn shared_of(b: &Body, pool: hd_types::Types<'_>, crossing: &[u32]) -> Vec<bool> {
    let mut taken = vec![false; b.cap_local.len()];
    for &i in crossing {
        if let [start, len, ..] = *b.record(b.data[i as usize][1]) {
            for c in start..start.saturating_add(len) {
                if let Some(t) = taken.get_mut(c as usize) {
                    *t = true;
                }
            }
        }
    }
    let mut out = vec![false; b.local_ty.len()];
    for (c, l) in b.cap_local.iter().enumerate() {
        if !taken[c] {
            out[l.idx()] = !crate::local_refs::holds_local_ref(pool, b.local_ty[l.idx()]);
        }
    }
    out
}

/// Where place `p` of a read in sub-body `sub`, all of, or a field or
/// payload of, a local, reads from: a binding that sub-body captures, or
/// a variable a closure shares (`shared`).
fn captured(
    captures: &[(u32, u32)],
    shared: &[bool],
    sub: u32,
    root: Root,
    p: &Place,
) -> Option<From> {
    let Root::Local(l) = root else {
        return None;
    };
    if !(p.proj.iter()).all(|x| matches!(x, Proj::Field(_) | Proj::Variant(_))) {
        return None;
    }
    if captures.binary_search(&(sub, w(l.idx()))).is_ok() {
        Some(From::Capture)
    } else {
        shared[l.idx()].then_some(From::Cell)
    }
}

impl Ck<'_, '_> {
    /// Which locals are hidden: a call's `$ref` and the like hold a value
    /// for the checker's own lowering, and are not bindings.
    pub(super) fn hidden_locals(&self, b: &Body) -> Vec<bool> {
        (b.local_name.iter())
            .map(|&s| self.cx.names.text(s).starts_with('$'))
            .collect()
    }

    /// Which locals are a guard's twins of its arm's bindings
    /// (`flow.match.guard.borrow`).
    pub(super) fn guard_twins_of(&self, b: &Body) -> Vec<bool> {
        let mut twin = vec![false; b.local_ty.len()];
        for g in &self.spec.guard_bindings {
            twin[g.twin.idx()] = true;
        }
        twin
    }

    /// `flow.match.guard.borrow`: while a guard runs, each twin reads its
    /// payload in place, so the guard may not assign, mutably borrow or
    /// move a place that overlaps it (Rust's fake borrows): such an access
    /// is `conflicting-access`, reported once per twin. A twin of a value
    /// the match itself made, a call's result, reads a place nothing else
    /// names. A closure the guard makes may not capture a twin, which
    /// would share it in a cell (`fn.capture.cell`): `move-out-of-place`.
    /// Cost: per twin, its guard's instructions.
    pub(crate) fn check_guard_views(&mut self, cx: &mut Uses) {
        if self.spec.guard_bindings.is_empty() && self.spec.match_guards.is_empty() {
            return;
        }
        cx.follow(self.b.body(), true);
        let mut paths = GuardPaths::default();
        let mut found = self.guard_changes(cx, &mut paths);
        let matched = found.len();
        let views = self.spec.guard_bindings.clone();
        let mut captured: Vec<(usize, LocalId)> = Vec::new();
        for g in views {
            let b = self.b.body();
            let r = g.read.0 as usize;
            if let Some(i) = (r + 1..=g.end as usize).find(|&i| {
                b.tags[i] == Tag::Closure
                    && !b.is_instantiation(i)
                    && b.record(b.data[i][1])
                        .first()
                        .zip(b.record(b.data[i][1]).get(1))
                        .is_some_and(|(&start, &len)| {
                            (start..start + len)
                                .any(|c| b.cap_local.get(c as usize) == Some(&g.twin))
                        })
            }) {
                captured.push((i, g.twin));
            }
            let viewed = (b.tags[r] == Tag::Read)
                .then(|| paths.local(b, b.data[r][0]))
                .flatten();
            let Some((l, viewed)) = viewed else { continue };
            for i in r + 1..=g.end as usize {
                let what = match b.tags[i] {
                    Tag::Store => "assigns",
                    Tag::Ref if b.data[i][1] & hd_tir::ir::ref_word::MUT != 0 => "mutably borrows",
                    Tag::Read if !cx.copied[i] && self.moves(cx, w(i)) => "moves",
                    _ => continue,
                };
                if let Some((m, p)) = paths.local(b, b.data[i][0])
                    && m == l
                    && paths.table.may_alias_storage(p, viewed)
                {
                    // `flow.match.guard.borrow.matched` reported it.
                    if !found.iter().any(|f| f.0 == i) {
                        found.push((i, what));
                    }
                    break;
                }
            }
        }
        for (k, (i, what)) in found.into_iter().enumerate() {
            let at = self.b.body().syn[i];
            if at == hd_base::NodeIdx::NONE {
                continue;
            }
            let msg = if k < matched {
                format!(
                    "this {what} the value the match reads while its guard runs; when the guard is false, the next arm matches that same value. Change it in the arm, or before the match"
                )
            } else {
                format!(
                    "this {what} the value the match tests while its guard reads a binding of it in place; the arm takes the binding once the guard holds. Change the value in the arm, or before the match"
                )
            };
            let node = self.cx.src.parse.tree.node(at);
            self.err(Code::ConflictingAccess, node, &msg);
        }
        for (i, twin) in captured {
            let at = self.b.body().syn[i];
            if at == hd_base::NodeIdx::NONE {
                continue;
            }
            let name = self
                .cx
                .names
                .text(self.b.body().local_name[twin.idx()])
                .to_owned();
            let msg = format!(
                "closure captures guard binding `{name}` by value; capture `(r := &{name})`, or create the closure in the arm"
            );
            let node = self.cx.src.parse.tree.node(at);
            self.err(Code::MoveOutOfPlace, node, &msg);
        }
    }

    /// `flow.match.guard.borrow.matched`: while a guard runs, the match
    /// still reads its place, so the guard may not mutably borrow a place
    /// that overlaps it, whether or not its value is copied (Rust's fake
    /// borrows, E0510). The first such borrow of each guard, as
    /// (instruction, what it does). A guard is an expression, so it
    /// assigns only through such a borrow. A match of a value it made
    /// itself, a tuple or a call's result, reads no place the guard can
    /// name. A move of the place is `use-of-moved-value` at the arm that
    /// reads it. Cost: per guard, its instructions.
    fn guard_changes(&self, cx: &Uses, paths: &mut GuardPaths) -> Vec<(usize, &'static str)> {
        let b = self.b.body();
        let mut found = Vec::new();
        for g in &self.spec.match_guards {
            let read = g.matched.as_inst().map(|m| m.0 as usize);
            let Some((l, matched)) = read
                .filter(|&m| b.tags[m] == Tag::Read)
                .and_then(|m| paths.local(b, b.data[m][0]))
            else {
                continue;
            };
            for i in g.start as usize..=g.end as usize {
                // A `&mut` reference read whole is passed on: what it
                // reaches is borrowed again, as `bump(r)` borrows `*r`.
                let (what, reached) = match b.tags[i] {
                    Tag::Ref if b.data[i][1] & hd_tir::ir::ref_word::MUT != 0 => {
                        ("mutably borrows", false)
                    }
                    Tag::Read
                        if self.ref_of(b.ty[i]).is_some_and(|(_, m)| m)
                            && !self.only_weakened(cx, i) =>
                    {
                        ("mutably borrows", true)
                    }
                    _ => continue,
                };
                if let Some((m, mut p)) = paths.local(b, b.data[i][0])
                    && m == l
                    && {
                        if reached {
                            p = paths.table.push(p, Proj::Deref);
                        }
                        paths.table.may_alias_storage(p, matched)
                    }
                {
                    found.push((i, what));
                    break;
                }
            }
        }
        found
    }

    /// Whether every use of value `i` makes a shared reference of it, as
    /// `peek(r)` passes a `&mut T` to a `&T` parameter: what it reaches is
    /// only read.
    fn only_weakened(&self, cx: &Uses, i: usize) -> bool {
        let b = self.b.body();
        let users = &cx.users[i];
        !users.is_empty()
            && users.iter().all(|&(u, _)| {
                let u = u as usize;
                b.tags[u] == Tag::Coerce && self.ref_of(b.ty[u]).is_some_and(|(_, m)| !m)
            })
    }

    /// `ref.move.out-of-place`: each read that moves a value that is not
    /// copied out of a place behind a reference, out of a binding its
    /// closure captures, or out of a top-level binding, is
    /// `move-out-of-place`.
    pub(crate) fn check_moves_out_of_place(&mut self, cx: &mut Uses) -> StageResult<()> {
        let b = self.b.body();
        let crossing: Vec<u32> = self.spec.crossing_closures.iter().map(|c| c.0).collect();
        let crossing = &crossing;
        let captures = captures_of(b, crossing);
        // `ref.move.out-of-place.cell`: only a binding whose closure
        // escapes stays in its cell; another moves once its closures'
        // last use is past (`ref.move.capture.live`, the move walk).
        let life = self.capture_life_in(cx);
        let b = self.b.body();
        let shared: Vec<bool> = shared_of(b, self.pool(), crossing)
            .into_iter()
            .enumerate()
            .map(|(l, s)| s && life.pinned(LocalId::from_raw(w(l))))
            .collect();
        // The reads of a value that is not copied through a reference or
        // out of a capture, with where from and the place's root.
        let reads: Vec<(u32, From, Root)> = (0..b.len())
            .filter(|&i| b.tags[i] == Tag::Read && !cx.copied[i])
            .filter_map(|i| {
                let p = b.decode_place(b.data[i][0])?;
                let root = root_of(b, p.root);
                let from = match self.behind_ref(b, &p) {
                    // A pattern binding of a `&mut` payload expects that
                    // `&mut` type, so it reborrows (`ref.move.out-of-place`).
                    Some(_) if self.binds_mut_ref(b, i) => return None,
                    Some(kind) => From::Reference(kind),
                    None if matches!(root, Root::Local(l) if cx.twin[l.idx()]) => From::Guard,
                    // A default body's parameter, or a local function's
                    // default closure's view of an earlier one
                    // (`fn.default.earlier-borrows`).
                    None if matches!(root, Root::Local(l) if {
                        let f = b.local_flags[l.idx()];
                        f & hd_tir::ir::local_flags::PARAM != 0
                            && (b.kind == hd_tir::ir::BodyKind::Default
                                || f & hd_tir::ir::local_flags::VIEW != 0)
                    }) =>
                    {
                        From::Earlier
                    }
                    None if let Root::Global(def) = root => From::Global(def),
                    None => captured(&captures, &shared, cx.topo.sub[i], root, &p)?,
                };
                Some((w(i), from, root))
            })
            .collect();
        if reads.is_empty() {
            return Ok(());
        }
        cx.follow(b, true);
        // One error per reference, as for `use-of-moved-value`.
        let mut seen: Vec<Root> = Vec::new();
        let mut moved: Vec<(u32, From)> = Vec::new();
        for (i, from, root) in reads {
            if !seen.contains(&root) && self.moves(cx, i) {
                seen.push(root);
                moved.push((i, from));
            }
        }
        for (i, from) in moved {
            let at = self.b.body().syn[i as usize];
            if at == hd_base::NodeIdx::NONE {
                continue;
            }
            let why = self.why_not_copied(self.b.body().ty[i as usize]);
            let msg = match from {
                From::Reference(kind) if kind.counted => {
                    let r = kind.spelling();
                    let borrow = if kind.mutable { "&mut" } else { "&" };
                    format!(
                        "cannot move through `{r}`; {why}. Borrow with `{borrow}`, or build a copy"
                    )
                }
                From::Reference(kind) => {
                    let r = kind.spelling();
                    format!(
                        "cannot move through `{r}`; {why}. Borrow with `{r}`, or pass the reference on"
                    )
                }
                From::Capture => format!("cannot move a closure capture; {why}. Borrow with `&`"),
                From::Cell => format!(
                    "cannot move a shared capture that a closure may still read; {why}. Borrow with `&`"
                ),
                From::Guard => format!(
                    "cannot move a match-guard binding; {why}. Borrow with `&`, or move it in the arm"
                ),
                From::Earlier => format!(
                    "cannot move an earlier argument out in a default expression, which borrows it; {why}. Borrow with `&`, or clone it"
                ),
                // A variant's shared data is a global no item declares
                // (`data.shared.no-move`).
                From::Global(def)
                    if self
                        .cx
                        .names
                        .paths
                        .kind(hd_base::PathId::from_raw(def.raw()))
                        == hd_intern::PathKind::Hidden =>
                {
                    let name = self.global_name(def);
                    format!(
                        "cannot move shared field `{name}` out of the data every value of its variant shares; {why}. Borrow with `&`, or clone it"
                    )
                }
                From::Global(def) => {
                    let name = self.global_name(def);
                    format!(
                        "cannot move out of top-level binding `{name}`, which every function may read; {why}. Borrow with `&`, or clone it"
                    )
                }
            };
            let node = self.cx.src.parse.tree.node(at);
            self.err(Code::MoveOutOfPlace, node, &msg);
            let ty = self.b.body().ty[i as usize];
            if let From::Global(def) = from {
                let name = self.global_name(def);
                self.clone_fix(&name, ty, at)?;
            } else {
                self.copy_bound_fix(ty, at);
            }
        }
        Ok(())
    }

    /// Top-level binding `def`'s name, the last segment of its path.
    fn global_name(&self, def: hd_base::DefId) -> String {
        let path = self.cx.names.path(def);
        path.rsplit(['/', '.'])
            .next()
            .unwrap_or_default()
            .to_owned()
    }

    /// The first reference place `p` reaches its value through, if any:
    /// a `&T`, `&mut T`, `*T` or `*mut T`. An element is left to the
    /// element rules.
    ///
    /// A place rooted at a value that reads a place behind a reference is
    /// behind it too: a pattern on `*r` or on `r.field` reads its payload
    /// out of that read (`ref.move.pattern`). The innermost such read
    /// decides; a loop finds it, as deep as the source writes them, where
    /// a depth cap of 16 answered from the outer place past it (#1777).
    fn behind_ref(&self, b: &Body, p: &Place) -> Option<RefKind> {
        let mut inner: Vec<Place> = Vec::new();
        loop {
            let at = inner.last().unwrap_or(p);
            let PlaceRoot::Value(r) = at.root else { break };
            let r = r.0 as usize;
            if r < b.len()
                && b.tags[r] == Tag::Read
                && !at.proj.is_empty()
                && let Some(next) = b.decode_place(b.data[r][0])
                && (next.proj.last() != Some(&Proj::Deref) || self.written_deref(b, r))
            {
                inner.push(next);
            } else {
                break;
            }
        }
        inner
            .iter()
            .rev()
            .chain(std::iter::once(p))
            .find_map(|q| self.behind_ref_here(b, q))
    }

    /// Whether read `i` is a pattern binding's read of a plain `&mut`.
    fn binds_mut_ref(&self, b: &Body, i: usize) -> bool {
        let at = b.syn[i];
        at != hd_base::NodeIdx::NONE
            && self.cx.src.parse.tree.node(at).kind() == hd_syntax::SyntaxKind::BindingPattern
            && matches!(
                self.pool().get(b.ty[i]),
                TyData::Ref {
                    mutable: true,
                    counted: false,
                    ..
                }
            )
    }

    /// Whether value `i` is a dereference written in the source: `*r`, or
    /// an index `xs[i]`, which reads the place `Index` lends
    /// (`expr.index.trait.read-copy`). Matching on `r` itself reads its
    /// referent implicitly and binds through the reference instead
    /// (`ref.match.borrow`); a read that ends in a field, `r.field`, is a
    /// place of its own and binds out of it.
    fn written_deref(&self, b: &Body, i: usize) -> bool {
        let at = b.syn[i];
        at != hd_base::NodeIdx::NONE
            && matches!(
                self.cx.src.parse.tree.node(at).kind(),
                hd_syntax::SyntaxKind::DerefExpr | hd_syntax::SyntaxKind::IndexExpr
            )
    }

    /// [`Self::behind_ref`] of `p`'s own type and projections.
    fn behind_ref_here(&self, b: &Body, p: &Place) -> Option<RefKind> {
        let pool = self.pool();
        let mut t = match p.root {
            PlaceRoot::Local(l) => b.local_ty[l.idx()],
            PlaceRoot::Value(r) if (r.0 as usize) < b.len() => b.ty[r.0 as usize],
            _ => return None,
        };
        let mut variant = None;
        for proj in &p.proj {
            match *proj {
                // The first dereference decides, for a counted reference
                // as for a plain one: other references to a counted
                // object still read the field.
                // ruled out: a dereference of a value that is no
                // reference; the checker builds `*` only on a value whose
                // type `ref_of` reads as a reference, since 064bf1dc7
                // removed the data objects whose `*` kept the object's own
                // type.
                Proj::Deref => {
                    let TyData::Ref {
                        counted, mutable, ..
                    } = pool.get(t)
                    else {
                        return None;
                    };
                    return Some(RefKind { mutable, counted });
                }
                Proj::Variant(x) => variant = Some(x),
                Proj::Field(j) => {
                    t = self.field_ty(t, variant.take(), j)?;
                }
            }
        }
        None
    }

    /// The type of field `j` of `t`, of variant `variant` for an enum, with
    /// `t`'s type arguments: a struct's, an enum's or a tuple's.
    fn field_ty(&self, t: Ty, variant: Option<u32>, j: u32) -> Option<Ty> {
        let pool = self.pool();
        match pool.get(t) {
            TyData::Adt(AdtId::Product { .. }, _) => {
                pool.product_parts(t)?.0.get(j as usize).copied()
            }
            TyData::Adt(AdtId::Declared(def), args) if def.get().is_some() => {
                let fields = match (&self.cx.lookup.item(def)?.data, variant) {
                    (ItemData::Struct(fs, _), None) => fs,
                    (
                        ItemData::Enum {
                            shared, variants, ..
                        },
                        Some(k),
                    ) if shared.is_empty() => &variants.get(k as usize)?.fields,
                    _ => return None,
                };
                let ft = fields.get(j as usize)?.ty;
                let type_items = pool.list_items(args);
                Some(pool.subst(ft, &|q| {
                    (q.owner == def)
                        .then(|| type_items.get(q.index as usize).copied())
                        .flatten()
                }))
            }
            _ => None,
        }
    }
}

/// Resolve just the places the guards ask about. A read of another
/// read extends its interned prefix instead of copying the chain.
#[derive(Default)]
struct GuardPaths {
    table: Paths,
    resolved: HashMap<u32, Option<(LocalId, PathId)>>,
    pending: Vec<u32>,
}

impl GuardPaths {
    fn local(&mut self, b: &Body, mut word: u32) -> Option<(LocalId, PathId)> {
        // cost: each visited word is cached, even if it has no local.
        // An in-progress entry also cuts a malformed cycle.
        let mut base = loop {
            if let Some(&known) = self.resolved.get(&word) {
                break known;
            }
            self.resolved.insert(word, None);
            self.pending.push(word);
            match b.view(word).root {
                hd_tir::ir::Root::Local(l) => break Some((LocalId::from_raw(l), PathId::ROOT)),
                hd_tir::ir::Root::Value(v) if b.tags[v as usize] == Tag::Read => {
                    word = b.data[v as usize][0];
                }
                _ => break None,
            }
        };
        // cost: each pending word contributes only its own projections.
        while let Some(w) = self.pending.pop() {
            if let Some((_, id)) = &mut base {
                for step in b.view(w).steps(b) {
                    *id = self.table.push(*id, step);
                }
            }
            self.resolved.insert(w, base);
        }
        base
    }
}
