//! Insertion (`docs/compiler/tir-v2.md`, "Insertion"): the naive, correct
//! ownership of `crates/hd_wasm/DESIGN.md` §23.16 with releases at
//! last use (§23.20), made explicit.
//!
//! 1. **Modes.** Every `use` read becomes `copy`, but a read through a
//!    pointer (`[ptr %p]`) is a `move`: it takes the heap's count.
//! 2. **Temporaries.** An owned value whose one use consumes it, as a
//!    statement of the value's own block (or as that block's tail, which
//!    the block's owner takes), is consumed there and gets no `Drop`. Any
//!    other consumer gets a `Read copy` of the value just before it, which
//!    it consumes instead, so a consumed value always has exactly one use;
//!    the value then gets a `Drop` after the statement of its **home**
//!    block that holds its last use. A coercion that lends a counted
//!    reference as a local one ([`OwnCx::lends`]) consumes nothing, and
//!    its uses are uses of the value it lends. The drops after one statement run
//!    youngest first, so a binding made from a value (a payload's) is
//!    dropped before that value. The home is the innermost block
//!    around the value that holds every use: its own block, or for a value
//!    a match decision makes and an arm reads, the block of the `Match`.
//! 3. **Locals.** An owned local gets a `Drop` after the statement of the
//!    innermost block holding all its accesses that holds the last one
//!    (the emitter's old rule, §23.20). A frame local's accesses include
//!    every use of a value or a local that may point into it (`frame`). Parameters and captures live in their
//!    sub-body's root block. Every owned local is in its sub-body's exit
//!    set.
//! 4. **Jumps.** A `Break`, `Continue` or `ToArm` gets a `Drop` before it
//!    of each value and local whose home it leaves while it may still hold
//!    a count; a `Return` of each such value (the exit set drops the
//!    locals).
//!
//! 5. **Uniqueness.** Every in-place change of a collection place gets an
//!    `IsUnique` of that place just before it: a `Store` through an element
//!    projection (each list on its path, outermost first), and `ListPush`,
//!    `ListFill`, `MapSet` and `MapRemove`, of their collection operand. A change goes
//!    through the reads its place or operand was made from (`xs[i].push(v)`
//!    pushes to the element that `Read [$xs [%i]]` read): each list on such
//!    a read's path gets an `IsUnique` before that read, outermost first,
//!    so the read sees the buffer the change will reach; the walk stops at
//!    a read through a dereference, whose change reaches the referent. A
//!    push's list or a map store's or removal's map read from a place
//!    rooted at a local or a top-level binding names that place instead:
//!    the `IsUnique` is of the place, and the change reads the place right
//!    after it, again where an argument may write, looking each map value
//!    step's entry up again with its key, since growth renumbers entries
//!    ([`changes`]). The backend's intrinsics then check nothing
//!    themselves.
//! 6. **Element references.** A `Ref` of an element place gets an
//!    `IsUnique` of each list on its path, and of each list on the path of
//!    a read its root was made from, outermost first; where that read ran
//!    before the `Ref` (an index call between them may copy the
//!    collection), the base's own lists are made unique again right before
//!    the `Ref`, which reads the base again. The reference counts nothing
//!    (#1336 phase 10): the list's holder lives until its last use.
//!    A path through a shared local reference is exempt: its loan already
//!    prevents storage changes. A local immutable address used by one read-only
//!    direct call is exempt
//!    when its result holds no local reference and no intervening operation
//!    can change storage, and so is one an inline reference binding holds
//!    (an inlined reader's parameter) when nothing in its access can
//!    (`readonly_elements`). Pointer checks and call loans
//!    remain: only the redundant copy-on-write split is omitted.
//!
//! Why it is sound: on every path an owned value is consumed by its one
//! use or dropped once, after its last use or before a jump that leaves
//! its home; a local is dropped after its last access, before a jump that
//! leaves its block, or at the exit, where a place already dropped holds
//! zeros and drops as nothing.

use hd_base::SliceSort as _;
use hd_base::{LocalId, NodeIdx, SubId};
use hd_types::Ty;

use super::reason::LAST_USE;
use super::{
    Loc, Operand, OwnCx, OwnScratch, Role, consumes_counts as consumes, fill, splice, tracked,
};
use crate::ir::{
    Body, IntrinsicOp, NONE, PlaceView, ReadMode, Ref, Root, Tag, Topology, local_flags, place,
    u32_of,
};

/// A place a jump may need to drop: a value or a local (bit 31 set),
/// homed in block `blk`, live from statement `first` (a value's
/// definition) to statement `last` (its consumer's or its last use's, a
/// local's last access).
#[derive(Clone, Copy)]
struct Item {
    blk: u32,
    what: u32,
    first: u32,
    last: u32,
}

const LOCAL_BIT: u32 = 1 << 31;

/// Insertion's dense tables, reused across bodies.
#[derive(Default)]
pub(crate) struct Tables {
    tracked: Vec<bool>,
    /// Immutable loop elements whose existing pre-loop read pins the buffer.
    pinned: Vec<bool>,
    /// Immutable local addresses lent only to a read-only direct call.
    readonly_elements: Vec<bool>,
    /// The uses of each tracked value, in compressed rows by value.
    pub(super) start: Vec<u32>,
    fill: Vec<u32>,
    pub(super) uses: Vec<(u32, Operand)>,
    ops: Vec<Operand>,
    /// The chain of blocks around a place, innermost first, with the
    /// statement position in each; `mark` is a chain block's level plus 1.
    mark: Vec<u32>,
    pub(super) chain: Vec<(u32, u32)>,
    levels: Vec<(u32, u32)>,
    /// A value's uses and those of the coercions that lend it (rule 2).
    lent: Vec<usize>,
    /// Local accesses as (sub-body, local, instruction), sorted.
    acc: Vec<(u32, u32, u32)>,
    /// Entry locals as (sub-body, local), sorted: parameters and a
    /// closure body's captures.
    entries: Vec<(u32, u32)>,
    /// Per local: a stamp of the sub-body whose entry local it is while
    /// that sub-body's locals are placed, whether a cell may hold it, and
    /// whether it was placed.
    entry: Vec<u32>,
    celled: Vec<bool>,
    placed: Vec<u32>,
    /// The places jumps may drop, in compressed rows by block.
    items: Vec<Item>,
    item_start: Vec<u32>,
    sorted: Vec<Item>,
    stack: Vec<u32>,
    exits: Vec<(SubId, LocalId)>,
    /// Per read a change goes through (rules 5 and 6): whether the lists
    /// on its path have their `IsUnique` before it (bit 1), and whether
    /// a reference walk has covered it (bit 2), so checks are placed once.
    walked: Vec<u8>,
    /// The collection changes' operands ([`changes`]), and as (key,
    /// change) each key a change looks a map entry up with again.
    changes: Vec<Change>,
    relook: Vec<(u32, u32)>,
    /// Per read: the change that reads its place again, or `NONE`.
    reread: Vec<u32>,
    /// Per instruction: [`read_root`]'s answer, built once ([`read_roots`]).
    roots: Vec<u32>,
    /// The element projections of one place: the `extra` position of each
    /// element word.
    elems: Vec<u32>,
    /// The drops after last uses (rules 2 and 3), placed once every value
    /// and local is placed, so that the drops after one statement run
    /// youngest first ([`after_drops`]).
    after: Vec<After>,
}

/// A `Drop` after a last use: its block and position, its place's age (the
/// instruction that defines the value, or a local's first access; 0 for
/// an entry local), and its place word and syntax node.
#[derive(Clone, Copy)]
struct After {
    blk: u32,
    pos: u32,
    age: u32,
    word: u32,
    syn: NodeIdx,
}

