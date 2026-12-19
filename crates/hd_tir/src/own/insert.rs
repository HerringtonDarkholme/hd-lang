//! Insertion (`docs/compiler/tir-v2.md`, "Insertion"): the naive, correct
//! ownership of `crates/hd_wasm/DESIGN.md` §23.16 with releases at
//! last use (§23.20), made explicit.
//!
//! 1. **Modes.** Each read keeps its mark (invariant 26); a read through
//!    a pointer (`[ptr %p]`) is a `move`: it takes the heap's count. A
//!    `move` that owns nothing to move, of a value copied as bits or one
//!    no use takes, reads as a `copy`.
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
//!    every use of a value or a local that may point into it (`frame`),
//!    and a local's accesses each store or reference through a read of
//!    its place. Parameters and captures live in their sub-body's root
//!    block. Every owned local is in its sub-body's exit
//!    set.
//! 4. **Jumps.** A `Break`, `Continue` or `ToArm` gets a `Drop` before it
//!    of each value and local whose home it leaves while it may still hold
//!    a count; a `Return` of each such value (the exit set drops the
//!    locals).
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
use super::{Loc, Operand, OwnCx, OwnScratch, Role, fill, splice, takes_counts, tracked};
use crate::ir::{Body, NONE, ReadMode, Ref, Root, Tag, Topology, local_flags, place, u32_of};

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
    /// Per instruction: the value whose lent uses it joined, the last
    /// time one did, or `NONE`.
    lent_by: Vec<u32>,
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
    /// Per read: the `Match` it is the scrutinee of, when its value is not
    /// copied and it reads behind a dereference, or `NONE` ([`decides`]).
    decides: Vec<u32>,
    /// Per instruction: [`read_root`]'s answer, built once ([`read_roots`]).
    roots: Vec<u32>,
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
        fill(&mut self.decides, n, NONE);
        fill(&mut self.lent_by, n, NONE);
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
            Tag::Drop | Tag::FlagSet | Tag::FlagClear => {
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
    super::frame::Query::Insertion.run(b, topo, cx, &mut scratch.frame, |i, l, _, _| {
        t.acc.push((topo.sub[i as usize], l, i));
    });
    // A lent cold frame's awaits access the locals it refers to (#1355).
    super::lent::run(b, topo, cx, |i, l| t.acc.push((topo.sub[i as usize], l, i)));
    // Where each local lives, from the frame marks just set.
    let framed = super::frame::runs_framed(b, topo, cx);
    super::storage::run(b, topo, cx, framed);
    for i in 0..n {
        t.tracked[i] = tracked(b, cx, i);
    }
    collect_uses(b, t);
    decides(b, cx, &mut t.decides);
    read_roots(b, topo, &mut t.roots);
    let mut ops = Vec::new();
    for i in 0..n {
        rooted_access(b, topo, t, i);
        lent_access(b, topo, t, i, &mut ops);
    }
    values(b, topo, cx, t, edits)?;
    locals(b, topo, cx, t, edits);
    after_drops(t, edits);
    jumps(b, topo, t, edits);
    super::storage::boxes(b, topo, edits);
    for i in 0..n {
        if b.tags[i] != Tag::Read {
            continue;
        }
        if b.data[i][1] == ReadMode::Move as u32
            && b.ptr_target(i).is_none()
            && (cx.copies(b.ty[i]) == super::Tri::Yes
                || t.tracked[i]
                    && !(t.start[i]..t.start[i + 1]).any(|k| {
                        let (u, op) = t.uses[k as usize];
                        takes_counts(b, cx, u as usize, &op, tail_owner(topo, u, &op))
                    }))
        {
            // The checker's `move` (#3095) of a value the passes copy as
            // bits, a `&mut T` or an instance's scalar, owns nothing to
            // move. One whose value no use takes, as an argument a callee
            // borrows (`Pass::Lent`), is lent by the convention, as Swift
            // passes an owned value to a guaranteed parameter: its place
            // keeps it, and the read copies until the passes lend it.
            b.data[i][1] = ReadMode::Copy as u32;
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

/// Per read: the `Match` whose scrutinee it is, when no instance copies its
/// value and its place goes behind a dereference: `derive` borrows such a
/// read when only the decision uses it, so what its place is rooted at
/// must live through the match. Cost: O(instructions).
fn decides(b: &Body, cx: &dyn OwnCx, out: &mut [u32]) {
    for m in 0..b.len() {
        if b.tags[m] != Tag::Match {
            continue;
        }
        let Some(r) = Ref(b.data[m][0]).as_inst().map(|r| r.0 as usize) else {
            continue;
        };
        if b.tags[r] == Tag::Read
            && b.view(b.data[r][0]).derefs(b) > 0
            && cx.copies(b.ty[r]) != super::Tri::Yes
        {
            out[r] = u32_of(m);
        }
    }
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
    // Rule 7 for values: a raw use of an address a call made from a
    // value's own memory uses that value (`frame::viewed_values`).
    let mut viewed = Vec::new();
    super::frame::viewed_values(b, cx, |v, i| viewed.push((v, i)));
    viewed.sort_stable();
    viewed.dedup();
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
        // (`ref.convert.lend`) uses it until the reference's own last use,
        // and so does each reference made through one that does: a call's
        // result that points into it (`ref.dep.call`) and a reference to a
        // place behind that result (`[*%r]`), at any depth.
        let mut lent = std::mem::take(&mut t.lent);
        lent.clear();
        lent.extend(lo..hi);
        t.lent_by[v] = u32_of(v);
        let mut x = 0;
        let mut through = Vec::new();
        while x < lent.len() {
            let (u, _) = t.uses[lent[x]];
            if t.tracked[u as usize] && (u as usize) < b.len() && t.lent_by[u as usize] != u32_of(v)
            {
                lent_through(b, cx, u as usize, &mut through);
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
                if awaited || through.iter().any(|&w| t.lent_by[w as usize] == u32_of(v)) {
                    t.lent_by[u as usize] = u32_of(v);
                    lent.extend(ulo..uhi);
                }
            }
            x += 1;
        }
        for &k in &lent {
            let (u, op) = t.uses[k];
            match at(b, topo, u, &op).and_then(|(blk, pos)| t.meet(topo, blk, pos)) {
                Some(met) => {
                    home = home.max(met.0);
                    t.levels.push(met);
                }
                None => stray = Some(u),
            }
        }
        // A match that decides through a value read behind this one's
        // reference borrows that read (`derive`): the reference lives
        // through the match.
        for &k in &lent {
            let m = t.decides[t.uses[k].0 as usize];
            if m != NONE
                && let Some(met) = t.meet(topo, topo.blk[m as usize], topo.pos[m as usize])
            {
                home = home.max(met.0);
                t.levels.push(met);
            }
        }
        let from = viewed.partition_point(|&(x, _)| (x as usize) < v);
        for &(_, i) in viewed[from..].iter().take_while(|&&(x, _)| x as usize == v) {
            let i = i as usize;
            if topo.blk[i] != NONE
                && let Some(met) = t.meet(topo, topo.blk[i], topo.pos[i])
            {
                home = home.max(met.0);
                t.levels.push(met);
            }
        }
        t.lent = lent;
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
            if direct && takes_counts(b, cx, u as usize, &op, tail_owner(topo, u, &op)) {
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
            let consumed = takes_counts(b, cx, u as usize, &op, tail_owner(topo, u, &op));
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

/// The values instruction `i`'s own value may point through
/// ([`super::lent_values`]), and for a `Ref` to a place rooted at a value
/// (`[*%r .k]`), that value: the reference points into what `%r` holds or
/// refers to.
fn lent_through(b: &Body, cx: &dyn OwnCx, i: usize, out: &mut Vec<u32>) {
    super::lent_values(b, cx, i, out);
    if b.tags[i] == Tag::Ref
        && let crate::ir::Root::Value(r) = b.view(b.data[i][0]).root
    {
        out.push(r);
    }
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
    // A binding local, all of which a `Store` of a `borrow` value fills,
    // holds what it lends and owns nothing, as the owned verifier reads
    // it (`binding_locals`).
    // So does a default closure's view of an earlier parameter, which its
    // call lends (`fn.default.earlier-borrows`).
    let mut bound: Vec<bool> = b
        .local_flags
        .iter()
        .map(|&f| {
            f & (local_flags::PARAM | local_flags::VIEW) == local_flags::PARAM | local_flags::VIEW
        })
        .collect();
    for i in 0..n {
        if b.tags[i] == Tag::Store
            && b.loan_value(b.data[i][1]).is_some()
            && let Some(l) = b
                .view(b.data[i][0])
                .local()
                .filter(|_| b.view(b.data[i][0]).whole())
        {
            bound[l as usize] = true;
        }
    }
    let owned = |b: &Body, t: &Tables, l: u32| {
        !bound[l as usize] && (t.celled[l as usize] || cx.counted(b.local_ty[l as usize]))
    };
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

/// A store or a reference through a read of a local's place, `i`: an
/// access of that local.
fn rooted_access(b: &Body, topo: &Topology, t: &mut Tables, i: usize) {
    if topo.blk[i] != NONE
        && matches!(b.tags[i], Tag::Store | Tag::Ref)
        && let Some(l) = b
            .view(b.data[i][0])
            .value()
            .and_then(|v| read_root(&t.roots, v))
            .filter(|&l| l != NONE)
    {
        t.acc.push((topo.sub[i], l, u32_of(i)));
    }
}

/// A use `i` of a `borrow` read's value, which lends its place and owns
/// nothing (#3095): an access of the local the read's chain starts at,
/// so that local's `Drop` follows the value's last use, as rustc drops a
/// local after its last borrow ends.
fn lent_access(b: &Body, topo: &Topology, t: &mut Tables, i: usize, ops: &mut Vec<Operand>) {
    if topo.blk[i] == NONE {
        return;
    }
    super::operands(b, i, ops);
    for op in ops.iter() {
        let v = op.value as usize;
        if b.tags[v] == Tag::Read
            && b.data[v][1] == ReadMode::Borrow as u32
            && let Some(l) = read_root(&t.roots, op.value).filter(|&l| l != NONE)
        {
            t.acc.push((topo.sub[i], l, u32_of(i)));
        }
    }
}

/// Whether the place at `word` goes into memory: through a dereference.
fn in_memory(b: &Body, word: u32) -> bool {
    b.view(word).derefs(b) != 0
}

/// [`read_roots`]' marks for a `None` of [`read_root`]: a value's own
/// parts, and a chain from another value that has not gone into memory.
const PARTS: u32 = NONE - 1;
const OPEN: u32 = NONE - 2;

/// The local the chain of reads ending at value `v` starts at, through
/// the reads of values; `Some(NONE)` for a top-level binding, or for a
/// chain from another value that goes into memory on the way (a value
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BodyKind, Place, PlaceRoot, TirBuilder};
    use hd_base::{DefId, Symbol};

    /// A chain of reads deeper than any old walker's cap (#2694): every
    /// read finds the one root, in one pass at a depth native recursion
    /// could not reach.
    #[test]
    fn read_chains_have_one_root_at_any_depth() -> Result<(), String> {
        for aliases in [100, 100_000] {
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let syn = NodeIdx::NONE;
            let root = b.open_block();
            let local = b.local(Ty::STRING, Symbol::from_raw(1), local_flags::PARAM, syn);
            let mut base = b.get(local, crate::ir::ReadMode::Copy, Ty::STRING, syn);
            for _ in 0..aliases {
                let p = b.place(&Place {
                    root: PlaceRoot::Value(base),
                    proj: vec![],
                });
                base = b.emit(Tag::Read, p, ReadMode::Use as u32, Ty::STRING, syn);
            }
            let root = b.close_block(root, None, Ty::VOID, syn);
            let b = b
                .finish(root, &[])
                .map_err(|errors| format!("{errors:?}"))?;
            let (topo, shared, mut roots) = (Topology::new(&b), b.read_roots(), Vec::new());
            read_roots(&b, &topo, &mut roots);
            for i in (0..b.len()).filter(|&i| b.tags[i] == Tag::Read) {
                assert_eq!(shared[i], Root::Local(0), "%{i}");
                assert_eq!(read_root(&roots, u32_of(i)), Some(0), "%{i}");
            }
        }
        Ok(())
    }
}
