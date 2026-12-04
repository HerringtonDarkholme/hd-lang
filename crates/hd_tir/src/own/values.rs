//! Value locals (`docs/compiler/ownership.md#ownership-per-instance`):
//! which locals of a body name one value at a time, so a later pass can
//! read them as values, and which stay places.
//!
//! A local is a **place** when its storage is reached other than by
//! reading or storing it whole or by a field path: a `Ref` rooted at it,
//! directly or through a chain of reads (`%r = Read [$l]`, then
//! `Ref [%r .a]`), with no dereference on the way; a closure that shares
//! it through a cell; a cleanup suite that reads or writes it, which runs
//! at its scope's exits; or a store into an element or a variant payload
//! of it, which changes its buffer or its tag in place. A `Ref` or a store
//! through a dereference reaches what the local refers to, not the local.
//! A local defined in more than one block (stored in match arms or a loop
//! body as well as before them) is a place too: a read after such stores
//! would join values, and TIR has no join form. Every other local is a
//! **value**. Its definitions are its stores, whole or through fields,
//! and its entry value when it is a parameter, all in one block. A read of
//! a value local is the value its last definition before it made.
//!
//! The ownership statements (`Drop`, `IsUnique`, `FlagSet`, `FlagClear`)
//! are not counted: the passes write them, and the classification is of
//! what the checker and the inliner leave. It reads a body before the
//! passes or after them alike.

use super::splice;
use crate::ir::{Body, NONE, Proj, Ref, Role, Root, Tag, Topology, for_blocks, u32_of};
use hd_base::SliceSort as _;

/// What one local of a body is ([`classify`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Local {
    /// Its storage is reached other than whole or by a field path.
    Place,
    /// It names one value at a time, made by this many definitions: its
    /// stores, plus one for a parameter's entry value. Zero for a local
    /// the body never stores or reads.
    Value(u32),
}

/// The class of each local of `b`, in `out` (one per local).
pub fn classify(b: &Body, out: &mut Vec<Local>) {
    let n = b.local_ty.len();
    out.clear();
    out.extend((0..n).map(|l| {
        let param = b.local_flags[l] & crate::ir::local_flags::PARAM != 0;
        Local::Value(u32::from(param))
    }));
    let place = |out: &mut Vec<Local>, l: u32| {
        if let Some(c) = out.get_mut(l as usize) {
            *c = Local::Place;
        }
    };
    for i in 0..b.len() {
        match b.tags[i] {
            Tag::Ref => {
                if let Some(l) = storage_local(b, b.data[i][0]) {
                    place(out, l);
                }
            }
            Tag::Store => {
                let p = b.view(b.data[i][0]);
                let Some(l) = p.local() else {
                    continue;
                };
                if p.steps(b).all(|s| matches!(s, Proj::Field(_))) {
                    if let Some(Local::Value(d)) = out.get_mut(l as usize) {
                        *d += 1;
                    }
                } else if storage_local(b, b.data[i][0]).is_some() {
                    place(out, l);
                }
            }
            Tag::Closure => {
                let rec = b.record(b.data[i][1]);
                for c in rec[0]..rec[0] + rec[1] {
                    if b.cap_mode.get(c as usize).is_some_and(|m| m.shares()) {
                        place(out, b.cap_local[c as usize].raw());
                    }
                }
            }
            _ => {}
        }
    }
    joined_places(b, out);
}

/// Marks as places the value locals defined in more than one block: a
/// local stored on more than one path (match arms, loop iterations) has
/// reads that join values, which TIR has no form for. A parameter's
/// entry value is defined in its sub-body's root block.
fn joined_places(b: &Body, out: &mut [Local]) {
    if !out.iter().any(|c| matches!(c, Local::Value(d) if *d > 1)) {
        return;
    }
    let mut home = vec![NONE; out.len()];
    let root = b.sub_root.first().copied().unwrap_or(NONE);
    for (l, h) in home.iter_mut().enumerate() {
        if b.local_flags[l] & crate::ir::local_flags::PARAM != 0 {
            *h = root;
        }
    }
    for s in 1..b.sub_params.len() {
        for &l in b.sub_param_locals(s) {
            if let Some(h) = home.get_mut(l as usize) {
                *h = b.sub_root[s];
            }
        }
    }
    for i in 0..b.len() {
        if b.tags[i] != Tag::Block {
            continue;
        }
        for &m in b.record(b.data[i][0]) {
            let m = m as usize;
            if m >= b.len() || b.tags[m] != Tag::Store {
                continue;
            }
            let p = b.view(b.data[m][0]);
            let Some(l) = p.local().map(|l| l as usize) else {
                continue;
            };
            if !matches!(out[l], Local::Value(d) if d > 1)
                || !p.steps(b).all(|s| matches!(s, Proj::Field(_)))
            {
                continue;
            }
            if home[l] == NONE {
                home[l] = u32_of(i);
            } else if home[l] != u32_of(i) {
                out[l] = Local::Place;
            }
        }
    }
}