impl Tables {
    fn reset(&mut self, n: usize, locals: usize) {
        fill(&mut self.tracked, n, false);
        fill(&mut self.start, n + 1, 0);
        fill(&mut self.fill, n + 1, 0);
        fill(&mut self.mark, n, 0);
        fill(&mut self.entry, locals, NONE);
        fill(&mut self.celled, locals, false);
        fill(&mut self.placed, locals, NONE);
        fill(&mut self.item_start, n + 1, 0);
        fill(&mut self.walked, n, 0);
        fill(&mut self.reread, n, NONE);
        self.elems.clear();
        self.changes.clear();
        self.relook.clear();
        self.after.clear();
        self.uses.clear();
        self.ops.clear();
        self.chain.clear();
        self.levels.clear();
        self.acc.clear();
        self.entries.clear();
        self.items.clear();
        self.sorted.clear();
        self.stack.clear();
        self.exits.clear();
    }

    /// Walks up from `(blk, pos)` to the first block of the marked chain:
    /// its level and the statement position there.
    pub(super) fn meet(&self, topo: &Topology, mut blk: u32, mut pos: u32) -> Option<(u32, u32)> {
        loop {
            let m = self.mark[blk as usize];
            if m != 0 {
                return Some((m - 1, pos));
            }
            (blk, pos) = topo.up(blk)?;
        }
    }

    /// Marks the chain of blocks from `(blk, pos)` up.
    pub(super) fn mark_chain(&mut self, topo: &Topology, mut blk: u32, mut pos: u32) {
        self.chain.clear();
        loop {
            self.chain.push((blk, pos));
            self.mark[blk as usize] = u32::try_from(self.chain.len()).expect("depth");
            match topo.up(blk) {
                Some(next) => (blk, pos) = next,
                None => break,
            }
        }
    }

    pub(super) fn unmark_chain(&mut self) {
        for &(blk, _) in &self.chain {
            self.mark[blk as usize] = 0;
        }
    }
}

/// Where use `(u, op)` stands: `u`'s block and position, or for a block's
/// tail, the end of that block.
fn at(b: &Body, topo: &Topology, u: u32, op: &Operand) -> Option<(u32, u32)> {
    if op.role == Role::Tail {
        return Some((u, block_len(b, u)));
    }
    let blk = topo.blk[u as usize];
    (blk != NONE).then(|| (blk, topo.pos[u as usize]))
}

/// The owner a use's block tail goes to, for [`consumes`].
fn tail_owner(topo: &Topology, u: u32, op: &Operand) -> u32 {
    if op.role == Role::Tail && !topo.is_root[u as usize] {
        topo.owner[u as usize]
    } else {
        NONE
    }
}

fn block_len(b: &Body, blk: u32) -> u32 {
    b.extra
        .get(b.data[blk as usize][0] as usize)
        .copied()
        .unwrap_or(0)
}

/// The root local of a place word, or `NONE` for a top-level binding.
fn named_root(b: &Body, word: u32) -> Option<u32> {
    match b.view(word).root {
        Root::Local(l) => Some(l),
        Root::Global(..) => Some(NONE),
        _ => None,
    }
}

/// The syntax node of statement `pos` of block `blk`, for a statement the
/// pass places after it, so the dumps show it beside that statement.
fn statement_syn(b: &Body, blk: u32, pos: u32) -> NodeIdx {
    b.record(b.data[blk as usize][0])
        .get(pos as usize)
        .map_or(b.syn[blk as usize], |&x| b.syn[x as usize])
}

/// A new place record `[%v]`.
fn value_place(b: &mut Body, v: u32) -> u32 {
    let at = u32_of(b.extra.len());
    b.extra.extend([2, place::ROOT_VALUE, v]);
    at
}

/// Runs insertion over every sub-body of `b`.
pub(crate) fn run(b: &mut Body, cx: &dyn OwnCx, scratch: &mut OwnScratch) -> Result<(), String> {
    for (i, &tag) in b.tags.iter().enumerate() {
        match tag {
            Tag::Hole | Tag::Poison => {
                return Err(format!("`{}` at %{i}", tag.name()));
            }
            Tag::Drop | Tag::IsUnique | Tag::FlagSet | Tag::FlagClear => {
                return Err(format!("an ownership statement `{}` at %{i}", tag.name()));
            }
            Tag::Call | Tag::Await | Tag::CallValue | Tag::AwaitValue | Tag::DefaultCall => {
                let Some(footer) = b.call_footer(i) else {
                    return Err(format!("missing call provider footer at %{i}"));
                };
                if b.extra[footer] > 2 {
                    return Err(format!("malformed call provider footer at %{i}"));
                }
            }
            _ => {}
        }
    }
    if !b.exit_drops.is_empty() {
        return Err("an exit set before insertion".into());
    }
    let n = b.len();
    scratch.topo.build(b);
    let (topo, t, edits) = (&scratch.topo, &mut scratch.insert, &mut scratch.splice);
    edits.clear();
    t.reset(n, b.local_ty.len());
    // Rule 3's accesses of a frame local or a cell local include each use
    // of a value or a local that may point into it (`frame`), one through
    // raw addresses alone too: the drop follows it (`UseKind::DropOnly`).
    super::frame::plan(b, topo, cx, &mut scratch.frame, |i, l, _, _| {
        t.acc.push((topo.sub[i as usize], l, i));
    });
    // A lent cold frame's awaits access the locals it refers to (#1355).
    super::lent::run(b, topo, cx, |i, l| t.acc.push((topo.sub[i as usize], l, i)));
    // Where each local lives, from the frame marks just set.
    let framed = super::frame::runs_framed(b, topo, cx);
    super::storage::run(b, topo, cx, framed);
    pinned_elements(b, topo, &mut t.pinned);
    t.readonly_elements = super::readonly_elements::Calls::new(b).elements(b, cx, topo);
    for i in 0..n {
        t.tracked[i] = tracked(b, cx, i);
    }
    collect_uses(b, t);
    read_roots(b, topo, &mut t.roots);
    for i in 0..n {
        changes(b, topo, t, i);
    }
    values(b, topo, cx, t, edits)?;
    locals(b, topo, cx, t, edits);
    after_drops(t, edits);
    jumps(b, topo, t, edits);
    // Known-null sees allocation; recorded before each `IsUnique`, which stays last.
    super::storage::boxes(b, topo, edits);
    uniqueness(b, topo, cx, t, edits);
    for i in 0..n {
        if b.tags[i] == Tag::Read && b.data[i][1] == ReadMode::Use as u32 {
            // A read through a pointer moves the value out
            // (`module.rt.ptr.read`).
            let ptr = b.ptr_target(i).is_some();
            b.data[i][1] = if ptr { ReadMode::Move } else { ReadMode::Copy } as u32;
        }
    }
    t.exits.sort_stable_by_key(|(s, l)| (s.raw(), l.raw()));
    t.exits.dedup();
    b.exit_drops.clone_from(&t.exits);
    splice::apply(b, topo, edits)
}

/// The uses of each tracked value ([`super::use_rows`]).
fn collect_uses(b: &Body, t: &mut Tables) {
    let (tracked, blank) = (
        &t.tracked,
        Operand {
            value: NONE,
            role: Role::Lend,
            at: Loc::Data(0),
        },
    );
    let keep =
        |_, op: &Operand| (op.role != Role::Dropped && tracked[op.value as usize]).then_some(*op);
    super::use_rows(b, &mut t.ops, keep, blank, (&mut t.start, &mut t.uses));
}

