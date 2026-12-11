//! Loads read once while nothing between can write them (#2343). Runs in
//! release, after [`super::loop_loads`].
//!
//! A load through a reference a parameter holds, `[*$p .f]`, or that
//! reference read on the way of a longer place, `*$p .state` in
//! `[*$p .state * .next]`, gives the value an earlier load of the same
//! place gave when that load dominates it and nothing on the way may write
//! the place. The group's first load is read once before it, a shared
//! parameter's before inlined bodies with no preceding unknown writer
//! ([`anchor`]); a longer place
//! restarts at that read's value (`[*%r .next]`, so a write through it
//! keeps the value, invariant 23), and a whole load reads a local the
//! read fills. The parameter is one the body never stores, so every copy
//! of it (an inlined `self` each) names the same reference.
//!
//! The method is redundant-load elimination over dominator scopes, as
//! LLVM's `EarlyCSE` keeps available loads per dominator-tree scope, with
//! Cranelift's alias analysis (`cranelift/codegen/src/alias_analysis.rs`)
//! for kills: a load stays available until a write of its alias class.
//! Cranelift's classes are coarse (heap, table, vmctx, other) and a call
//! kills every one; here places give the classes, and the language rules
//! and the callee's write summary say what a write can reach:
//!
//! - **`SharedParam`**: a field of a shared-reference parameter. Only a
//!   plain store through a distinct mutable-reference parameter is apart
//!   (`ref.excl.params.disjoint`). Global, pointer and captured writes,
//!   calls, and operations that may run finalizers still kill it. This is
//!   scoped disjointness as in LLVM's `ScopedNoAliasAA`, not whole-call
//!   immutability of the referent.
//! - **Apart**: a field of the referent of any other parameter reference,
//!   killed by any write but a store that drops nothing into another
//!   field of the same referent: two fields of one value never share a
//!   byte. LLVM gets the same from struct-path TBAA; here the place says it.
//!
//! A place through a reference read from memory has no class: an earlier
//! read of that reference may have seen another value than a later one.
//! A load joins a group only while no move or drop up to it empties a
//! place of the key's parameter overlapping the key: the group's read
//! names the key's place, not the load's own.
//!
//! Instructions come in evaluation order, a loop after its body, so the
//! instructions between two loads in index order cover every path from
//! the first to the second that stays in the loops around the first; for
//! a second load in a loop the first is outside of, the range runs to that
//! loop's end.
//!
//! Cost: one pass for the kill counts and the candidates, each definition
//! a key follows computed once ([`super::places`]), then per candidate a
//! hash lookup, an amortized O(1) pop of its key's stack of dominating
//! leaders, a walk of the loops around it, and binary searches over its
//! root's keyed stores: O(n × log n) plus the places' lengths.

use super::places::{Defs, Key};
use super::{Cx, Sets, Topology};
use hd_tir::ir::{Body, NONE, Place, PlaceRoot, Proj, ReadMode, Tag, local_flags};
use hd_tir::ir::{place, u32_of};
use hd_types::Ty;

mod elements;

/// What a candidate reads: a whole load, or the reference before the
/// dereference at projection `j` of its place.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Whole,
    Prefix(usize),
}

/// The alias class of a key ([`self`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    SharedParam,
    Apart(Option<u32>),
}

/// A load group: where its read goes ([`anchor`]), its first load, the
/// value's type, and every load the read serves, the first among them.
struct Group {
    at: (u32, u32),
    leader: u32,
    key: Key,
    ty: Ty,
    members: Vec<(u32, Part)>,
}