/// The local whose own storage place word `w` names, directly or through a
/// chain of reads, when no step on the way is a dereference, which leaves the local for what
/// its reference refers to (`[*$self .infos]`).
fn storage_local(b: &Body, mut w: u32) -> Option<u32> {
    for _ in 0..64 {
        let view = b.view(w);
        if view.steps(b).any(|s| matches!(s, Proj::Deref)) {
            return None;
        }
        match view.root {
            Root::Local(l) => return Some(l),
            Root::Value(r) if b.tags[r as usize] == Tag::Read => w = b.data[r as usize][0],
            _ => return None,
        }
    }
    None
}

/// One level of an instruction's statement chain: the block, the position
/// in it, and the statement there.
pub(crate) type Level = (u32, u32, u32);

/// The statements around instruction `i`, innermost first, as (block,
/// position, statement), to its sub-body's root.
pub(crate) fn statement_chain(topo: &Topology, i: u32, out: &mut Vec<Level>) {
    out.clear();
    let mut x = i;
    loop {
        let blk = topo.blk[x as usize];
        if blk == NONE {
            return;
        }
        out.push((blk, topo.pos[x as usize], x));
        if topo.is_root[blk as usize] || topo.owner[blk as usize] == NONE {
            return;
        }
        x = topo.owner[blk as usize];
    }
}

/// The pass's tables, reused across bodies.
#[derive(Default)]
pub(crate) struct Tables {
    classes: Vec<Local>,
    /// Per local: `NONE` while it may be forwarded, `MANY` once not.
    state: Vec<u32>,
    /// Each whole store and read of a local that may be forwarded, as
    /// (local, instruction), then in the order its block runs them.
    names: Vec<(u32, u32)>,
    /// Per instruction: the value a forwarded read stands for, or `NONE`.
    to: Vec<u32>,
    /// Each store whose value a read forwards, with that read.
    pairs: Vec<(u32, u32)>,
    /// Statements to delete: each forwarded store and its read.
    dead: Vec<u32>,
}

const MANY: u32 = NONE - 1;

/// Whether value `v` may be forwarded as far as its own kind goes: any
/// instruction's value but a read of memory a reference or a list's
/// buffer holds. Stored into a binding local, such a read borrows where a
/// call lends the local (`borrow`, rule 3); read where the call takes it,
/// it would copy.
fn local_read(b: &Body, v: usize, places: &mut hd_base::HashMap<u32, bool>) -> bool {
    if b.tags[v] != Tag::Read {
        return true;
    }
    *places.entry(b.data[v][0]).or_insert_with(|| {
        let p = b.view(b.data[v][0]);
        matches!(p.root, Root::Local(_))
            && p.steps(b)
                .inspect(|_| super::flow::charge(1))
                .all(|s| matches!(s, Proj::Field(_) | Proj::Variant(_)))
    })
}

/// A plain statement has no call, store, suspension or child block, so the
/// forwarded value's uses see what the local's read saw.
fn plain(tag: Tag) -> bool {
    matches!(
        tag,
        Tag::Read
            | Tag::Prim
            | Tag::Coerce
            | Tag::NewStruct
            | Tag::NewTuple
            | Tag::NewVariant
            | Tag::Is
            | Tag::CopyStruct
    )
}

/// Lexical dominance in structured control flow: a store dominates a use
/// inside its block when its statement precedes the use's containing child.
/// Ignore separately listed child blocks; their owner visits each once.
fn lexical_intervals(b: &Body, topo: &Topology, mut visit: impl FnMut()) -> (Vec<u32>, Vec<u32>) {
    let mut start = vec![NONE; b.len()];
    let mut end = vec![NONE; b.len()];
    let mut stack = Vec::new();
    let mut clock = 0;
    for &root in &b.sub_root {
        stack.push((root, false));
        while let Some((value, finish)) = stack.pop() {
            visit();
            let i = value as usize;
            if finish {
                end[i] = clock;
                continue;
            }
            if start[i] != NONE {
                continue;
            }
            start[i] = clock;
            clock += 1;
            stack.push((value, true));
            if b.tags[i] == Tag::Block {
                for &member in b.record(b.data[i][0]).iter().rev() {
                    if b.tags[member as usize] != Tag::Block
                        || topo.owner[member as usize] == NONE && !topo.is_root[member as usize]
                    {
                        stack.push((member, false));
                    }
                }
            } else {
                for_blocks(b, i, |child| {
                    if topo.owner[child as usize] == value && !topo.is_root[child as usize] {
                        stack.push((child, false));
                    }
                });
            }
        }
    }
    (start, end)
}