/// Rule 2: each tracked value is consumed by its one use, or each consumer
/// gets a copy and the value a `Drop` after its home's last use.
fn values(
    b: &mut Body,
    topo: &Topology,
    cx: &dyn OwnCx,
    t: &mut Tables,
    edits: &mut splice::Tables,
) -> Result<(), String> {
    for v in 0..b.len() {
        if !t.tracked[v] || topo.blk[v] == NONE {
            continue;
        }
        let (lo, hi) = (t.start[v] as usize, t.start[v + 1] as usize);
        t.mark_chain(topo, topo.blk[v], topo.pos[v]);
        t.levels.clear();
        let mut home = 0;
        let mut stray = None;
        // A coercion that lends the value as a local reference
        // (`ref.convert.lend`) uses it until the reference's own last use.
        let mut lent = std::mem::take(&mut t.lent);
        lent.clear();
        lent.extend(lo..hi);
        let mut x = 0;
        let mut through = Vec::new();
        while x < lent.len() {
            let (u, _) = t.uses[lent[x]];
            if t.tracked[u as usize] && (u as usize) < b.len() {
                super::lent_values(b, cx, u as usize, &mut through);
                let (ulo, uhi) = (
                    t.start[u as usize] as usize,
                    t.start[u as usize + 1] as usize,
                );
                // A suspending call's frame is awaited later: an argument
                // it lends lives until then, since a frame holds no count
                // of a local reference (`ref.count.local`).
                let awaited = matches!(b.tags[u as usize], Tag::Call | Tag::CallValue)
                    && t.uses[ulo..uhi]
                        .iter()
                        .any(|&(w, _)| b.tags[w as usize].is_await());
                if awaited || through.contains(&u32_of(v)) {
                    lent.extend(ulo..uhi);
                }
            }
            x += 1;
        }
        for &k in &lent {
            let (u, op) = t.uses[k];
            // A change that reads its place again no longer uses it.
            if u == t.reread[v] {
                continue;
            }
            match at(b, topo, u, &op).and_then(|(blk, pos)| t.meet(topo, blk, pos)) {
                Some(met) => {
                    home = home.max(met.0);
                    t.levels.push(met);
                }
                None => stray = Some(u),
            }
        }
        t.lent = lent;
        // A key is used again where its change looks its entry up.
        for x in 0..t.relook.len() {
            let u = t.relook[x].1 as usize;
            if t.relook[x].0 == u32_of(v)
                && let Some(met) = t.meet(topo, topo.blk[u], topo.pos[u])
            {
                home = home.max(met.0);
                t.levels.push(met);
            }
        }
        let (h, first) = t.chain[home as usize];
        let last = t
            .levels
            .iter()
            .filter(|(level, _)| *level == home)
            .map(|(_, p)| *p)
            .fold(first, u32::max);
        let own = t.chain[0].0;
        t.unmark_chain();
        if let Some(u) = stray {
            return Err(format!("%{u} uses %{v} outside the blocks around it"));
        }
        // One use, which consumes it as a statement of its own block or as
        // that block's tail.
        if let [(u, op)] = t.uses[lo..hi] {
            let direct = if op.role == Role::Tail {
                u == own
            } else {
                topo.blk[u as usize] == own
            };
            if direct && consumes(b, cx, u as usize, &op, tail_owner(topo, u, &op)) {
                let last = match op.role {
                    Role::Tail => block_len(b, own).saturating_sub(1),
                    _ => topo.pos[u as usize].saturating_sub(1),
                };
                t.items.push(Item {
                    blk: own,
                    what: u32_of(v),
                    first: topo.pos[v],
                    last,
                });
                continue;
            }
        }
        for k in lo..hi {
            let (u, op) = t.uses[k];
            if u == t.reread[v] {
                continue;
            }
            let consumed = consumes(b, cx, u as usize, &op, tail_owner(topo, u, &op));
            let (blk, pos) = match op.role {
                Role::Tail => (u, block_len(b, u)),
                _ => (topo.blk[u as usize], topo.pos[u as usize]),
            };
            if !consumed {
                continue;
            }
            let word = value_place(b, u32_of(v));
            let copy = edits.insert(
                blk,
                pos,
                Tag::Read,
                [word, ReadMode::Copy as u32],
                b.ty[v],
                b.syn[u as usize],
            );
            edits.rewrite(u, op.at, copy);
        }
        let syn = statement_syn(b, h, last);
        let word = value_place(b, u32_of(v));
        let at = (last + 1).min(block_len(b, h));
        t.after.push(After {
            blk: h,
            pos: at,
            age: u32_of(v),
            word,
            syn,
        });
        t.items.push(Item {
            blk: h,
            what: u32_of(v),
            first,
            last,
        });
    }
    Ok(())
}

/// The drops after last uses, youngest first where several follow one
/// statement: a binding that borrows from a value made before it (a match
/// arm's payload binding, from the scrutinee) is dropped before that value,
/// so the borrow's span ends before the value's drop.
fn after_drops(t: &mut Tables, edits: &mut splice::Tables) {
    t.after
        .sort_stable_by_key(|a| (a.blk, a.pos, std::cmp::Reverse(a.age)));
    for a in &t.after {
        edits.insert(a.blk, a.pos, Tag::Drop, [a.word, LAST_USE], Ty::VOID, a.syn);
    }
}

/// Rule 3: each owned local's `Drop` after its last access, and its exit
/// row.
fn locals(b: &Body, topo: &Topology, cx: &dyn OwnCx, t: &mut Tables, edits: &mut splice::Tables) {
    let n = b.len();
    // The entry locals: each closure body's parameters and captures, and
    // the body's own parameters, those in no closure's list.
    let mut in_sub = std::mem::take(&mut t.placed);
    for s in 1..b.sub_params.len() {
        for &l in b.sub_param_locals(s) {
            t.entries.push((u32_of(s), l));
            in_sub[l as usize] = u32_of(s);
        }
    }
    for (l, (&flags, sub)) in b.local_flags.iter().zip(in_sub.iter_mut()).enumerate() {
        if flags & local_flags::PARAM != 0 && *sub == NONE {
            t.entries.push((0, u32_of(l)));
        }
        *sub = NONE;
    }
    t.placed = in_sub;
    for i in 0..n {
        let [a, w] = b.data[i];
        match b.tags[i] {
            // An own-loan counter's use (`own::loans::share_counters`)
            // keeps it as a read does.
            Tag::Read | Tag::Store | Tag::Ref | Tag::OwnLoans => {
                if let Some(l) = b.view(a).local() {
                    t.acc.push((topo.sub[i], l, u32_of(i)));
                    // A reference to the local's own storage puts it in a
                    // cell; one through it, to a referent or an element,
                    // does not.
                    if b.tags[i] == Tag::Ref && b.local_in_place(a).is_some() {
                        t.celled[l as usize] = true;
                    }
                }
            }
            Tag::Closure => {
                let rec = b.record(w);
                let (start, len) = (rec[0] as usize, rec[1] as usize);
                for c in start..start + len {
                    let l = b.cap_local[c].raw();
                    t.acc.push((topo.sub[i], l, u32_of(i)));
                    if b.cap_mode.get(c).is_some_and(|m| m.shares()) {
                        t.celled[l as usize] = true;
                    }
                    t.entries.push((a, l));
                }
            }
            _ => {}
        }
    }
    for &(_, capture) in &b.inlined.shared {
        t.celled[b.cap_local[capture as usize].idx()] = true;
    }
    t.acc.sort_stable();
    t.entries.sort_stable();
    t.entries.dedup();
    let owned =
        |b: &Body, t: &Tables, l: u32| t.celled[l as usize] || cx.counted(b.local_ty[l as usize]);
    let (mut k, mut e) = (0, 0);
    for s in 0..u32_of(b.sub_root.len()) {
        let e0 = e;
        while e < t.entries.len() && t.entries[e].0 == s {
            t.entry[t.entries[e].1 as usize] = s;
            e += 1;
        }
        while k < t.acc.len() && t.acc[k].0 == s {
            let l = t.acc[k].1;
            let mut end = k;
            while end < t.acc.len() && t.acc[end].0 == s && t.acc[end].1 == l {
                end += 1;
            }
            t.placed[l as usize] = s;
            if owned(b, t, l) {
                let entry = t.entry[l as usize] == s;
                place_local(b, topo, t, s, l, k..end, entry);
            }
            k = end;
        }
        // An entry local with no access is dropped at its body's start.
        for x in e0..e {
            let l = t.entries[x].1;
            t.entry[l as usize] = NONE;
            if t.placed[l as usize] == s || !owned(b, t, l) {
                continue;
            }
            let root = b.sub_root[s as usize];
            edits.insert(
                root,
                0,
                Tag::Drop,
                [l | place::BARE_LOCAL, LAST_USE],
                Ty::VOID,
                b.syn[root as usize],
            );
            t.exits.push((SubId::from_raw(s), LocalId::from_raw(l)));
        }
    }
}