/// Reads each redundant load of `b` from the local its group's first load
/// fills.
///
/// # Errors
/// The splice of the new reads failing, a malformed body.
pub(super) fn run(b: &mut Body, cx: &dyn Cx) -> Result<(), String> {
    elements::run(b, cx)?;
    let f = super::BodyFacts::new(b);
    let (topo, sets, n) = (&f.topo, &f.sets, b.len());
    let stored = |sub, local| super::stored(b, sub, local);
    let defs = Defs::new(b, topo, &f.nest, sets, &stored, Some(cx));
    // A collection change's operand reads its place from its root right
    // after the place's `IsUnique` (invariant 23): it restarts at no read.
    let mut operand = vec![false; n];
    for (_, v) in (0..n).flat_map(|c| hd_tir::own::changed(b, c)) {
        if let Some(r) = hd_tir::ir::Ref(v).as_inst().filter(|r| (r.0 as usize) < n) {
            operand[r.0 as usize] = true;
        }
    }
    // `any[i]`: the writes before `i` that kill an apart key. `keyed`: the
    // stores of an uncounted value to a field of a referent, by root local
    // and by root and field.
    let mut any = vec![0u32; n + 1];
    // A shared parameter ignores only stores proved scoped to another
    // borrowed parameter; absence of a scope is a possible alias.
    let mut unscoped = vec![0u32; n + 1];
    let mut keyed: hd_base::HashMap<(u32, Option<u32>), Vec<u32>> = hd_base::HashMap::default();
    let mut keyed_root: hd_base::HashMap<u32, Vec<u32>> = hd_base::HashMap::default();
    let mut loads: Vec<(u32, Part, Key, Class, Option<Ty>)> = Vec::new();
    for i in 0..n {
        let x = u32_of(i);
        let sub = topo.sub[i];
        let cell = |local: usize| stored(sub, local);
        let lists = f.lists(b, cx, &cell);
        // A count's header word is no place's byte.
        let writes = b.tags[i] != Tag::Retain && lists.writes_memory(i);
        let destination = writes.then(|| store_key(&lists, &defs, i)).flatten();
        any[i + 1] = any[i] + u32::from(writes);
        let scoped =
            destination.is_some_and(|(_, scoped)| scoped) || check_scoped(&lists, &defs, i);
        unscoped[i + 1] = unscoped[i] + u32::from(writes && !scoped);
        if let Some((Some(s), _)) = destination
            && let Some(class) = class_of(b, cx, &defs, s)
            && let Class::Apart(field) = class
        {
            let root = defs.local(s);
            keyed.entry((root, field)).or_default().push(x);
            keyed_root.entry(root).or_default().push(x);
        }
        if f.awaits[sub as usize] {
            continue;
        }
        if !operand[i]
            && let Some((part, place, ty)) = candidate(b, cx, i)
            && let Some(key) = key(&defs, &place, x)
            && let Some(class) = class_of(b, cx, &defs, key)
            && fixed(b, sets, &cell, defs.local(key) as usize)
        {
            loads.push((x, part, key, class, ty));
        }
    }
    // Each load joins the group of the nearest earlier load of its key
    // that dominates it, when nothing between kills the key: per key a
    // stack of group leaders, each dominating the one above it.
    let mut groups: Vec<Group> = Vec::new();
    let mut open: hd_base::HashMap<Key, Vec<usize>> = hd_base::HashMap::default();
    for (x, part, key, class, ty) in loads {
        let sub = topo.sub[x as usize];
        let stack = open.entry(key).or_default();
        while let Some(&g) = stack.last() {
            let (l, (blk, pos)) = (groups[g].leader, groups[g].at);
            if topo.sub[l as usize] == sub
                && f.nest
                    .child_above(blk, x)
                    .is_some_and(|c| topo.pos[c as usize] >= pos)
            {
                break;
            }
            stack.pop();
        }
        if let Some(&g) = stack.last() {
            let l = groups[g].leader;
            let hi = range_end(topo, l, x);
            let count = |v: &[u32]| v[hi as usize + 1] - v[l as usize];
            let within = |v: Option<&Vec<u32>>| {
                v.map_or(0, |v| {
                    u32_of(v.partition_point(|&s| s <= hi) - v.partition_point(|&s| s < l))
                })
            };
            let killed = match class {
                Class::SharedParam => count(&unscoped) != 0,
                // A store to another field of the same referent is apart.
                Class::Apart(field) => {
                    let root = defs.local(key);
                    let apart = field.map_or(0, |f| {
                        within(keyed_root.get(&root))
                            - within(keyed.get(&(root, Some(f))))
                            - within(keyed.get(&(root, None)))
                    });
                    count(&any) != apart
                }
            };
            // The group's read names the key's place at its leader, and a
            // member restarts at its value, so the key's root must not be
            // emptied before then: its parameter is never stored, so an
            // empty is never refilled (invariant 23).
            let root = defs.local(key) as usize;
            if !killed && !sets.emptied(b, root, 0, hi, || defs.proj(key)) {
                groups[g].members.push((x, part));
                continue;
            }
            stack.pop();
        }
        let Some(ty) = ty else {
            continue;
        };
        // A shared-parameter read moves up only past scoped writers and
        // while no move or drop empties its root before `x`.
        let root = defs.local(key) as usize;
        let at = if class == Class::SharedParam
            && !sets.emptied(b, root, 0, x.saturating_sub(1), || defs.proj(key))
        {
            anchor(b, topo, x, &unscoped)
        } else {
            (topo.blk[x as usize], topo.pos[x as usize])
        };
        open.entry(key).or_default().push(groups.len());
        groups.push(Group {
            at,
            leader: x,
            key,
            ty,
            members: vec![(x, part)],
        });
    }
    groups.retain(|g| g.members.len() > 1 && g.at.0 != NONE);
    if groups.is_empty() {
        return Ok(());
    }
    let places: Vec<(u32, Vec<Proj>)> = (groups.iter())
        .map(|g| (defs.local(g.key), defs.proj(g.key)))
        .collect();
    let mut inserts = Vec::new();
    for (g, (root, proj)) in groups.into_iter().zip(places) {
        let mode = if cx.tracked(g.ty) {
            ReadMode::Borrow
        } else {
            ReadMode::Copy
        } as u32;
        let words = Place {
            root: PlaceRoot::Local(hd_base::LocalId::from_raw(root)),
            proj,
        }
        .words()
        .ok_or("a reused load's place is a bare local")?;
        let word = b.push_record(&words);
        // Insertion `k` is value `n + k` (`insert_batch`).
        let read = u32_of(n + inserts.len());
        let syn = b.syn[g.leader as usize];
        let mut new = vec![(Tag::Read, [word, mode], g.ty)];
        // A whole load reads a local the group's read fills; a longer place
        // restarts at the read's value, a write through which keeps that
        // value (invariant 23).
        let mut local = NONE;
        if g.members.iter().any(|m| m.1 == Part::Whole) {
            local = super::new_local(b, g.ty, cx.load_name(), b.local_syn[root as usize]);
            new.push((Tag::Store, [local | place::BARE_LOCAL, read], Ty::VOID));
        }
        for (tag, data, ty) in new {
            inserts.push(hd_tir::own::BatchInsert {
                block: g.at.0,
                pos: g.at.1,
                tag,
                data,
                ty,
                syn,
            });
        }
        for (x, part) in g.members {
            let x = x as usize;
            match part {
                Part::Whole => b.data[x] = [local | place::BARE_LOCAL, b.data[x][1]],
                Part::Prefix(j) => {
                    let rest = suffix_words(b, x, j).ok_or("a reused load's place is malformed")?;
                    let mut w = vec![place::ROOT_VALUE, read, place::PROJ_DEREF];
                    w.extend(rest);
                    b.data[x][0] = b.push_record(&w);
                }
            }
        }
    }
    hd_tir::own::insert_batch(b, topo, &inserts).map(|_| ())
}