/// One barrier census makes each store/read interval a constant-time query.
fn forwarding_barriers(b: &Body, mut visit: impl FnMut()) -> Vec<u32> {
    let mut barrier = vec![NONE; b.len()];
    for i in 0..b.len() {
        visit();
        if b.tags[i] != Tag::Block {
            continue;
        }
        let mut last = NONE;
        for (pos, &member) in b.record(b.data[i][0]).iter().enumerate() {
            visit();
            let m = member as usize;
            barrier[m] = last;
            if !plain(b.tags[m]) {
                last = u32_of(pos);
            }
        }
    }
    barrier
}

/// Local definitions can follow their reads in block layout. Resolve the
/// forwarding graph once, including forward edges, without native recursion.
fn canonical_values(to: &mut [u32], mut visit: impl FnMut()) {
    let mut state = vec![0u8; to.len()];
    let mut path = Vec::new();
    for start in 0..to.len() {
        visit();
        if state[start] != 0 {
            continue;
        }
        let mut at = start;
        while state[at] == 0 && to[at] != NONE {
            visit();
            state[at] = 1;
            path.push(at);
            at = to[at] as usize;
        }
        let root = if state[at] == 1 || state[at] == 3 {
            NONE
        } else if to[at] == NONE {
            state[at] = 2;
            u32_of(at)
        } else {
            to[at]
        };
        while let Some(at) = path.pop() {
            visit();
            to[at] = root;
            state[at] = if root == NONE { 3 } else { 2 };
        }
    }
}

/// Value locals that only rename another (`b := a`): each read of `b` reads
/// `a`, and the store and its read go. Both name one value for all of `b`'s
/// life, since neither is stored again or changed in place, and insertion
/// then keeps `a` until `b`'s last use. `b` has one whole store, of a whole
/// read of `a`, and every use of it follows that store in the store's block.
/// It is no parameter and no closure captures it. A local that holds a
/// reference, but a function value's, keeps its name, as in [`forward`], and
/// a body that suspends keeps its locals.
pub(crate) fn aliases(
    b: &mut Body,
    cx: &dyn super::OwnCx,
    topo: &mut Topology,
    t: &mut Tables,
    edits: &mut splice::Tables,
) -> Result<(), String> {
    let stored_read = |b: &Body, i: usize| {
        if b.tags[i] != Tag::Store {
            return None;
        }
        let p = b.view(b.data[i][0]);
        let to = p.local().filter(|_| p.whole())?;
        let r = Ref(b.data[i][1]).as_inst()?.0 as usize;
        let q = (b.tags[r] == Tag::Read).then(|| b.view(b.data[r][0]))?;
        let from = q.local().filter(|_| q.whole())?;
        Some((to, from, r))
    };
    if b.tags.iter().any(|&tag| tag.is_await())
        || cx.suspending(b.item)
        || !(0..b.len()).any(|i| stored_read(b, i).is_some())
    {
        return Ok(());
    }
    classify(b, &mut t.classes);
    topo.build(b);
    let n = b.local_ty.len();
    // Locals a change in place reaches, whose copies differ afterwards, and
    // locals a closure captures.
    let mut fixed = vec![true; n];
    let mut unshared = vec![true; n];
    for c in &b.cap_local {
        unshared[c.idx()] = false;
    }
    for i in 0..b.len() {
        for (_, v) in super::changed(b, i) {
            if (v as usize) < b.len()
                && b.tags[v as usize] == Tag::Read
                && let Some(l) = b.view(b.data[v as usize][0]).local()
            {
                fixed[l as usize] = false;
            }
        }
    }
    let mut named = vec![0u32; b.len()];
    for i in 0..b.len() {
        // A loan names its site, which is no use of it.
        let member = matches!(b.tags[i], Tag::Block | Tag::LoanBegin);
        crate::ir::slots(b, i, |_, value, slot| {
            let statement = member && matches!(slot, crate::ir::Word::Inst);
            if !statement && let Some(n) = named.get_mut(value as usize) {
                *n += 1;
            }
        });
    }
    let once = |c: &[Local], l: u32| c[l as usize] == Local::Value(1);
    let touches = Touches::build(b);
    let mut to: Vec<u32> = vec![NONE; n];
    let mut stores = Vec::new();
    for i in 0..b.len() {
        let Some((x, from, r)) = stored_read(b, i) else {
            continue;
        };
        let (xi, fi) = (x as usize, from as usize);
        if x != from
            && named[r] == 1
            && once(&t.classes, x)
            && once(&t.classes, from)
            && b.local_flags[xi] & crate::ir::local_flags::PARAM == 0
            && unshared[xi]
            && fixed[xi]
            && fixed[fi]
            && b.local_ty[xi] == b.local_ty[fi]
            && cx.counted(b.local_ty[xi])
            && (!cx.holds_ref(b.local_ty[xi]) || cx.function_value(b.local_ty[xi]))
            && uses_follow(topo, &touches, x, i)
        {
            to[xi] = from;
            stores.push((u32_of(i), u32_of(r)));
        }
    }
    if stores.is_empty() {
        return Ok(());
    }
    let resolve = |mut l: u32| {
        while to[l as usize] != NONE {
            l = to[l as usize];
        }
        l
    };
    for i in 0..b.len() {
        if !matches!(b.tags[i], Tag::Read | Tag::Store | Tag::Ref) {
            continue;
        }
        let word = b.data[i][0];
        if let Some(l) = b.view(word).local().filter(|&l| to[l as usize] != NONE) {
            let new = resolve(l);
            if word & crate::ir::place::BARE_LOCAL != 0 {
                b.data[i][0] = new | crate::ir::place::BARE_LOCAL;
            } else {
                b.extra[word as usize + 2] = new;
            }
        }
    }
    edits.clear();
    for (s, r) in stores {
        edits.remove(s);
        edits.remove(r);
    }
    splice::apply(b, topo, edits)?;
    edits.clear();
    Ok(())
}