/// The `Drop` of local `l` of sub-body `s` after its last access, its
/// accesses being `t.acc[range]`; an entry local's block is its body's
/// root.
fn place_local(
    b: &Body,
    topo: &Topology,
    t: &mut Tables,
    s: u32,
    l: u32,
    range: std::ops::Range<usize>,
    entry: bool,
) {
    let first = t.acc[range.start].2 as usize;
    if topo.blk[first] == NONE {
        return;
    }
    t.mark_chain(topo, topo.blk[first], topo.pos[first]);
    t.levels.clear();
    let mut common = 0;
    for k in range {
        let x = t.acc[k].2 as usize;
        if topo.blk[x] == NONE {
            continue;
        }
        if let Some(met) = t.meet(topo, topo.blk[x], topo.pos[x]) {
            common = common.max(met.0);
            t.levels.push(met);
        }
    }
    if entry {
        common = u32::try_from(t.chain.len() - 1).expect("depth");
    }
    let (d, at) = t.chain[common as usize];
    let last = t
        .levels
        .iter()
        .filter(|(level, _)| *level == common)
        .map(|(_, p)| *p)
        .fold(at, u32::max);
    t.unmark_chain();
    t.after.push(After {
        blk: d,
        pos: (last + 1).min(block_len(b, d)),
        age: if entry { 0 } else { u32_of(first) },
        word: l | place::BARE_LOCAL,
        syn: statement_syn(b, d, last),
    });
    t.exits.push((SubId::from_raw(s), LocalId::from_raw(l)));
    if !entry {
        t.items.push(Item {
            blk: d,
            what: l | LOCAL_BIT,
            first: 0,
            last,
        });
    }
}

/// Rule 4: the drops each jump needs before it.
fn jumps(b: &mut Body, topo: &Topology, t: &mut Tables, edits: &mut splice::Tables) {
    let n = b.len();
    for it in &t.items {
        t.item_start[it.blk as usize + 1] += 1;
    }
    for k in 0..n {
        t.item_start[k + 1] += t.item_start[k];
    }
    t.fill.copy_from_slice(&t.item_start);
    let blank = Item {
        blk: 0,
        what: 0,
        first: 0,
        last: 0,
    };
    t.sorted.resize(t.items.len(), blank);
    for k in 0..t.items.len() {
        let it = t.items[k];
        t.sorted[t.fill[it.blk as usize] as usize] = it;
        t.fill[it.blk as usize] += 1;
    }
    for j in 0..n {
        let tag = b.tags[j];
        // A cancel exit's values are released by its point's cancel
        // block (`known`).
        if !matches!(tag, Tag::Break | Tag::Continue | Tag::Return | Tag::ToArm)
            || topo.blk[j] == NONE
            || tag == Tag::Return && b.data[j][1] == crate::ir::return_word::CANCELLED
        {
            continue;
        }
        let target = match tag {
            Tag::Break | Tag::Continue => b
                .label_inst
                .get(b.data[j][0] as usize)
                .copied()
                .unwrap_or(NONE),
            _ => NONE,
        };
        let (jb, jp) = (topo.blk[j], topo.pos[j]);
        let (mut blk, mut ps) = (jb, jp);
        loop {
            for k in t.item_start[blk as usize]..t.item_start[blk as usize + 1] {
                let it = t.sorted[k as usize];
                if it.what & LOCAL_BIT != 0 {
                    let l = it.what & !LOCAL_BIT;
                    if tag == Tag::Return || ps > it.last {
                        continue;
                    }
                    let word = l | place::BARE_LOCAL;
                    edits.insert(jb, jp, Tag::Drop, [word, LAST_USE], Ty::VOID, b.syn[j]);
                } else {
                    let v = it.what;
                    if v as usize >= j || ps < it.first || ps > it.last {
                        continue;
                    }
                    let word = value_place(b, v);
                    edits.insert(jb, jp, Tag::Drop, [word, LAST_USE], Ty::VOID, b.syn[j]);
                }
            }
            let owner = topo.owner[blk as usize];
            let done = match tag {
                Tag::Return => false,
                Tag::Break | Tag::Continue => blk == target || owner == target,
                _ => owner != NONE && b.tags[owner as usize] == Tag::Match,
            };
            if done {
                break;
            }
            match topo.up(blk) {
                Some(next) => (blk, ps) = next,
                None => break,
            }
        }
    }
}

/// Rules 5 and 6: an `IsUnique` before each in-place change of a list or
/// map place and before element references not proven read-only; and
/// the same for lists on the path of each read the change goes through,
/// before that read.
fn uniqueness(
    b: &mut Body,
    topo: &Topology,
    cx: &dyn OwnCx,
    t: &mut Tables,
    edits: &mut splice::Tables,
) {
    for i in 0..b.len() {
        if topo.blk[i] == NONE {
            continue;
        }
        let a = b.data[i][0];
        let (blk, pos, syn) = (topo.blk[i], topo.pos[i], b.syn[i]);
        match b.tags[i] {
            Tag::Ref if t.pinned[i] => b.data[i][1] |= crate::ir::ref_word::PINS,
            Tag::Store | Tag::Ref => {
                let pin = b.tags[i] == Tag::Ref;
                let deref = path_lists(b, t, a);
                // A place rooted at a read of a local's or a binding's
                // place, which folding kept (a reference of an open type):
                // its checks name that place, and it reads the place again
                // after them, as a change does.
                let root = b.view(a).value();
                let base = root.and_then(|v| read_place(b, topo, &t.roots, v));
                let readonly = pin
                    && (t.readonly_elements[i]
                        || cx.shared_place(b, a)
                        || base.is_some_and(|w| cx.shared_place(b, w)));
                // The change reads its base's place again here, after what
                // ran since that read (an index call may copy the
                // collection): each list on the base's own path is made
                // unique again first, outermost first, as a push's is.
                if !readonly
                    && let Some(w) = base
                    && w & place::BARE_LOCAL == 0
                {
                    let lists = std::mem::take(&mut t.elems);
                    path_lists(b, t, w);
                    let outer = std::mem::replace(&mut t.elems, lists);
                    for x in outer {
                        let word = prefix(b, w, x);
                        edits.insert(blk, pos, Tag::IsUnique, [word, 0], Ty::VOID, syn);
                    }
                }
                if !readonly {
                    // A compound assignment's check runs before its read
                    // of the element, when nothing between can copy the
                    // list (`compound_read`).
                    let at = match (b.tags[i], base) {
                        (Tag::Store, None) => compound_read(b, topo, cx, i).unwrap_or(pos),
                        _ => pos,
                    };
                    for k in 0..t.elems.len() {
                        let word = match base {
                            Some(w) => graft(b, w, a, t.elems[k]),
                            None => prefix(b, a, t.elems[k]),
                        };
                        edits.insert(blk, at, Tag::IsUnique, [word, 0], Ty::VOID, syn);
                    }
                }
                // Keep the re-rooting that `changes` planned even without
                // a buffer split: its original projected read may already
                // have been dropped, while the temporary's local stays live.
                if let (Some(w), Some(v), false) = (base, root, t.elems.is_empty()) {
                    let w = match w & place::BARE_LOCAL {
                        0 => prefix(b, w, w + 1 + b.extra[w as usize]),
                        _ => w,
                    };
                    let mode = ReadMode::Borrow as u32;
                    let e = edits.insert(blk, pos, Tag::Read, [w, mode], b.ty[v as usize], syn);
                    edits.rewrite(u32_of(i), super::Loc::Extra(a + 2), e);
                }
                // A change through a dereference reaches the referent, not
                // the reads the reference came from.
                if !readonly
                    && !deref
                    && let Some(root) = root
                {
                    through(b, topo, t, edits, root, pin);
                }
            }
            _ => {}
        }
    }
    for k in 0..t.changes.len() {
        own_place(b, topo, t, edits, t.changes[k]);
    }
}