/// Where a shared-parameter group reads: before the outermost inlined
/// `Scope` with no unknown writer before `x`. Each scope always runs its
/// block, so the read also serves later loads. O(the scopes around `x`),
/// with one prefix-count comparison per scope and no instruction rescan.
fn anchor(b: &Body, topo: &Topology, x: u32, unscoped: &[u32]) -> (u32, u32) {
    let mut at = (topo.blk[x as usize], topo.pos[x as usize]);
    while at.0 != NONE && !topo.is_root[at.0 as usize] {
        let owner = topo.owner[at.0 as usize];
        if owner == NONE || b.tags[owner as usize] != Tag::Scope {
            break;
        }
        let first = topo.first[owner as usize];
        if first > x || unscoped[x as usize + 1] != unscoped[first as usize] {
            break;
        }
        at = (topo.blk[owner as usize], topo.pos[owner as usize]);
    }
    at
}

/// The candidate load of instruction `i`: a copy or borrow `Read` through
/// exactly one dereference, or the reference a place with a second
/// dereference reads before it. Its place is rooted at a local, with
/// fields and dereferences only up to the load. With it, the type of what
/// it reads, when it is one a group may name ([`part_ty`]).
///
/// Cost: O(the place's steps), twice.
fn candidate(b: &Body, cx: &dyn Cx, i: usize) -> Option<(Part, Place, Option<Ty>)> {
    if !matches!(b.tags[i], Tag::Read | Tag::Store | Tag::Ref)
        || b.data[i][0] & place::BARE_LOCAL != 0
    {
        return None;
    }
    let p = b.decode_place(b.data[i][0])?;
    let PlaceRoot::Local(root) = p.root else {
        return None;
    };
    let derefs: Vec<usize> = (p.proj.iter().enumerate())
        .filter(|(_, s)| **s == Proj::Deref)
        .map(|(k, _)| k)
        .take(2)
        .collect();
    let (part, end) = match derefs.as_slice() {
        [_, j] => (Part::Prefix(*j), *j),
        // A counted value's borrow would hold its place in a local
        // (invariant 23), so only an uncounted copy is a whole load.
        [_] if b.tags[i] == Tag::Read
            && b.data[i][1] == ReadMode::Copy as u32
            && !cx.tracked(b.ty[i]) =>
        {
            (Part::Whole, p.proj.len())
        }
        _ => return None,
    };
    let proj = p.proj[..end].to_vec();
    if !proj
        .iter()
        .all(|s| matches!(s, Proj::Field(_) | Proj::Deref))
    {
        return None;
    }
    let ty = match part {
        Part::Whole => Some(b.ty[i]),
        Part::Prefix(_) => part_ty(cx, b.local_ty[root.idx()], &proj),
    };
    Some((part, Place { root: p.root, proj }, ty))
}