/// Per local, the instructions that read it, store it or take a reference
/// to it, in body order: `items[starts[l]..starts[l + 1]]`. One pass.
struct Touches {
    starts: Vec<u32>,
    items: Vec<u32>,
}

impl Touches {
    fn build(b: &Body) -> Touches {
        let local_of = |i: usize| {
            matches!(b.tags[i], Tag::Read | Tag::Store | Tag::Ref)
                .then(|| b.view(b.data[i][0]).local())
                .flatten()
        };
        crate::work::forward_use_work(b.len());
        let mut starts = vec![0u32; b.local_ty.len() + 1];
        for i in 0..b.len() {
            if let Some(l) = local_of(i) {
                starts[l as usize + 1] += 1;
            }
        }
        for l in 0..b.local_ty.len() {
            starts[l + 1] += starts[l];
        }
        let mut next = starts.clone();
        let mut items = vec![0u32; starts[b.local_ty.len()] as usize];
        for i in 0..b.len() {
            if let Some(l) = local_of(i) {
                items[next[l as usize] as usize] = u32_of(i);
                next[l as usize] += 1;
            }
        }
        Touches { starts, items }
    }

    fn of(&self, l: u32) -> &[u32] {
        &self.items[self.starts[l as usize] as usize..self.starts[l as usize + 1] as usize]
    }
}

/// Whether every read and every reference or store through local `l` comes
/// after store `s` in `s`'s block. Walks only `l`'s own instructions.
fn uses_follow(topo: &Topology, touches: &Touches, l: u32, s: usize) -> bool {
    let home = topo.blk[s];
    let own = touches.of(l);
    crate::work::forward_use_work(own.len());
    own.iter().all(|&i| {
        if i as usize == s {
            return true;
        }
        let mut x = i;
        while x != NONE && topo.blk[x as usize] != home {
            x = if topo.is_root[x as usize] {
                NONE
            } else {
                topo.blk[x as usize]
            };
        }
        x != NONE && topo.pos[x as usize] > topo.pos[s]
    })
}