/// The position, in the block of the element `Store` `store`, of the
/// statement that reads the store's own place for its value, as
/// `place[i] op= v` lowers (`expr.assign.compound`): the read, then only
/// reads of values that hold no count and `Prim`s, then the store. The
/// store's `IsUnique`s may run before that read instead: nothing between
/// copies, retains or writes a list, so the buffer each check leaves is
/// still its place's own at the store, and making a buffer unique earlier
/// only copies it, which changes no value the program sees. No read
/// between may start from a value made before the read, which a check
/// could leave reading a buffer it replaced. The read then reads the
/// buffer the store writes, and the bounds proofs see one place read and
/// written with no check between, as Swift hoists the
/// `isUniquelyReferenced` check of a `modify` accessor above its read.
/// A read through a list temporary, `[%l [%j]]` (a list in a struct in a
/// list), is left alone: the temporary's later uses are not known here.
/// The walk stops at any other instruction, a store among them, so the
/// walks of a block's stores cover disjoint runs: O(n) for a body.
fn compound_read(b: &Body, topo: &Topology, cx: &dyn OwnCx, store: usize) -> Option<u32> {
    let blk = topo.blk[store];
    let stmts = b.record(b.data[blk as usize][0]);
    let end = topo.pos[store] as usize;
    let want = b.decode_place(b.data[store][0])?;
    let start = (0..end).rev().find_map(|k| {
        let x = stmts[k] as usize;
        match b.tags[x] {
            Tag::Read if b.decode_place(b.data[x][0]).as_ref() == Some(&want) => Some(Some(k)),
            Tag::Read if !cx.counted(b.ty[x]) => None,
            Tag::Prim => None,
            _ => Some(None),
        }
    })??;
    // A read from a value made before `start`, in this block or another.
    let early = stmts[start..end].iter().any(|&x| {
        b.tags[x as usize] == Tag::Read
            && b.decode_place(b.data[x as usize][0])
                .is_some_and(|p| match p.root {
                    crate::ir::PlaceRoot::Value(v) => v.as_inst().is_none_or(|r| {
                        let r = r.0 as usize;
                        r >= topo.blk.len() || topo.blk[r] != blk || (topo.pos[r] as usize) < start
                    }),
                    _ => false,
                })
    });
    (!early).then(|| u32_of(start))
}

/// Marks each `for x in &xs` loop's element reference whose buffer
/// stays live for the loop (#1399 9k): a `&` of an element of a read made
/// before the loop, of a place rooted at a local no closure shares, where
/// nothing in the loop stores or takes a `&mut` through that local. The
/// read keeps the buffer live before the loop through its end. Where
/// another alias may change it, ownership keeps a copy, so a write to the
/// list copies the buffer rather than changing it, and the loop needs no
/// `IsUnique` per round. A store through the loop's own place keeps the
/// per-round check, so the loop sees what it stores.
///
/// Batches the stable-reference proof without scanning each loop per reference.
/// Loop enter/exit events give exact ancestry intervals. A second event
/// walk compares each candidate's root-write counter at entry and exit:
/// the difference includes precisely that loop and its nested loops.
/// Each instruction, loop edge, write and candidate is visited a constant
/// number of times; each shared projection record is walked once. Both
/// event walks use explicit storage, never native recursion.
pub(super) fn pinned_elements(b: &Body, topo: &Topology, out: &mut Vec<bool>) {
    use crate::ir::ref_word;
    let n = b.len();
    fill(out, n, false);
    let mut loops = Vec::new();
    for i in 0..n {
        super::flow::charge(1);
        if b.tags[i] == Tag::Loop {
            loops.push(u32_of(i));
        }
    }
    if loops.is_empty() || !b.tags.contains(&Tag::Ref) {
        return;
    }
    let roots = b.read_roots();
    let (mut child, mut next) = (vec![NONE; n], vec![NONE; n]);
    let mut stack = Vec::new();
    for &l in &loops {
        super::flow::charge(1);
        let parent = topo.loop_of[l as usize];
        if parent == NONE {
            stack.push((l, true));
        } else {
            next[l as usize] = child[parent as usize];
            child[parent as usize] = l;
        }
    }
    let (mut enter, mut exit) = (vec![0; n], vec![0; n]);
    let (mut events, mut clock) = (Vec::new(), 0u32);
    while let Some((l, entering)) = stack.pop() {
        super::flow::charge(1);
        events.push((l, entering));
        if entering {
            enter[l as usize] = clock;
            clock += 1;
            stack.push((l, false));
            let mut c = child[l as usize];
            while c != NONE {
                super::flow::charge(1);
                stack.push((c, true));
                c = next[c as usize];
            }
        } else {
            exit[l as usize] = clock;
        }
    }
    let inside = |i: usize, l: u32| {
        let inner = topo.loop_of[i];
        inner != NONE
            && enter[l as usize] <= enter[inner as usize]
            && enter[inner as usize] < exit[l as usize]
    };
    let (mut first_query, mut first_write) = (vec![NONE; n], vec![NONE; n]);
    // A place record can be shared by many references. Walk its projections
    // once, so shared deep paths do not multiply work by reference count.
    let mut paths = vec![0u8; b.extra.len()];
    let mut queries = Vec::new();
    let mut writes = Vec::new();
    for i in 0..n {
        super::flow::charge(1);
        let l = topo.loop_of[i];
        if l == NONE {
            continue;
        }
        let [a, w] = b.data[i];
        if (b.tags[i] == Tag::Store || b.tags[i] == Tag::Ref && w & ref_word::MUT != 0)
            && let Some(root) = b.root_local(&roots, a)
        {
            writes.push((root, first_write[l as usize]));
            first_write[l as usize] = u32_of(writes.len() - 1);
        }
        if b.tags[i] != Tag::Ref || w & ref_word::MUT != 0 {
            continue;
        }
        let Some(v) = b.view(a).value() else {
            continue;
        };
        let vi = v as usize;
        if b.tags[vi] != Tag::Read || topo.blk[vi] == NONE || inside(vi, l) {
            continue;
        }
        if paths[a as usize] == 0 {
            super::flow::charge(1);
            paths[a as usize] = if has_elem(b, a) && b.view(a).kinds(b).0 == 0 {
                2
            } else {
                1
            };
        }
        if paths[a as usize] != 2 {
            continue;
        }
        let Some(root) = b.root_local(&roots, b.data[vi][0]) else {
            continue;
        };
        if b.local_flags[root as usize] & (local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED)
            != 0
        {
            continue;
        }
        queries.push((u32_of(i), root, 0, first_query[l as usize]));
        first_query[l as usize] = u32_of(queries.len() - 1);
    }
    let mut counts = vec![0u32; b.local_ty.len()];
    for (l, entering) in events {
        super::flow::charge(1);
        let mut q = first_query[l as usize];
        while q != NONE {
            super::flow::charge(1);
            let (i, root, before, next) = &mut queries[q as usize];
            if entering {
                *before = counts[*root as usize];
            } else {
                out[*i as usize] = *before == counts[*root as usize];
            }
            q = *next;
        }
        if entering {
            let mut w = first_write[l as usize];
            while w != NONE {
                super::flow::charge(1);
                let (root, next) = writes[w as usize];
                counts[root as usize] += 1;
                w = next;
            }
        }
    }
}