/// Whether local `k` holds one value through the whole body: a parameter
/// the body never stores, in no cell and never addressed. A key's root
/// reached through copies is then the same reference at every load, and
/// the group's read may name it wherever the first load stands.
pub(super) fn fixed(b: &Body, sets: &Sets, cell: &dyn Fn(usize) -> bool, k: usize) -> bool {
    b.local_flags[k] & local_flags::PARAM != 0
        && b.local_flags[k] & local_flags::CAPTURED_ASSIGNED == 0
        && sets.stores[k].is_empty()
        && !sets.referenced[k]
        && !cell(k)
}

/// The alias class of `key`, a place through the reference its root local
/// holds and fields: `[*$r .f ..]`. A key through a reference read from
/// memory has none: an earlier read of that reference may have seen
/// another value than a later one.
fn class_of(b: &Body, cx: &dyn Cx, defs: &Defs, key: Key) -> Option<Class> {
    if defs.derefs(key) != 1 {
        return None;
    }
    let path = defs.proj(key);
    if path.first() != Some(&Proj::Deref) {
        return None;
    }
    if cx.shared_ref(b.local_ty[defs.local(key) as usize]) {
        return Some(Class::SharedParam);
    }
    Some(Class::Apart(match path.get(1) {
        Some(Proj::Field(f)) => Some(*f),
        _ => None,
    }))
}

/// A plain store's optional canonical destination and whether it is
/// scoped to a mutable borrowed parameter. The parameter
/// guarantee excludes shared-parameter aliases, but does not cover a
/// pointer pointee, global, captured cell, or a destructor's side effects.
/// Cost: at most two memoized definition queries and linear place work.
pub(super) fn store_key(
    lists: &super::Lists<'_>,
    defs: &Defs<'_>,
    i: usize,
) -> Option<(Option<Key>, bool)> {
    let b = lists.b;
    if b.tags[i] != Tag::Store {
        return None;
    }
    let mut place = b.decode_place(b.data[i][0])?;
    // An element of the header a hoisted check returns is one of the
    // checked place's buffer, which the check made that place's own.
    if let PlaceRoot::Value(v) = place.root
        && matches!(place.proj.first(), Some(Proj::Elem(_)))
        && b.tags.get(v.0 as usize) == Some(&Tag::IsUnique)
        && let Some(mut checked) = b.decode_place(b.data[v.0 as usize][0])
    {
        checked.proj.append(&mut place.proj);
        place = checked;
    }
    super::scans(place.proj.len());
    let uncounted = !lists.cx.tracked(stored_ty(b, i));
    if !uncounted && !matches!(place.root, PlaceRoot::Ptr(_)) {
        return None;
    }
    let full = key(defs, &place, u32_of(i));
    // Elements and variant payloads stay inside the borrowed value, but
    // dereferencing a pointer stored there may leave that value's scope.
    // Keep the full key separate: a list-buffer store is not a store of
    // its header field for the field-disjointness class above.
    let boundary = place
        .proj
        .iter()
        .position(|p| matches!(p, Proj::Elem(_) | Proj::Variant(_)));
    let scope = match boundary {
        Some(j) if !place.proj[j..].contains(&Proj::Deref) => key(
            defs,
            &Place {
                root: place.root,
                proj: place.proj[..j].to_vec(),
            },
            u32_of(i),
        ),
        Some(_) => None,
        None => full,
    };
    let scoped = uncounted
        && scope.is_some_and(|scope| {
            let root = defs.local(scope) as usize;
            matches!(place.root, PlaceRoot::Local(_))
                && defs.derefs(scope) == 1
                && defs.proj(scope).first() == Some(&Proj::Deref)
                && lists.cx.mutable_ref(b.local_ty[root])
                && fixed(b, lists.sets, lists.cell, root)
        });
    Some((full, scoped))
}