/// Forwards the values a value local carries from a store to one read
/// (steps 6 and 7a of the migration). The local is a [`Local::Value`],
/// not a parameter, whose every naming is a whole `Store [$l]` or a whole
/// `Read [$l]`, all in one block, with nothing else naming it (no
/// capture). Each store starts a new value: when the next naming after
/// it is its value's one read, the store's value is an instruction's
/// value of the local's type, and only [`plain`] statements are between
/// them, the read's consumers take the stored `%v` itself, and the store
/// and the read go. A single-definition Copy value without Drop whose
/// sole whole read only supplies tag/field readers keeps a literal's owner:
/// field reads project directly from that local, including in dominated
/// child blocks. Call and scope results forward as values. This preserves
/// in-place construction of nested aggregates
/// instead of flattening every prefix separately. So `%v` has the
/// uses the local's read had: consumed
/// in its own block where the read moved, lent where it lent. Other
/// stores of the local stay, as do reads of them. A counted local stored
/// with a value made from its own read (`s += "x"`) is not forwarded: the
/// backend appends to its buffer in place. An inlined copy's
/// parameter binding (`self := %v`) and a re-store read right after
/// (`s = b; s.len()`) are the usual such values. A body that suspends
/// keeps its locals. Rebuilds nothing for a body with no such value.
pub(crate) fn forward(
    b: &mut Body,
    cx: &dyn super::OwnCx,
    topo: &mut Topology,
    t: &mut Tables,
    edits: &mut splice::Tables,
) -> Result<(), String> {
    if b.tags.iter().any(|&tag| tag.is_await()) {
        return Ok(());
    }
    classify(b, &mut t.classes);
    t.state.clear();
    let mut any = false;
    for (l, c) in t.classes.iter().enumerate() {
        // A local that holds a reference keeps its name: the backend's
        // loan elision tells two references apart by the local each comes
        // from (`alias := node` beside `node`).
        let candidate = matches!(*c, Local::Value(d) if d > 0)
            && b.local_flags[l] & crate::ir::local_flags::PARAM == 0
            && !cx.holds_ref(b.local_ty[l]);
        any |= candidate;
        t.state.push(if candidate { NONE } else { MANY });
    }
    if !any {
        return Ok(());
    }
    // Before insertion: no ownership statement names a place yet.
    let named = |b: &Body, i: usize| match b.tags[i] {
        Tag::Read | Tag::Store | Tag::Ref => Some(b.view(b.data[i][0])),
        _ => None,
    };
    t.names.clear();
    for i in 0..b.len() {
        if b.tags[i] == Tag::Closure {
            let rec = b.record(b.data[i][1]);
            for c in rec[0]..rec[0] + rec[1] {
                t.state[b.cap_local[c as usize].raw() as usize] = MANY;
            }
            continue;
        }
        let Some(p) = named(b, i) else {
            continue;
        };
        let Some(l) = p.local() else {
            continue;
        };
        if t.state[l as usize] == MANY {
            continue;
        }
        if p.whole() && matches!(b.tags[i], Tag::Store | Tag::Read) {
            t.names.push((l, u32_of(i)));
        } else {
            t.state[l as usize] = MANY;
        }
    }
    // A counted local stored with a value made from its own read
    // (`s += "x"`, `s = s + t`) keeps its local: the backend changes such
    // a value in place, appending to the local's unique buffer.
    for &(l, s) in &t.names {
        let s = s as usize;
        if b.tags[s] != Tag::Store || !cx.counted(b.local_ty[l as usize]) {
            continue;
        }
        let Some(v) = Ref(b.data[s][1]).as_inst().map(|v| v.0 as usize) else {
            continue;
        };
        if v >= b.len() {
            continue;
        }
        let mut own_read = false;
        crate::ir::slots(b, v, |_, x, slot| {
            own_read |= matches!(slot, crate::ir::Word::Value(_))
                && (x as usize) < b.len()
                && b.tags[x as usize] == Tag::Read
                && b.view(b.data[x as usize][0]).local() == Some(l);
        });
        if own_read {
            t.state[l as usize] = MANY;
        }
    }
    let state = &t.state;
    t.names.retain(|&(l, _)| state[l as usize] != MANY);
    // Whether store `s` of local `l` stores an instruction's value of the
    // local's type that may be forwarded.
    let mut read_places = hd_base::HashMap::default();
    let mut forwardable = |b: &Body, s: usize, l: u32| {
        let v = b.data[s][1];
        Ref(v).as_inst().is_some_and(|v| {
            (v.0 as usize) < b.len() && b.ty[v.0 as usize] == b.local_ty[l as usize]
        }) && local_read(b, v as usize, &mut read_places)
    };
    if !t
        .names
        .iter()
        .any(|&(l, i)| b.tags[i as usize] == Tag::Store && forwardable(b, i as usize, l))
    {
        return Ok(());
    }
    topo.build(b);
    t.names
        .sort_stable_by_key(|&(l, i)| (l, topo.blk[i as usize], topo.pos[i as usize]));
    t.to.clear();
    t.to.resize(b.len(), NONE);
    t.pairs.clear();
    // Index the last barrier before each member once, rather than scanning
    // overlapping store/read intervals.
    let barrier = forwarding_barriers(b, || {});
    let whole_pair = t
        .names
        .chunk_by(|x, y| x.0 == y.0)
        .any(|group| group.len() == 2);
    let mut projections = hd_base::HashMap::default();
    let (mut projected, mut readers, mut kept_reader) = if whole_pair {
        (
            vec![false; b.len()],
            vec![true; b.len()],
            vec![false; b.len()],
        )
    } else {
        (Vec::new(), Vec::new(), Vec::new())
    };
    if whole_pair {
        let mut ops = Vec::new();
        for i in 0..b.len() {
            super::operands(b, i, &mut ops);
            for op in &ops {
                let value = op.value as usize;
                if op.role == Role::Dropped {
                    kept_reader[value] = true;
                    continue;
                }
                let field = b.tags[i] == Tag::Read && {
                    let p = b.view(b.data[i][0]);
                    p.root == Root::Value(op.value)
                        && !p.whole()
                        && *projections
                            .entry(b.data[i][0])
                            .or_insert_with(|| p.in_place(b))
                };
                projected[value] |= field;
                kept_reader[value] |= !field;
                readers[value] &= field
                    || matches!(b.tags[i], Tag::Match | Tag::SwitchTag | Tag::Is)
                        && b.data[i][0] == op.value;
            }
        }
    }
    // Only tag/field readers can project directly through a stable owner.
    // Other consumers keep their binding's ownership and join facts.
    // Build dominance intervals only when a projection reader can use them.
    let intervals = whole_pair
        .then(|| {
            t.names.chunk_by(|x, y| x.0 == y.0).any(|group| {
                let [(_, a), (_, z)] = group else {
                    return false;
                };
                let (a, z) = (*a as usize, *z as usize);
                let r = match (b.tags[a], b.tags[z]) {
                    (Tag::Store, Tag::Read) => z,
                    (Tag::Read, Tag::Store) => a,
                    _ => return false,
                };
                topo.blk[a] != topo.blk[z] && projected[r] && readers[r]
            })
        })
        .filter(|&needed| needed)
        .map(|_| lexical_intervals(b, topo, || {}));
    let mut shapes = hd_base::HashMap::default();
    for group in t.names.chunk_by(|x, y| x.0 == y.0) {
        let (l, blk) = (group[0].0, topo.blk[group[0].1 as usize]);
        if blk == NONE || group.iter().any(|&(_, i)| topo.blk[i as usize] != blk) {
            if let [(_, a), (_, z)] = group
                && let Some((start, end)) = &intervals
            {
                let (a, z) = (*a as usize, *z as usize);
                let (s, r) = if b.tags[a] == Tag::Store {
                    (a, z)
                } else {
                    (z, a)
                };
                if !projected[r] || !readers[r] {
                    continue;
                }
                let home = topo.blk[s];
                let safe_shape = *shapes.entry(b.local_ty[l as usize]).or_insert_with(|| {
                    cx.copies(b.local_ty[l as usize]) == super::Tri::Yes
                        && cx.holds_drop(b.local_ty[l as usize]) == super::Tri::No
                });
                if b.tags[s] == Tag::Store
                    && b.tags[r] == Tag::Read
                    && t.classes[l as usize] == Local::Value(1)
                    && safe_shape
                    && home != NONE
                    && start[s] != NONE
                    && start[r] != NONE
                    && start[home as usize] <= start[r]
                    && start[r] < end[home as usize]
                    && start[s] < start[r]
                    && forwardable(b, s, l)
                {
                    t.to[r] = b.data[s][1];
                    t.pairs.push((u32_of(s), u32_of(r)));
                }
            }
            continue;
        }
        for (k, w) in group.windows(2).enumerate() {
            let (s, r) = (w[0].1 as usize, w[1].1 as usize);
            let read_again = group
                .get(k + 2)
                .is_some_and(|&(_, x)| b.tags[x as usize] == Tag::Read);
            if b.tags[s] != Tag::Store
                || b.tags[r] != Tag::Read
                || read_again
                || !forwardable(b, s, l)
            {
                continue;
            }
            if barrier[r] == NONE || barrier[r] <= topo.pos[s] {
                t.to[r] = b.data[s][1];
                t.pairs.push((u32_of(s), u32_of(r)));
            }
        }
    }
    if t.pairs.is_empty() {
        return Ok(());
    }
    // A read some instruction names other than as a value, a provider or
    // a block's statement keeps its local. A loan's
    // site moves to the value the read forwards to instead.
    for i in 0..b.len() {
        let (to, member) = (&mut t.to, matches!(b.tags[i], Tag::Block | Tag::LoanBegin));
        crate::ir::slots(b, i, |_, value, slot| {
            let named = match slot {
                crate::ir::Word::Value(_)
                | crate::ir::Word::Provider
                | crate::ir::Word::ProviderRef => false,
                crate::ir::Word::Inst => !member,
                crate::ir::Word::Block => true,
            };
            if named && let Some(w) = to.get_mut(value as usize) {
                *w = NONE;
            }
        });
    }
    // Keep the owning local materialized once. Project through its whole
    // read into that stable place. The backend's destination planner writes
    // nested struct/tuple literals in one pass when their local survives;
    // erasing it would copy the flattened leaves of every literal prefix.
    // Calls and scope results already have their own materialized value.
    let mut owners = vec![NONE; b.len()];
    for &(s, r) in &t.pairs {
        let r = r as usize;
        if t.to[r] == NONE || projected.get(r) != Some(&true) || readers.get(r) != Some(&true) {
            continue;
        }
        let Some(local) = b.view(b.data[s as usize][0]).local() else {
            continue;
        };
        if t.classes[local as usize] != Local::Value(1)
            || !matches!(
                b.tags[b.data[s as usize][1] as usize],
                Tag::NewStruct | Tag::NewTuple
            )
        {
            continue;
        }
        let ty = b.local_ty[local as usize];
        let safe = *shapes.entry(ty).or_insert_with(|| {
            cx.copies(ty) == super::Tri::Yes && cx.holds_drop(ty) == super::Tri::No
        });
        if safe {
            owners[r] = local;
            t.to[r] = NONE;
        }
    }
    let mut places = hd_base::HashMap::default();
    for i in 0..b.len() {
        let p = match b.tags[i] {
            Tag::Read | Tag::Store | Tag::Ref => b.view(b.data[i][0]),
            _ => continue,
        };
        if let Root::Value(r) | Root::Ptr(r) = p.root
            && let Some(w) = t.to.get_mut(r as usize)
        {
            let local = owners[r as usize];
            if local != NONE && b.tags[i] == Tag::Read {
                let word = b.data[i][0];
                let record = *places.entry(word).or_insert_with(|| {
                    let mut fields = b.record(word).to_vec();
                    fields[0] = crate::ir::place::ROOT_LOCAL;
                    fields[1] = local;
                    let record = u32_of(b.extra.len());
                    b.extra.push(u32_of(fields.len()));
                    b.extra.extend(fields);
                    record
                });
                b.data[i][0] = record;
            }
            let reads_value = b.tags[i] == Tag::Read
                && matches!(p.root, Root::Value(_))
                && !p.whole()
                && *projections
                    .entry(b.data[i][0])
                    .or_insert_with(|| p.in_place(b));
            if !reads_value {
                *w = NONE;
            }
        }
    }
    // Canonicalize each edge once before choosing deletions. An ambiguous
    // cycle keeps its original stores and reads rather than losing an owner.
    canonical_values(&mut t.to, || {});
    t.dead.clear();
    for (r, &local) in owners.iter().enumerate() {
        if local != NONE && !kept_reader[r] {
            t.dead.push(u32_of(r));
        }
    }
    for &(s, r) in &t.pairs {
        if t.to[r as usize] != NONE {
            t.dead.extend([s, r]);
        }
    }
    if t.dead.is_empty() {
        return Ok(());
    }
    let mut writes = Vec::new();
    for i in 0..b.len() {
        crate::ir::slots(b, i, |at, value, slot| {
            let site = slot == crate::ir::Word::Inst && b.tags[i] == Tag::LoanBegin;
            if (site
                || matches!(
                    slot,
                    crate::ir::Word::Value(_)
                        | crate::ir::Word::Provider
                        | crate::ir::Word::ProviderRef
                ))
                && t.to
                    .get(value as usize)
                    .is_some_and(|&w| w != NONE && !(site && Ref(w).as_inst().is_none()))
            {
                writes.push((i, at, t.to[value as usize]));
            }
        });
    }
    for (i, at, v) in writes {
        match at {
            crate::ir::Loc::Data(k) => b.data[i][usize::from(k)] = v,
            crate::ir::Loc::Extra(x) => b.extra[x as usize] = v,
        }
    }
    edits.clear();
    for &d in &t.dead {
        edits.remove(d);
    }
    splice::apply(b, topo, edits)?;
    edits.clear();
    Ok(())
}