type Change = (u32, u32, u32, Option<bool>);

/// The collection changes of instruction `i` into `t.changes`, as
/// (change, `extra` word, operand, quiet): a push's list, a map store's
/// or removal's map. Quiet is `None` for an operand that reads no place
/// rooted at a local or a top-level binding, directly or through the
/// reads of values, and else whether it reads it directly, right before
/// the change: then the read is the change's `borrow` operand, and else
/// the change reads the place again. A change whose operand
/// reads a place is an access of the local the place is rooted at, if
/// any, and an operand read again at the change owns nothing; its map
/// value steps look their entries up again there, with their keys
/// ([`Tables::relook`]).
fn changes(b: &Body, topo: &Topology, t: &mut Tables, i: usize) {
    if topo.blk[i] == NONE {
        return;
    }
    // The read a store's or a reference's place is rooted at, which
    // [`uniqueness`] replaces with a new `borrow` read, no longer needs a
    // count at the change: it's dropped after its last other use.
    if let Some(v) = rerooted_read(b, &t.roots, &t.pinned, i)
        && t.reread[v as usize] == NONE
    {
        t.reread[v as usize] = u32_of(i);
    }
    // A store or a reference through a read of a local's place names
    // that place in its checks ([`uniqueness`]): an access of the local.
    if matches!(b.tags[i], Tag::Store | Tag::Ref)
        && let Some(l) = b
            .view(b.data[i][0])
            .value()
            .and_then(|v| read_root(&t.roots, v))
            .filter(|&l| l != NONE)
    {
        t.acc.push((topo.sub[i], l, u32_of(i)));
    }
    for (at, v) in super::changed(b, i) {
        let Some(r) = Ref(v).as_inst().map(|r| r.0 as usize) else {
            continue;
        };
        // `NONE` for a place rooted at a top-level binding, which has no
        // local access to record.
        let root = (b.tags[r] == Tag::Read && topo.blk[r] != NONE)
            .then(|| named_root(b, b.data[r][0]))
            .flatten();
        // An operand through reads of a local's place, which folding kept,
        // names that place and reads it again, as one rooted there does.
        let chained = root.is_none().then(|| read_root(&t.roots, v)).flatten();
        let once = t.start[r + 1] - t.start[r] == 1;
        // A read right before its change is the change's operand; one with
        // an argument between is read again, after the drops the argument
        // ends, so that no write stands between the operand's borrow and
        // the change.
        let still = once && topo.blk[r] == topo.blk[i] && topo.pos[i] == topo.pos[r] + 1;
        let kind = root
            .or(chained)
            .is_some()
            .then_some(still && chained.is_none());
        // A read used again keeps its count; the change's use moves on,
        // and a read only the change uses is a borrow: the change replaces
        // the place's buffer, which no other count may hold.
        t.tracked[r] &= kind.is_none() || !once;
        t.changes.push((u32_of(i), at, v, kind));
        if let Some(l) = root.or(chained).filter(|&l| l != NONE) {
            t.acc.push((topo.sub[i], l, u32_of(i)));
        }
        if kind == Some(false) {
            t.reread[r] = u32_of(i);
            // The keys of the map value steps of every read on the way, and
            // the value a chain from another value starts at (a reference
            // a call returned), live to the change, which reads again.
            let mut x = v;
            while b.tags[x as usize] == Tag::Read {
                path_lists(b, t, b.data[x as usize][0]);
                for k in 0..t.elems.len() {
                    if let Some(e) = entry(b, b.extra[t.elems[k] as usize + 1]) {
                        t.relook.push((b.record(b.data[e][1])[1], u32_of(i)));
                    }
                }
                let Some(u) = b.view(b.data[x as usize][0]).value() else {
                    break;
                };
                x = u;
            }
            if b.tags[x as usize] != Tag::Read {
                t.relook.push((x, u32_of(i)));
            }
        }
    }
}

/// The read that the place of `Store` or `Ref` `i` is rooted at, when
/// [`uniqueness`] roots the place at a new `borrow` read instead: the
/// read's chain starts at a place ([`read_place`]), and the place has an
/// element step, which gets an `IsUnique`.
fn rerooted_read(b: &Body, roots: &[u32], pinned: &[bool], i: usize) -> Option<u32> {
    if !matches!(b.tags[i], Tag::Store | Tag::Ref) || pinned[i] {
        return None;
    }
    let a = b.data[i][0];
    let v = b.view(a).value()?;
    (b.tags[v as usize] == Tag::Read && read_root(roots, v).is_some() && has_elem(b, a))
        .then_some(v)
}

/// Whether the place at `word` has an element projection.
fn has_elem(b: &Body, word: u32) -> bool {
    let PlaceView {
        from: mut x, to, ..
    } = b.view(word);
    while x < to {
        match b.extra[x as usize] & place::PROJ_KIND {
            place::PROJ_ELEM => return true,
            _ => x += 1,
        }
    }
    false
}

/// Rule 5 for a collection change ([`changes`]). An operand read from a
/// place is not made unique itself: the `IsUnique` names the place, and
/// the change reads the place after it, so a buffer the check or the
/// change replaces can be stored back there (`docs/compiler/tir-v2.md`,
/// "Settling the biggest risk"). A quiet operand is that read, after the
/// `IsUnique`s; any other only evaluates the receiver, first, and the
/// change takes a new `borrow` read, after `IsUnique`s that stand right
/// before it. Since a write between may grow a map on the path, and
/// growth renumbers entries, that read's map value steps take new
/// `MapEntry`s, each after its map's `IsUnique`.
fn own_place(b: &mut Body, topo: &Topology, t: &mut Tables, edits: &mut splice::Tables, c: Change) {
    let (i, r, quiet) = (c.0 as usize, c.2 as usize, c.3);
    let s = if quiet == Some(true) { r } else { i };
    let (blk, pos, syn, word) = (topo.blk[s], topo.pos[s], b.syn[s], b.data[r][0]);
    if quiet.is_none() {
        through(b, topo, t, edits, c.2, false);
        let word = read_place(b, topo, &t.roots, c.2).unwrap_or_else(|| value_place(b, c.2));
        edits.insert(blk, pos, Tag::IsUnique, [word, 0], Ty::VOID, syn);
        return;
    }
    let whole = |b: &mut Body, word: u32| match word & place::BARE_LOCAL {
        0 => prefix(b, word, word + 1 + b.extra[word as usize]),
        _ => word,
    };
    let (n, mode) = (u32_of(b.len()), ReadMode::Borrow as u32);
    // The re-read's own place, whose entries the new lookups replace,
    // rooted where its reads start.
    let word = match (quiet, read_place(b, topo, &t.roots, c.2)) {
        (Some(false), Some(w)) if b.view(word).value().is_some() => w,
        (Some(false), _) => whole(b, word),
        _ => word,
    };
    path_lists(b, t, word);
    for k in 0..t.elems.len() {
        let x = t.elems[k] as usize + 1;
        let p = prefix(b, word, t.elems[k]);
        edits.insert(blk, pos, Tag::IsUnique, [p, 0], Ty::VOID, syn);
        if let Some(e) = entry(b, b.extra[x]).filter(|_| quiet == Some(false)) {
            let [map, key] = [b.record(b.data[e][1])[0], b.record(b.data[e][1])[1]];
            let m = edits.insert(blk, pos, Tag::Read, [p, mode], b.ty[map as usize], syn);
            let rec = u32_of(b.extra.len());
            b.extra.extend([2, n + m, key]);
            let data = [IntrinsicOp::MapEntry as u32, rec];
            b.extra[x] = n + edits.insert(blk, pos, Tag::Intrinsic, data, b.ty[e], syn);
        }
    }
    let p = whole(b, word);
    edits.insert(blk, pos, Tag::IsUnique, [p, 0], Ty::VOID, syn);
    if quiet.is_some() {
        b.data[r][1] = mode;
    }
    if quiet == Some(false) {
        let e = edits.insert(blk, pos, Tag::Read, [word, mode], b.ty[r], syn);
        edits.rewrite(c.0, super::Loc::Extra(c.1), e);
        // The receiver's read, which only the change used and which checks
        // no index, has nothing left to do.
        let elem =
            |p: crate::ir::Place| p.proj.iter().any(|s| matches!(s, crate::ir::Proj::Elem(_)));
        if t.start[r + 1] - t.start[r] == 1
            && b.decode_place(b.data[r][0]).is_some_and(|p| !elem(p))
        {
            edits.remove(c.2);
        }
    }
}

