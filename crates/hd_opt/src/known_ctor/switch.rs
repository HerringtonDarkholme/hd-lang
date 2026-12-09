//! A `?` on an inlined body's result: `SwitchTag %s [#V case ...]` as a
//! statement, each case a block whose value is the switch's, reading the
//! variant's payload as `[%s as #V .k]`, where `%s` is a join of known
//! constructors. The match form [`super::plan`] threads is the same
//! dispatch with the payload bound first: this turns each such switch
//! into it, so `?` threads as a `match` does.
//!
//! - Each case read `[%s as #V .k]` moves into a new leaf: the read, a
//!   `Store` into a new local, `ToArm`; the case reads the local instead.
//! - The decision is those leaves and a `SwitchTag` of `never` on `%s`;
//!   the switch becomes `Match %s [decision, cases...]`, its cases its
//!   arms, as the lowering of `match` with bindings lists them.
//! - The default may read one variant's payload, the one variant it
//!   stands for (a `?`'s other arm); it becomes that variant's case, so
//!   no other constructor may reach it.
//! - A read of a `void` payload (`.Ok(())`'s) has no constructor word to
//!   bind: it leaves its case and its uses take the unit constant.
//!
//! Only a switch whose producer [`super::producer`] accepts is turned, so
//! the threading that follows takes every one: a switch it would keep
//! stays as written. Cost: linear in the body. One pass marks each
//! match's decision; per switch its cases' members and its producer's
//! exits, each instruction visited by one switch at most (a scrutinee
//! has one switch); then one relisting ([`hd_tir::own::reorder`]).

use hd_base::Symbol;
use hd_tir::ir::{
    Body, NONE, PlaceRoot, Proj, Ref, Tag, Topology, buckets, local_flags, place, u32_of,
};
use hd_types::Ty;

use super::{charge, producer, value};

/// One switch to turn: its cases' blocks, in its record's order (the
/// default last), and each case's payload reads with their field.
struct Turn {
    switch: usize,
    cases: Vec<(u32, u32)>,
    default: u32,
    reads: Vec<Vec<(usize, u32)>>,
    /// Reads of a `void` payload, whose value is the unit constant: the
    /// constructor has no word to bind for them.
    units: Vec<usize>,
}