#[cfg(test)]
mod forwarding_cost_tests {
    use super::*;
    use crate::ir::BodyKind;
    use hd_base::DefId;

    fn node(b: &mut Body, tag: Tag, data: [u32; 2]) -> u32 {
        let value = u32_of(b.len());
        b.tags.push(tag);
        b.data.push(data);
        value
    }

    fn block(b: &mut Body, members: &[u32]) -> u32 {
        let record = u32_of(b.extra.len());
        b.extra.push(u32_of(members.len()));
        b.extra.extend_from_slice(members);
        node(b, Tag::Block, [record, NONE])
    }

    #[test]
    fn forwarding_indexes_are_linear_at_width_and_depth() {
        for width in [1_000, 10_000] {
            for depth in [1, 20] {
                let mut b = Body::new(DefId::from_raw(4), BodyKind::Fn);
                let mut members = Vec::new();
                let mut expected = Vec::new();
                let mut aliases = vec![NONE];
                for _ in 0..width {
                    let source = node(&mut b, Tag::Prim, [0, NONE]);
                    let read = node(&mut b, Tag::Prim, [0, NONE]);
                    let mut value = read;
                    let base = u32_of(aliases.len());
                    aliases.push(NONE);
                    for _ in 0..depth {
                        let child = block(&mut b, &[value]);
                        let none = b.push_record(&[]);
                        value = node(&mut b, Tag::Scope, [child, none]);
                        aliases.push(u32_of(aliases.len()) - 1);
                    }
                    expected.push((source, read, base));
                    members.extend([source, value]);
                }
                let root = block(&mut b, &members);
                b.sub_root.push(root);
                let topo = Topology::new(&b);
                let mut work = 0;
                let (start, end) = lexical_intervals(&b, &topo, || work += 1);
                assert_eq!(work, 2 * b.len());
                for &(source, read, _) in &expected {
                    assert!(start[source as usize] < start[read as usize]);
                    assert!(start[read as usize] < end[root as usize]);
                }
                assert!(start[expected[1].0 as usize] > start[expected[0].1 as usize]);
                let mut work = 0;
                let _ = forwarding_barriers(&b, || work += 1);
                assert!(work <= 2 * b.len());
                let mut work = 0;
                canonical_values(&mut aliases, || work += 1);
                assert!(work <= 3 * aliases.len());
                for &(_, _, base) in &expected {
                    assert!(
                        aliases[base as usize + 1..=base as usize + depth]
                            .iter()
                            .all(|&value| value == base)
                    );
                }
                let mut aliases = vec![NONE; aliases.len()];
                for &(_, _, base) in &expected {
                    for offset in 0..depth {
                        aliases[base as usize + offset] = base + u32_of(offset) + 1;
                    }
                }
                let mut work = 0;
                canonical_values(&mut aliases, || work += 1);
                assert!(work <= 3 * aliases.len());
                for &(_, _, base) in &expected {
                    assert!(
                        aliases[base as usize..base as usize + depth]
                            .iter()
                            .all(|&value| value == base + u32_of(depth))
                    );
                }
                let mut reads = Body::new(DefId::from_raw(4), BodyKind::Fn);
                reads.local_ty.push(hd_types::Ty::STRING);
                let words = crate::ir::Place {
                    root: crate::ir::PlaceRoot::Local(hd_base::LocalId::from_raw(0)),
                    proj: vec![Proj::Field(0); depth],
                }
                .words()
                .expect("a projected local place");
                let record = u32_of(reads.extra.len());
                reads.extra.push(u32_of(words.len()));
                reads.extra.extend(words);
                let mut places = hd_base::HashMap::default();
                let ((), steps) = super::super::flow::work::measure(|| {
                    for _ in 0..width {
                        let r = node(
                            &mut reads,
                            Tag::Read,
                            [record, crate::ir::ReadMode::Copy as u32],
                        );
                        assert!(local_read(&reads, r as usize, &mut places));
                    }
                });
                assert_eq!(steps, depth, "a shared place is scanned once");
            }
        }
    }

    #[test]
    fn cyclic_forwarding_keeps_the_original_definitions() {
        let mut aliases = [1, 0, 1, NONE];
        canonical_values(&mut aliases, || {});
        assert_eq!(aliases, [NONE; 4]);
    }
}