/// Whether the place at `word` goes into memory: through an element or
/// a dereference.
fn in_memory(b: &Body, word: u32) -> bool {
    b.view(word).kinds(b) != (0, false)
}

/// [`read_roots`]' marks for a `None` of [`read_root`]: a value's own
/// parts, and a chain from another value that has not gone into memory.
const PARTS: u32 = NONE - 1;
const OPEN: u32 = NONE - 2;

/// The local the chain of reads ending at value `v` starts at, through
/// the reads of values; `Some(NONE)` for a top-level binding, or for a
/// chain from another value that goes into memory on the way (a list
/// behind a reference a call returned). `None` for a value's own parts.
fn read_root(roots: &[u32], v: u32) -> Option<u32> {
    let r = roots[v as usize];
    (r < OPEN || r == NONE).then_some(r)
}

/// [`read_root`] of every instruction, in one pass in instruction order:
/// the verifier defines a place's root value first, so each read extends
/// its producer's answer. O(instructions), with no cap on a chain.
fn read_roots(b: &Body, topo: &Topology, roots: &mut Vec<u32>) {
    fill(roots, b.len(), OPEN);
    for v in 0..b.len() {
        if b.tags[v] != Tag::Read || topo.blk[v] == NONE {
            continue;
        }
        let w = b.data[v][0];
        roots[v] = match (named_root(b, w), b.view(w).value()) {
            (Some(l), _) => l,
            (None, None) => PARTS,
            (None, Some(u)) if roots[u as usize] == OPEN && in_memory(b, w) => NONE,
            (None, Some(u)) => roots[u as usize],
        };
    }
}

/// The place read `v` reads, rooted where its chain of reads starts
/// ([`read_root`]): `[*%0]` after `%0 = Read [$0]` is `[$0 *]`. One walk
/// down the chain, then each read's steps grafted on from the bottom up.
fn read_place(b: &mut Body, topo: &Topology, roots: &[u32], v: u32) -> Option<u32> {
    let (mut chain, mut next) = (Vec::new(), Some(v));
    while let Some(u) =
        next.filter(|&u| b.tags[u as usize] == Tag::Read && topo.blk[u as usize] != NONE)
    {
        let w = b.data[u as usize][0];
        chain.push((u, w));
        next = named_root(b, w)
            .is_none()
            .then(|| b.view(w).value())
            .flatten();
    }
    let mut base = chain
        .last()
        .filter(|&&(_, w)| named_root(b, w).is_some())
        .map(|&(_, w)| w);
    chain.truncate(chain.len() - usize::from(base.is_some()));
    for &(u, w) in chain.iter().rev() {
        base = match base {
            Some(base) => Some(graft(b, base, w, w + 1 + b.extra[w as usize])),
            // A chain from another value names a place once it goes into
            // memory.
            None => read_root(roots, u).map(|_| w),
        };
    }
    base
}

/// A new place record: the place at `base` followed by the steps of the
/// place at `word`, which is rooted at a value, up to `extra` position
/// `end`.
fn graft(b: &mut Body, base: u32, word: u32, end: u32) -> u32 {
    let at = u32_of(b.extra.len());
    let from = word + 3;
    if base & place::BARE_LOCAL != 0 {
        b.extra
            .extend([2 + end - from, place::ROOT_LOCAL, base & !place::BARE_LOCAL]);
    } else {
        let n = b.extra[base as usize];
        b.extra.push(n + end - from);
        b.extra
            .extend_from_within(base as usize + 1..(base + 1 + n) as usize);
    }
    b.extra.extend_from_within(from as usize..end as usize);
    at
}

/// The `MapEntry` instruction an element step's index is, if any: the
/// step is a map value's.
pub(super) fn entry(b: &Body, ix: u32) -> Option<usize> {
    let e = Ref(ix).as_inst()?.0 as usize;
    (e < b.len()
        && b.tags[e] == Tag::Intrinsic
        && IntrinsicOp::from_u32(b.data[e][0]) == Some(IntrinsicOp::MapEntry))
    .then_some(e)
}

/// The reads a change through value `v` goes through, from `v` back to
/// a read of a local, a global, a dereference or no read at all: for each,
/// an `IsUnique` of every list on its path,
/// outermost first, before the read. A coercion passes its value on, and
/// a read of a field of a value goes on to that value.
fn through(
    b: &mut Body,
    topo: &Topology,
    t: &mut Tables,
    edits: &mut splice::Tables,
    v: u32,
    pin: bool,
) {
    let mut cur = v;
    for _ in 0..64 {
        let Some(at) = Ref(cur).as_inst() else {
            return;
        };
        let i = at.0 as usize;
        match b.tags[i] {
            Tag::Coerce if b.row_adaptation(i).is_none() => cur = b.data[i][0],
            Tag::Read if topo.blk[i] != NONE => {
                let word = b.data[i][0];
                let deref = path_lists(b, t, word);
                let need = if pin { 3 } else { 1 };
                let done = t.walked[i];
                if done & need != need {
                    let (blk, pos, syn) = (topo.blk[i], topo.pos[i], b.syn[i]);
                    let base = b
                        .view(word)
                        .value()
                        .and_then(|u| read_place(b, topo, &t.roots, u));
                    for k in 0..t.elems.len() {
                        let place = match base {
                            Some(w) => graft(b, w, word, t.elems[k]),
                            None => prefix(b, word, t.elems[k]),
                        };
                        if done & 1 == 0 {
                            edits.insert(blk, pos, Tag::IsUnique, [place, 0], Ty::VOID, syn);
                        }
                    }
                    t.walked[i] = done | need;
                }
                match b.view(word).value() {
                    Some(root) if !deref => cur = root,
                    _ => return,
                }
            }
            _ => return,
        }
    }
}

/// The `extra` positions of the element projections of the place at
/// `word`, outermost first, into `t.elems`. Whether the place has a
/// dereference.
fn path_lists(b: &Body, t: &mut Tables, word: u32) -> bool {
    t.elems.clear();
    let PlaceView {
        from: mut x, to, ..
    } = b.view(word);
    let mut deref = false;
    while x < to {
        match b.extra[x as usize] & place::PROJ_KIND {
            place::PROJ_ELEM => {
                t.elems.push(x);
                x += 2;
            }
            place::PROJ_DEREF => {
                deref = true;
                x += 1;
            }
            _ => x += 1,
        }
    }
    deref
}