/// Turns each `?` switch on a join of known constructors into the
/// equivalent match; whether it turned any. Locals it adds are named
/// `temp`.
///
/// # Errors
/// A malformed body the renumbering refuses.
pub(super) fn to_match(
    b: &mut Body,
    copies: &dyn Fn(Ty) -> bool,
    temp: Symbol,
) -> Result<bool, String> {
    let n = b.len();
    if !b.tags.contains(&Tag::SwitchTag) || !b.tags.contains(&Tag::NewVariant) {
        return Ok(false);
    }
    let topo = Topology::new(b);
    let mut uses = vec![0u32; n];
    for i in 0..n {
        hd_tir::ir::slots(b, i, |_, w, word| {
            charge(1);
            if matches!(
                word,
                hd_tir::ir::Word::Value(_)
                    | hd_tir::ir::Word::Provider
                    | hd_tir::ir::Word::ProviderRef
            ) && w & Ref::CONST_BIT == 0
                && (w as usize) < n
            {
                uses[w as usize] += 1;
            }
        });
    }
    // A match's own decision switch is not a `?`.
    let mut decision = vec![false; n];
    for m in (0..n).filter(|&m| b.tags[m] == Tag::Match) {
        if let Some(&d) = b.record(b.data[m][1]).first()
            && let Some(&last) = b.record(b.data[d as usize][0]).last()
        {
            decision[last as usize] = true;
        }
    }
    let (from, breaks) = buckets(n, |i| match b.tags[i] {
        Tag::Break => b.label_inst[b.data[i][0] as usize],
        _ => NONE,
    });
    let turns: Vec<Turn> = (0..n)
        .filter(|&i| b.tags[i] == Tag::SwitchTag && !decision[i] && b.ty[i] != Ty::NEVER)
        .filter_map(|i| turn(b, &topo, &uses, (&breaks, &from), copies, i))
        .collect();
    if turns.is_empty() {
        return Ok(false);
    }
    // Each block lists its turned switches' decisions once.
    let mut before = hd_base::HashMap::<u32, u32>::default();
    let mut parents = Vec::new();
    for t in &turns {
        before.insert(u32_of(t.switch), rewrite(b, t, temp));
        parents.push(topo.blk[t.switch]);
    }
    hd_base::SliceSort::sort_stable(&mut parents[..]);
    parents.dedup();
    for parent in parents {
        let listed: Vec<u32> = b
            .record(b.data[parent as usize][0])
            .iter()
            .flat_map(|x| before.get(x).into_iter().copied().chain([*x]))
            .collect();
        b.data[parent as usize][0] = b.push_record(&listed);
    }
    // A `void` payload read leaves its case, and its uses take the unit
    // constant: each case relisted once, then one pass over the operand
    // words.
    let mut unit = vec![false; n];
    let mut cases = Vec::new();
    for x in turns.iter().flat_map(|t| &t.units) {
        unit[*x] = true;
        cases.push(topo.blk[*x]);
    }
    hd_base::SliceSort::sort_stable(&mut cases[..]);
    cases.dedup();
    for c in cases {
        let c = c as usize;
        let kept: Vec<u32> = b
            .record(b.data[c][0])
            .iter()
            .copied()
            .filter(|&y| !unit[y as usize])
            .collect();
        b.data[c][0] = b.push_record(&kept);
    }
    if unit.contains(&true) {
        let k = u32_of(b.consts.len());
        b.consts.push((Ty::VOID, 0));
        let word = Ref::konst(k).0;
        let mut at = Vec::new();
        for i in 0..b.len() {
            hd_tir::ir::slots(b, i, |loc, w, word| {
                charge(1);
                if matches!(word, hd_tir::ir::Word::Value(_))
                    && (w as usize) < n
                    && w & Ref::CONST_BIT == 0
                    && unit[w as usize]
                {
                    at.push((i, loc));
                }
            });
        }
        for (i, loc) in at {
            match loc {
                hd_tir::ir::Loc::Data(d) => b.data[i][d as usize] = word,
                hd_tir::ir::Loc::Extra(e) => b.extra[e as usize] = word,
            }
        }
    }
    let order = super::evaluation_order(b).ok_or("known_ctor: a switch left the tree")?;
    hd_tir::own::reorder(b, &order, &mut Vec::new())?;
    Ok(true)
}

/// Switch `i` as a [`Turn`], or `None` where it stays: its cases are
/// blocks listed beside it, `%s` is used by it and its cases' direct
/// payload reads alone, and its producer threads.
fn turn(
    b: &Body,
    topo: &Topology,
    uses: &[u32],
    edges: (&[u32], &[u32]),
    copies: &dyn Fn(Ty) -> bool,
    i: usize,
) -> Option<Turn> {
    let n = b.len();
    let s = value(b.data[i][0], n)?;
    if !matches!(b.tags[s], Tag::NewVariant | Tag::Scope | Tag::If) {
        return None;
    }
    let rec = b.record(b.data[i][1]);
    let (&default, pairs) = rec.split_last()?;
    let cases: Vec<(u32, u32)> = pairs
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| (c[0], c[1]))
        .collect();
    let parent = topo.blk[i];
    // Each case is a block listed beside the switch, of its type or
    // `never`, as a match's arms are.
    let listed = |c: u32| {
        c != NONE
            && b.tags[c as usize] == Tag::Block
            && topo.blk[c as usize] == parent
            && (b.ty[c as usize] == b.ty[i] || b.ty[c as usize] == Ty::NEVER)
    };
    if !cases.iter().all(|&(_, c)| listed(c)) || (default != NONE && !listed(default)) {
        return None;
    }
    // Each case's direct reads of its own variant's payload. A default
    // may read one variant's, the one variant it stands for (a `?`'s
    // other arm): every constructor reaching it must then be that one.
    let mut reads = Vec::with_capacity(cases.len() + 1);
    let mut count = 0u32;
    let mut default_variant = None;
    let mut units = Vec::new();
    let blocks = cases.iter().map(|&(v, c)| (Some(v), c));
    let blocks = blocks.chain((default != NONE).then_some((None, default)));
    for (variant, c) in blocks {
        let mut mine = Vec::new();
        let mut named = variant;
        for &x in b.record(b.data[c as usize][0]) {
            charge(1);
            let x = x as usize;
            if b.tags[x] != Tag::Read {
                continue;
            }
            let Some(p) = b.decode_place(b.data[x][0]) else {
                continue;
            };
            if p.root != PlaceRoot::Value(Ref(u32_of(s))) {
                continue;
            }
            let [Proj::Variant(v), Proj::Field(k)] = p.proj.as_slice() else {
                return None;
            };
            if *named.get_or_insert(*v) != *v || *k >= 64 || mine.iter().any(|&(_, j)| j == *k) {
                return None;
            }
            count += 1;
            if b.ty[x] == Ty::VOID {
                units.push(x);
            } else {
                mine.push((x, *k));
            }
        }
        if variant.is_none() {
            default_variant = named;
        }
        reads.push(mine);
    }
    // `%s` has no other use: a read elsewhere would see it built.
    if uses[s] != 1 + count {
        return None;
    }
    let fields = |k: usize| reads[k].iter().fold(0u64, |f, &(_, j)| f | 1 << j);
    let mut case_of: Vec<(u32, usize)> = cases
        .iter()
        .enumerate()
        .map(|(k, &(v, _))| (v, k))
        .collect();
    let mut default_leaf = (default != NONE).then_some(cases.len());
    if let Some(v) = default_variant {
        if case_of.iter().any(|&(c, _)| c == v) {
            return None;
        }
        case_of.push((v, cases.len()));
        default_leaf = None;
    }
    producer(
        b,
        topo,
        uses,
        edges,
        copies,
        (s, i),
        &case_of,
        default_leaf,
        &fields,
    )?;
    Some(Turn {
        switch: i,
        cases,
        default,
        reads,
        units,
    })
}