/// Whether instruction `i` is an `IsUnique` of a place through a [`fixed`]
/// mutable borrowed parameter and fields, `[*$p .f ..]`: it may replace
/// that header and copy the buffer into fresh memory, so it writes only
/// the parameter's own place, as a scoped store does
/// (`ref.excl.params.disjoint`), and memory nothing reached before. The old
/// buffer loses a count, a header word no place's byte holds.
/// cost: O(the place's steps) per instruction, once per census.
pub(super) fn check_scoped(lists: &super::Lists<'_>, defs: &Defs<'_>, i: usize) -> bool {
    let b = lists.b;
    if b.tags[i] != Tag::IsUnique {
        return false;
    }
    let Some(place) = b.decode_place(b.data[i][0]) else {
        return false;
    };
    super::scans(place.proj.len());
    key(defs, &place, u32_of(i)).is_some_and(|k| mutable_param_place(lists, defs, k))
}

/// Whether `k` is a place through a [`fixed`] mutable borrowed parameter
/// and fields only: `[*$p .f ..]`.
pub(super) fn mutable_param_place(lists: &super::Lists<'_>, defs: &Defs<'_>, k: Key) -> bool {
    let b = lists.b;
    let root = defs.local(k) as usize;
    let path = defs.proj(k);
    path.first() == Some(&Proj::Deref)
        && path[1..].iter().all(|p| matches!(p, Proj::Field(_)))
        && lists.cx.mutable_ref(b.local_ty[root])
        && fixed(b, lists.sets, lists.cell, root)
}

/// The key of place `p` that instruction `at` names, when no memory read
/// on its way: then a key with a [`fixed`] root names one place for the
/// whole body.
fn key(defs: &Defs, p: &Place, at: u32) -> Option<Key> {
    defs.place(p, at)
        .filter(|d| d.mem_at == NONE)
        .map(|d| d.key)
}

/// The last instruction whose writes may reach load `x` from load `l`:
/// the one before `x`, or the end of the outermost loop around `x` that
/// `l` is outside of.
fn range_end(topo: &Topology, l: u32, x: u32) -> u32 {
    let mut hi = x - 1;
    let mut lp = topo.loop_of[x as usize];
    while lp != NONE && !(topo.first[lp as usize] <= l && l < lp) {
        hi = lp;
        lp = topo.loop_of[lp as usize];
    }
    hi
}

/// The type of the value `Store` `i` stores.
fn stored_ty(b: &Body, i: usize) -> Ty {
    let value = hd_tir::ir::Ref(b.data[i][1]);
    value.as_inst().map_or_else(
        || {
            b.consts
                .get((value.0 & !hd_tir::ir::Ref::CONST_BIT) as usize)
                .map_or(Ty::POISON, |v| v.0)
        },
        |v| b.ty[v.0 as usize],
    )
}

/// The type of the reference a prefix candidate reads: its local's type
/// `ty` through `steps`, fields and dereferences ([`candidate`]). A
/// dereference through a fat reference reaches a trait value, which no
/// later field, dereference or thin reference check gets past.
fn part_ty(cx: &dyn Cx, mut ty: Ty, steps: &[Proj]) -> Option<Ty> {
    for step in steps {
        ty = match step {
            Proj::Field(k) => cx.field(ty, *k)?,
            _ => cx.ref_target(ty)?.0,
        };
    }
    // The loaded reference itself, which must be a thin one.
    matches!(cx.ref_target(ty), Some((_, false))).then_some(ty)
}

/// The projection words of instruction `x`'s place after its prefix's
/// dereference at step `j`, element payloads kept.
fn suffix_words(b: &Body, x: usize, j: usize) -> Option<Vec<u32>> {
    record(b, x)?.get(2 + j + 1..).map(<[u32]>::to_vec)
}

/// Instruction `i`'s place record after its length word: root kind, root
/// local, projections.
fn record(b: &Body, i: usize) -> Option<&[u32]> {
    let at = b.data[i][0] as usize;
    let len = *b.extra.get(at)? as usize;
    let rec = b.extra.get(at + 1..at + 1 + len)?;
    (rec.first() == Some(&place::ROOT_LOCAL)).then_some(rec)
}