/// A place of the root and the projections of the place at `word` before
/// the projection word at `end`: the list an element projection indexes.
pub(super) fn prefix(b: &mut Body, word: u32, end: u32) -> u32 {
    let rec = word + 1;
    let p = b.view(word);
    if let Root::Local(l) = p.root
        && end == p.from
    {
        return l | place::BARE_LOCAL;
    }
    let at = u32_of(b.extra.len());
    b.extra.push(end - rec);
    b.extra.extend_from_within(rec as usize..end as usize);
    at
}

#[cfg(test)]
mod pin_tests {
    use super::*;
    use crate::ir::{BodyKind, Place, PlaceRoot, Proj, TirBuilder, ref_word};
    use hd_base::{DefId, Symbol};

    /// The previous insertion predicate, kept only as a differential oracle.
    fn previous(b: &Body, topo: &Topology, i: usize) -> bool {
        let inside = |i: usize, l: u32| {
            let mut parent = topo.loop_of[i];
            while parent != NONE {
                if parent == l {
                    return true;
                }
                parent = topo.loop_of[parent as usize];
            }
            false
        };
        let l = topo.loop_of[i];
        let [a, flags] = b.data[i];
        let Some(v) = b.view(a).value() else {
            return false;
        };
        let vi = v as usize;
        if l == NONE
            || flags & ref_word::MUT != 0
            || b.tags[vi] != Tag::Read
            || topo.blk[vi] == NONE
            || inside(vi, l)
            || !has_elem(b, a)
            || b.view(a).kinds(b).0 != 0
        {
            return false;
        }
        let roots = b.read_roots();
        let Some(root) = b.root_local(&roots, b.data[vi][0]) else {
            return false;
        };
        if b.local_flags[root as usize] & (local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED)
            != 0
        {
            return false;
        }
        !(0..b.len()).any(|j| {
            (b.tags[j] == Tag::Store || b.tags[j] == Tag::Ref && b.data[j][1] & ref_word::MUT != 0)
                && inside(j, l)
                && b.root_local(&roots, b.data[j][0]) == Some(root)
        })
    }

    #[derive(Clone, Copy, Default)]
    struct Case {
        captured: u16,
        mutable: bool,
        deref: bool,
        inside_read: bool,
        write_depth: Option<usize>,
        aliases: usize,
    }

    fn fixture(width: usize, depth: usize, case: Case) -> Result<Body, String> {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let syn = NodeIdx::NONE;
        let root = b.open_block();
        let local = b.local(
            Ty::STRING,
            Symbol::from_raw(1),
            local_flags::PARAM | case.captured,
            syn,
        );
        let mut base = b.get(local, Ty::STRING, syn);
        for _ in 0..case.aliases {
            let p = b.place(&Place {
                root: PlaceRoot::Value(base),
                proj: vec![],
            });
            base = b.emit(Tag::Read, p, ReadMode::Use as u32, Ty::STRING, syn);
        }
        let index = b.const_value(Ty::I32, 0);
        // A writing tree followed by its clean sibling also checks that
        // cumulative counters never attribute a sibling's writes to a loop.
        for sibling in 0..2 {
            let mut blocks = Vec::new();
            for level in 0..depth {
                let label = b.open_loop();
                let block = b.open_block();
                let read = if case.inside_read {
                    b.get(local, Ty::STRING, syn)
                } else {
                    base
                };
                let mut path = Vec::new();
                if case.deref {
                    path.push(Proj::Deref);
                }
                path.push(Proj::Elem(index));
                let p = b.place(&Place {
                    root: PlaceRoot::Value(read),
                    proj: path,
                });
                for _ in 0..width {
                    let flags = ref_word::LOCAL | if case.mutable { ref_word::MUT } else { 0 };
                    b.emit(Tag::Ref, p, flags, Ty::I32, syn);
                }
                if sibling == 0 && case.write_depth == Some(level) {
                    b.set(local, base, syn);
                }
                blocks.push((label, block));
            }
            while let Some((label, block)) = blocks.pop() {
                b.emit(Tag::Break, label.0.raw(), NONE, Ty::NEVER, syn);
                let body = b.close_block(block, None, Ty::VOID, syn);
                b.close_loop(label, body, Ty::VOID, syn);
            }
        }
        let root = b.close_block(root, None, Ty::VOID, syn);
        b.finish(root, &[]).map_err(|errors| format!("{errors:?}"))
    }

    /// A chain of reads deeper than any old walker's cap (#2694): every
    /// consumer finds the one root, and `read_place` walks it without
    /// recursing, at a depth native recursion could not reach.
    #[test]
    fn read_chains_have_one_root_at_any_depth() -> Result<(), String> {
        for aliases in [100, 100_000] {
            let mut b = fixture(
                1,
                1,
                Case {
                    aliases,
                    ..Case::default()
                },
            )?;
            let (topo, shared, mut roots) = (Topology::new(&b), b.read_roots(), Vec::new());
            read_roots(&b, &topo, &mut roots);
            for i in 0..b.len() {
                let rooted = match b.tags[i] {
                    Tag::Read => {
                        shared[i] == Root::Local(0) && read_root(&roots, u32_of(i)) == Some(0)
                    }
                    Tag::Ref => b.root_local(&shared, b.data[i][0]) == Some(0),
                    _ => true,
                };
                assert!(rooted, "%{i}");
            }
            let last = b
                .tags
                .iter()
                .rposition(|&t| t == Tag::Read)
                .expect("a read");
            let word = read_place(&mut b, &topo, &roots, u32_of(last));
            assert_eq!(word.map(|w| b.view(w).local()), Some(Some(0)));
        }
        Ok(())
    }

    #[test]
    fn batched_pin_proof_matches_insertion_for_nested_and_sibling_loops() -> Result<(), String> {
        for captured in [0, local_flags::CAPTURED, local_flags::CAPTURED_ASSIGNED] {
            for mutable in [false, true] {
                for deref in [false, true] {
                    for inside_read in [false, true] {
                        for write_depth in [None, Some(0), Some(2)] {
                            for aliases in [0, 2, 64] {
                                let b = fixture(
                                    2,
                                    3,
                                    Case {
                                        captured,
                                        mutable,
                                        deref,
                                        inside_read,
                                        write_depth,
                                        aliases,
                                    },
                                )?;
                                let topo = Topology::new(&b);
                                let mut actual = Vec::new();
                                pinned_elements(&b, &topo, &mut actual);
                                for i in (0..b.len()).filter(|&i| b.tags[i] == Tag::Ref) {
                                    assert_eq!(actual[i], previous(&b, &topo, i), "reference %{i}");
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn pin_proof_work_is_linear_in_width_and_depth() -> Result<(), String> {
        for (width, depth) in [(1_000, 1), (1_000, 20), (20, 1_000)] {
            let b = fixture(
                width,
                depth,
                Case {
                    write_depth: Some(depth - 1),
                    ..Case::default()
                },
            )?;
            let topo = Topology::new(&b);
            let mut actual = Vec::new();
            let ((), work) = super::super::flow::work::measure(|| {
                pinned_elements(&b, &topo, &mut actual);
            });
            assert_eq!(actual.iter().filter(|&&x| x).count(), width * depth);
            assert!(
                work <= 8 * b.len(),
                "{work} visits for {} instructions",
                b.len()
            );
            println!(
                "pin proof width={width} depth={depth}: {work} visits / {} instructions",
                b.len()
            );
        }
        Ok(())
    }
}