/// Writes turn `t`: the leaves, the decision, and the switch as the
/// match; the decision, which its block lists before the match.
fn rewrite(b: &mut Body, t: &Turn, temp: Symbol) -> u32 {
    let i = t.switch;
    let syn = b.syn[i];
    let s = b.data[i][0];
    let arms: Vec<u32> = t
        .cases
        .iter()
        .map(|&(_, c)| c)
        .chain((t.default != NONE).then_some(t.default))
        .collect();
    let mut leaves = Vec::with_capacity(arms.len());
    for (k, reads) in t.reads.iter().enumerate() {
        let mut members = Vec::with_capacity(2 * reads.len() + 1);
        for &(x, _) in reads {
            let ty = b.ty[x];
            b.local_ty.push(ty);
            b.local_name.push(temp);
            b.local_syn.push(b.syn[x]);
            b.local_flags
                .push(local_flags::ASSIGNED | local_flags::READ);
            let at = place::BARE_LOCAL | u32_of(b.local_ty.len() - 1);
            // The payload read moves into the leaf; the case reads the
            // local in its place.
            let read = super::push(b, Tag::Read, b.data[x], ty, b.syn[x]);
            members.push(read);
            members.push(super::push(b, Tag::Store, [at, read], Ty::VOID, b.syn[x]));
            b.data[x][0] = at;
        }
        members.push(super::push(
            b,
            Tag::ToArm,
            [u32_of(k), NONE],
            Ty::NEVER,
            syn,
        ));
        let rec = b.push_record(&members);
        leaves.push(super::push(b, Tag::Block, [rec, NONE], Ty::NEVER, syn));
    }
    let mut pairs: Vec<u32> = t
        .cases
        .iter()
        .zip(&leaves)
        .flat_map(|(&(v, _), &l)| [v, l])
        .collect();
    pairs.push(if t.default == NONE {
        NONE
    } else {
        leaves[t.cases.len()]
    });
    let rec = b.push_record(&pairs);
    let switch = super::push(b, Tag::SwitchTag, [s, rec], Ty::NEVER, syn);
    let mut members = leaves;
    members.push(switch);
    let rec = b.push_record(&members);
    let dec = super::push(b, Tag::Block, [rec, NONE], Ty::NEVER, syn);
    let mut blocks = vec![dec];
    blocks.extend(arms);
    let rec = b.push_record(&blocks);
    b.tags[i] = Tag::Match;
    b.data[i] = [s, rec];
    dec
}
