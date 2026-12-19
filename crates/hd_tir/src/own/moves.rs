//! Move (`docs/compiler/tir-v2.md`, "Move"): a `copy` read whose place no
//! path reads again becomes a `move`, which takes the place's own count
//! and leaves it empty, and the `Drop` that then has nothing to release
//! goes (known-null deletes it, except rule 4's).
//!
//! 1. **Locals.** A `copy` read of a local `[$l]`, or of a field of one
//!    (`[$l .a .b]`), after which no path reads `$l` again before a store
//!    replaces all of it, moves. Its local is not addressed and lives in
//!    no cell (a `Ref` or a shared capture reaches it), no cleanup suite
//!    touches it, and no `borrow` reads it. A non-copyable local a closure
//!    shares lives in its cell as an addressed one does: its last whole
//!    read moves the value out, since the checker lets no closure that
//!    captures it run after that read (`ref.move.capture.live`). Collection copies share their
//!    buffer by count; there is no `Pin` instruction or eager pin copy.
//!    A counted part or one no instance copies has a
//!    liveness bit of its own (`ref.move.field`): its read moves when no
//!    path touches that part again, though another part of the local is
//!    still read (`eat(p.a)` then `p.b.len()`), a temporary's too; in a
//!    local a `Ref` addresses, only for a part no instance copies, where no
//!    live reference use overlaps it, and the
//!    local's `Drop` stays whole, the backend zeroing the moved part in
//!    the cell. A non-copyable local with no counted leaf owns no count,
//!    and its reads move all the same: a copy of it is never chosen.
//! 2. **Temporaries.** A `copy` of a whole temporary `[%v]` at its last
//!    use moves when the temporary's `Drop` follows it in its block: the
//!    copy is the temporary's count, and known-null deletes the drop.
//! 3. **Partial moves.** A `copy` of a field or payload field of a
//!    temporary or a local (`[%v as .Ok .0]`, `[$l .a]`) at the last use
//!    of the base moves, when the part holds a counted leaf (a scalar part
//!    copies for free). The base's `Drop` stays whole and releases what the
//!    move left, the moved part being zero. A copied part stays a copy
//!    when the base, or a part on the way to it, has a `Drop` hook of its
//!    own ([`Hooks`]): a move would leave that value partly moved, and its
//!    hook would not run (`module.rt.drop.glue`). A part no instance
//!    copies moves there all the same, at `ref.move.field`'s sites.
//! 4. **References at last access.** A `Ref` of a whole local that lives
//!    in a cell, after which no path reaches the local, takes the local's
//!    count of the cell (`ref_word::TAKES`); the local's `Drop` right after
//!    it goes. A later whole-value read can instead move the value out of
//!    the cell, which stays for the local's `Drop` (known-null, "Boxes").
//!    Not in a sub-body that holds a suspension point (an
//!    `Await`, as known-null's points), whose frame saves the cell's local
//!    at each point. A frame local's `Ref` never takes a count
//!    (`ref_word::FRAME`); its final whole read may move the slot payload
//!    when insertion put the local's drop immediately after it. Elsewhere,
//!    as in a branch, a second walk counts each use of what may point into
//!    the slot as a read of it, drops aside (`frame`), and the read moves
//!    when no such use follows it on any path.
//!
//! 5. **Captures at last use.** A closure's `Copy` capture of a whole
//!    candidate local (no cell) that no path touches after the `Closure`
//!    becomes a `Move` when the local's whole `Drop` is the next thing to
//!    touch it in the closure's block: the environment takes the local's
//!    count, and the drop goes ([`capture_moves`]). Not a capture that
//!    more than one `Closure` reads: a lifted generic local function's
//!    instantiations and its defining `Closure` share its declaration's
//!    captures (`crate::ir::lift`), so each environment takes its own
//!    copy, as Swift's lifted function takes its captures by one
//!    convention whatever its type arguments.
//!
//! 6. **Forwarding.** A `copy` read of a whole binding local reads the
//!    place its binding borrowed (`[$s as .Some .0]`), so rules 1 and 3
//!    move it out of the owned value at that place's last use
//!    ([`forward`]).
//!
//! "No path reads it again" is a backward liveness walk over the
//! control-flow graph of each sub-body, with one bit per candidate
//! local and temporary. Straight-line transfers are composed once; a
//! predecessor worklist solves block-boundary states to a fixed point.
//! A read decides on the state after it. A store into all of a local ends its life, a cell's
//! included, so a local declared in a loop body moves at its last read
//! of each round: the next round's declaration makes it anew. A `Drop`
//! is no read: a drop of a moved place releases nothing, since the
//! backend zeroes what a move empties.
//!
//! Why it is sound: a moved place is read on no path afterwards, so
//! nothing sees it empty; a `Store` after the move refills it and releases
//! the zero it holds; every drop that stays releases what is left, which
//! the move zeroed out of it. A drop that goes is one that only the moved
//! path reaches, straight after the move.

use hd_base::SliceSort as _;

use super::frame::UseKind;
use super::{Operand, OwnCx, Role, Tri, fill, operands, owned_value, splice, tracked};
use crate::ir::flow::{Backward, BitArena, Flow, backward};
use crate::ir::{
    Body, CaptureMode, NONE, PlaceView, Proj, ReadMode, Root, Tag, Topology, place, u32_of,
};
use hd_types::Ty;

/// A decision of [`Tables::decide`].
const UNSEEN: u8 = 0;
const MOVE: u8 = 1;
const KEEP: u8 = 2;
/// A `Ref` of a whole local at its last access, which takes the local's
/// count of its cell.
const TAKE: u8 = 3;

/// The move pass's dense tables, reused across bodies.
#[derive(Default)]
pub(crate) struct Tables {
    record: bool,
    /// Each local's and each value's bit among the candidates, or `NONE`.
    pub(super) lnum: Vec<u32>,
    pub(super) vnum: Vec<u32>,
    /// Locals and values that stay out: locals a closure shares, binding
    /// locals, which own nothing, and the places a cleanup suite touches.
    keep_l: Vec<bool>,
    keep_v: Vec<bool>,
    /// Locals a `Ref` addresses, which live in a cell: last whole reads
    /// and dead field paths may move; only a `Ref` of the whole local
    /// takes its count.
    pub(super) addr: Vec<bool>,
    /// Addressed locals held in frame slots, whose references never take
    /// a cell count. A whole read immediately before their inserted drop
    /// may still move the slot's payload out.
    frame: Vec<bool>,
    /// Locals a frame environment copies (`sub_flags::FRAME_ENV`), which
    /// hold the count its uncounted copy relies on: each use of what may
    /// point into it reads it ([`frame_uses`]), and `frame` holds them too.
    lent: Vec<bool>,
    /// Per local: the `borrow` read a binding local holds (the borrow
    /// pass's), or `NONE`; and whether the body owns it (its exit row).
    pub(super) holds: Vec<u32>,
    owns: Vec<bool>,
    /// Per sub-body: whether it holds a suspension point (known-null's
    /// points, `Tag::is_await`).
    susp_sub: Vec<bool>,
    /// The liveness walk's states, one bit per candidate.
    pub(super) back: Flow,
    /// Per instruction: [`MOVE`] or [`KEEP`] for a candidate read the walk
    /// reached, from the state after it.
    decide: Vec<u8>,
    /// Each `Copy` capture of a candidate the walk found dead after its
    /// `Closure`, as (closure, capture row): rule 5.
    captures: Vec<(u32, u32)>,
    /// The instructions that touch each candidate (any read, store, drop,
    /// reference or capture of it), in compressed rows by bit, in index
    /// order.
    start: Vec<u32>,
    fill: Vec<u32>,
    touch: Vec<u32>,
    ops: Vec<Operand>,
    stack: Vec<u32>,
    /// The uses of a frame local through a value or a local that may
    /// point into it, but its drops: (instruction, candidate bit), by
    /// instruction. Empty unless a frame local's last whole read has no
    /// drop right after it (rule 4).
    frame_uses: Vec<(u32, u32)>,
    /// Per local: whether [`frame_uses`] holds its uses, so its last whole
    /// read needs no drop right after it.
    frame_read: Vec<bool>,
    frame_scratch: super::frame::Tables,
    /// Per-part liveness: a bit per part of a candidate that a `copy` read
    /// reads, as (root, the read's place word, bit), in rows by root
    /// (`pstart`: locals, then values); and per instruction, its read's
    /// part bit or `NONE`.
    pbits: Vec<(u32, u32, u32)>,
    pstart: Vec<u32>,
    pread: Vec<u32>,
    part_uses: Vec<(u32, u32)>,
    part_keep: Vec<bool>,
    /// Per instruction: whether its value leaves its sub-body as the
    /// sub-body's result (a default argument's `&mut []`).
    returned: Vec<bool>,
    /// The value the place of the instruction the walk is at is rooted at,
    /// or `NONE`: a use of it there reads only that place's parts.
    place_root: u32,
    hooks: Hooks,
}

/// Which part reads would move out of a value with a `Drop` hook of its
/// own ([`Hooks::under`]). The part types of each type a place steps
/// through are asked once per body, so a read costs its place's steps.
#[derive(Default)]
struct Hooks {
    /// The part types of (type, variant or `NONE`), or `None` when
    /// [`OwnCx::parts`] cannot split it.
    parts: hd_base::HashMap<(Ty, u32), Option<Vec<Ty>>>,
    scratch: Vec<Ty>,
}

impl Hooks {
    /// Whether moving the part at place `word` out would skip a hook: its
    /// root, or a part before its last step, has one of its own, or might.
    /// The walk ends at the first type that holds no `Drop` value, so a
    /// body without one asks one memoized question per read.
    fn under(&mut self, b: &Body, cx: &dyn OwnCx, word: u32) -> bool {
        let p = b.view(word);
        let mut ty = match p.root {
            Root::Local(l) => b.local_ty[l as usize],
            Root::Value(v) => b.ty[v as usize],
            // ruled out: [`apply`] asks only of a candidate's read, whose
            // root is a local or a value.
            _ => return false,
        };
        let mut steps = p.steps(b).peekable();
        let mut variant = NONE;
        while let Some(step) = steps.next() {
            if variant == NONE {
                if cx.holds_drop(ty) == Tri::No {
                    return false;
                }
                if cx.own_drop(ty) != Tri::No {
                    return true;
                }
            }
            let k = match step {
                Proj::Variant(v) => {
                    variant = v;
                    continue;
                }
                Proj::Field(k) => k as usize,
                // ruled out: a read the walk moves reads in place
                // (`PlaceView::in_place`), by fields and variants only.
                Proj::Deref => return false,
            };
            if steps.peek().is_none() {
                return false;
            }
            let key = (ty, variant);
            variant = NONE;
            let parts = self.parts.entry(key).or_insert_with(|| {
                let v = (key.1 != NONE).then_some(key.1);
                cx.parts(key.0, v, &mut self.scratch)
                    .then(|| self.scratch.clone())
            });
            // ruled out: a type here holds a `Drop` value and is closed, and
            // `parts` refuses only an open type, one that holds no value
            // in place (a scalar, string, collection or reference) or a
            // recursive enum, whose payloads lie behind a pointer. Were
            // one met, it may hold a hook anywhere: the read copies.
            let Some(&next) = parts.as_ref().and_then(|parts| parts.get(k)) else {
                return true;
            };
            ty = next;
        }
        false
    }
}

/// Exercise part-hook guards with a real program's type/layout environment.
#[cfg(feature = "test-utils")]
#[must_use]
pub fn part_hook_guard(b: &Body, cx: &dyn OwnCx, word: u32) -> bool {
    Hooks::default().under(b, cx, word)
}

impl Tables {
    fn reset(&mut self, n: usize, locals: usize) {
        fill(&mut self.lnum, locals, NONE);
        fill(&mut self.vnum, n, NONE);
        fill(&mut self.keep_l, locals, false);
        fill(&mut self.keep_v, n, false);
        fill(&mut self.addr, locals, false);
        fill(&mut self.frame, locals, false);
        fill(&mut self.lent, locals, false);
        fill(&mut self.holds, locals, NONE);
        fill(&mut self.owns, locals, false);
        fill(&mut self.decide, n, UNSEEN);
        self.captures.clear();
        self.touch.clear();
        self.stack.clear();
        self.frame_uses.clear();
        fill(&mut self.frame_read, locals, false);
        self.pbits.clear();
        fill(&mut self.pstart, locals + n + 1, 0);
        self.place_root = NONE;
        fill(&mut self.pread, n, NONE);
        self.part_uses.clear();
        self.part_keep.clear();
        fill(&mut self.returned, n, false);
        self.hooks.parts.clear();
    }

    /// The row of root `root` among the part bits.
    fn part_key(&self, root: Root) -> Option<usize> {
        match root {
            Root::Local(l) => Some(l as usize),
            Root::Value(v) => Some(self.lnum.len() + v as usize),
            _ => None,
        }
    }

    /// Calls `f` with the part bit of each part of `root` that the place at
    /// `word` overlaps (one is a prefix of the other).
    fn part_bits(&self, b: &Body, root: Root, word: u32, f: &mut impl FnMut(u32)) {
        let Some(key) = self.part_key(root) else {
            return;
        };
        let (lo, hi) = (self.pstart[key], self.pstart[key + 1]);
        for &(_, pw, bit) in &self.pbits[lo as usize..hi as usize] {
            if overlaps(b, word, pw) {
                f(bit);
            }
        }
    }

    /// Calls `f` with the bit of each candidate a use of value `v` keeps
    /// live besides `v` itself: a `borrow` read lives on its place, so a
    /// use of it uses the place's root too, and what that root's value
    /// lives on in turn (a borrowed value, a binding local's read).
    pub(super) fn deps(&self, b: &Body, v: u32, f: &mut impl FnMut(u32)) {
        let (lnum, vnum, holds) = (&self.lnum, &self.vnum, &self.holds);
        let mut x = v;
        for _ in 0..16 {
            let i = x as usize;
            if !b.is_borrow(x) {
                return;
            }
            match b.view(b.data[i][0]).root {
                Root::Local(l) => {
                    let li = l as usize;
                    if lnum[li] != NONE {
                        f(lnum[li]);
                        self.part_bits(b, Root::Local(l), b.data[i][0], f);
                    }
                    if holds[li] == NONE {
                        return;
                    }
                    x = holds[li];
                }
                Root::Value(u) => {
                    if vnum[u as usize] != NONE {
                        f(vnum[u as usize]);
                        self.part_bits(b, Root::Value(u), b.data[i][0], f);
                    }
                    x = u;
                }
                _ => return,
            }
        }
    }

    /// [`Self::deps`] of what the place at `word` reads through its root:
    /// the read a binding local at the root holds.
    fn place_deps(&self, b: &Body, word: u32, f: &mut impl FnMut(u32)) {
        if let Some(l) = b.view(word).local()
            && self.holds[l as usize] != NONE
        {
            self.deps(b, self.holds[l as usize], f);
        }
    }

    /// The candidate bit of the root of place `word`, if it has one.
    fn bit(&self, b: &Body, word: u32) -> Option<u32> {
        let x = match b.view(word).root {
            Root::Local(l) => self.lnum.get(l as usize).copied()?,
            Root::Value(v) => self.vnum.get(v as usize).copied()?,
            _ => NONE,
        };
        (x != NONE).then_some(x)
    }

    /// The first instruction after `x` that touches candidate `bit`.
    fn next_touch(&self, bit: u32, x: u32) -> Option<u32> {
        let row =
            &self.touch[self.start[bit as usize] as usize..self.start[bit as usize + 1] as usize];
        let k = row.partition_point(|&t| t <= x);
        row.get(k).copied()
    }
}

/// Runs the move pass over every sub-body of `b`.
/// The edits go to `edits` beside the borrow pass's, which still stand in
/// the body: it reads a deleted `Drop` of a borrowed value or of a binding
/// local as a statement that touches no candidate.
pub(crate) fn run(
    b: &mut Body,
    topo: &Topology,
    cx: &dyn OwnCx,
    t: &mut Tables,
    edits: &mut splice::Tables,
) {
    let forwarded = forward(b);
    if last_uses(b, topo, cx, t) {
        // A forwarded read the walk did not find last reads its binding
        // again, as it did.
        for &(i, word) in &forwarded {
            if t.decide[i as usize] != MOVE {
                b.data[i as usize][0] = word;
            }
        }
        apply(b, topo, cx, t, edits);
    }
    for &(i, word) in &forwarded {
        if b.data[i as usize][1] != ReadMode::Move as u32 {
            b.data[i as usize][0] = word;
        }
    }
}

/// Rule 6, forwarding: a `copy` read of all of a
/// binding local reads the place its binding borrowed, a payload or field
/// of an owned local the match took apart (`[$s as .Some .0]`). The read
/// is written as a read of that place before the walk, so it moves when
/// no path touches the part again (rules 1 and 3), and the owned value
/// hands its count on instead of a retain of the copy and a release of
/// the value; any read that does not move reads its binding again. The
/// place holds what the binding read: the borrow it lives on keeps every
/// write to it out (`ref.excl.shared`), and every later use of the
/// binding or of the borrow is a use of the place ([`Tables::deps`]).
/// The binding is stored once, whole; the chain of `borrow` reads to the
/// local steps through fields and payloads only. Swift's OSSA forwards an
/// owned enum's lifetime through its consuming payload extraction
/// (`unchecked_enum_data`), as this does. Each read, its binding and its
/// chain once: linear in the body and the chains' lengths. Returns each
/// rewritten read and its old place word.
fn forward(b: &mut Body) -> Vec<(u32, u32)> {
    let locals = b.local_ty.len();
    // Per local: its one whole store's value, `NONE` for none, or `!0`.
    let mut stored = vec![NONE; locals];
    let mut any = false;
    for i in 0..b.len() {
        if b.tags[i] != Tag::Store {
            continue;
        }
        let [a, w] = b.data[i];
        let p = b.view(a);
        if let Some(l) = p.local() {
            let l = l as usize;
            stored[l] = if stored[l] == NONE && p.whole() && b.loan_read(w).is_some() {
                any = true;
                b.loan_read(w).unwrap_or(NONE)
            } else {
                !0
            };
        }
    }
    let mut out = Vec::new();
    if !any {
        return out;
    }
    for i in 0..b.len() {
        let [a, w] = b.data[i];
        if b.tags[i] != Tag::Read || w != ReadMode::Copy as u32 {
            continue;
        }
        let p = b.view(a);
        let Some(l) = p.local().filter(|_| p.whole()) else {
            continue;
        };
        let held = stored[l as usize];
        if held == NONE || held == !0 {
            continue;
        }
        // The borrowed place, outermost read first: its steps go last.
        let mut steps: Vec<Vec<Proj>> = Vec::new();
        let mut x = held;
        let root = loop {
            if !b.is_borrow(x) {
                break None;
            }
            let Some(q) = b.decode_place(b.data[x as usize][0]) else {
                break None;
            };
            if !q
                .proj
                .iter()
                .all(|s| matches!(s, Proj::Field(_) | Proj::Variant(_)))
            {
                break None;
            }
            steps.push(q.proj);
            match q.root {
                crate::ir::PlaceRoot::Value(v) => x = v.0,
                crate::ir::PlaceRoot::Local(r)
                    if stored[r.idx()] == NONE
                        && b.local_flags[r.idx()] & crate::ir::local_flags::PARAM == 0 =>
                {
                    break Some(r);
                }
                _ => break None,
            }
        };
        let Some(r) = root else {
            continue;
        };
        let proj: Vec<Proj> = steps.into_iter().rev().flatten().collect();
        if proj.is_empty() {
            continue;
        }
        let place = crate::ir::Place {
            root: crate::ir::PlaceRoot::Local(r),
            proj,
        };
        let Some(words) = place.words() else {
            continue;
        };
        let word = b.push_record(&words);
        out.push((u32_of(i), a));
        b.data[i][0] = word;
    }
    out
}

/// The walk alone: each read at the last use of its place. False when no
/// place has one.
fn last_uses(b: &mut Body, topo: &Topology, cx: &dyn OwnCx, t: &mut Tables) -> bool {
    let n = b.len();
    t.reset(n, b.local_ty.len());
    if !candidates(b, topo, cx, t) {
        return false;
    }
    returned(b, t);
    part_uses(b, cx, t);
    touches(b, t);
    let mut back = std::mem::take(&mut t.back);
    backward(b, &mut back, t);
    // A frame local's references are no reads of it here. Where its last
    // whole read has no drop right after it, the walk runs again with
    // their uses as reads of it.
    let apart = (0..b.len()).any(|i| frame_move_apart(b, topo, t, i));
    if apart {
        frame_uses(b, topo, cx, t);
    }
    // A root local (`ref.box.root`) is read by each use of what points
    // into its object or buffer, so no move of it comes before one.
    if root_reads(b, cx, t) || apart {
        fill(&mut t.decide, b.len(), UNSEEN);
        t.captures.clear();
        backward(b, &mut back, t);
    }
    t.back = back;
    true
}

/// Marks each value its sub-body returns as its result: the root block's
/// tail, through blocks, scopes and coercions that keep it. A local
/// reference returned so (a default argument's `&mut []`) takes its
/// cell, which nothing in the body outlives.
fn returned(b: &Body, t: &mut Tables) {
    for &r in &b.sub_root {
        let mut v = r;
        while crate::ir::Ref(v).as_inst().is_some()
            && (v as usize) < b.len()
            && !t.returned[v as usize]
        {
            t.returned[v as usize] = true;
            let [a, w] = b.data[v as usize];
            v = match b.tags[v as usize] {
                Tag::Block => w,
                Tag::Scope => a,
                Tag::Coerce if b.row_adaptation(v as usize).is_none() => a,
                _ => break,
            };
        }
    }
}

/// Whether read `i` is a whole read of a frame local that the walk found
/// last, with no drop of the local right after it.
fn frame_move_apart(b: &Body, topo: &Topology, t: &Tables, i: usize) -> bool {
    if t.decide[i] != MOVE || topo.blk[i] == NONE {
        return false;
    }
    let word = b.data[i][0];
    let Root::Local(l) = b.view(word).root else {
        return false;
    };
    t.frame[l as usize]
        && b.view(word).whole()
        && t.bit(b, word).and_then(|bit| next_drop(b, topo, t, i, bit)) != Some(u32_of(i) + 1)
}

/// The uses of each frame candidate through what may point into it
/// ([`super::frame::run`]), but its drops: a drop of a value that points
/// into a local reads nothing there. A use through raw addresses alone
/// blocks no move: the memory moves with the value (`UseKind::DropOnly`).
/// Insertion already put the drop after it.
fn frame_uses(b: &mut Body, topo: &Topology, cx: &dyn OwnCx, t: &mut Tables) {
    let mut out = std::mem::take(&mut t.frame_uses);
    out.clear();
    let (lnum, frame) = (&t.lnum, &t.frame);
    let mut ft = std::mem::take(&mut t.frame_scratch);
    let tags = b.tags.clone();
    super::frame::Query::Frames.run(b, topo, cx, &mut ft, |i, l, in_frame, kind| {
        let bit = lnum[l as usize];
        if in_frame
            && kind == UseKind::Access
            && frame[l as usize]
            && bit != NONE
            && tags[i as usize] != Tag::Drop
        {
            out.push((i, bit));
        }
    });
    out.sort_stable();
    out.dedup();
    for l in 0..t.frame.len() {
        t.frame_read[l] = t.frame[l] && (ft.is_frame(l) || t.lent[l]);
    }
    t.frame_scratch = ft;
    t.frame_uses = out;
}

/// Adds the uses of each root local through what may point into it
/// ([`super::frame::roots`]) to [`Tables::frame_uses`], drops and uses
/// through raw addresses alone aside: whether there was any. A binding
/// local owns no count of what it holds, so a use through it is a use of
/// the borrow it holds and of what that borrow lives on ([`Tables::deps`]),
/// as the borrow pass and the verifier read it.
fn root_reads(b: &Body, cx: &dyn OwnCx, t: &mut Tables) -> bool {
    let mut out = std::mem::take(&mut t.frame_uses);
    let before = out.len();
    let shared = &*t;
    super::frame::roots(b, cx, |i, l, kind| {
        if kind != UseKind::Access || b.tags[i as usize] == Tag::Drop {
            return;
        }
        let bit = shared.lnum[l as usize];
        if bit != NONE {
            out.push((i, bit));
        }
        let held = shared.holds[l as usize];
        if held != NONE {
            shared.deps(b, held, &mut |bit| out.push((i, bit)));
        }
    });
    let added = out.len() > before;
    out.sort_stable();
    out.dedup();
    t.frame_uses = out;
    added
}

/// The drop of the whole place of read `i`, candidate `bit`, right after
/// the read in its block: the next instruction that touches the place.
fn next_drop(b: &Body, topo: &Topology, t: &Tables, i: usize, bit: u32) -> Option<u32> {
    let root = b.view(b.data[i][0]).root;
    t.next_touch(bit, u32_of(i)).filter(|&d| {
        let d = d as usize;
        if b.tags[d] != Tag::Drop || topo.blk[d] != topo.blk[i] {
            return false;
        }
        let dw = b.data[d][0];
        match root {
            Root::Local(l) => dw == l | place::BARE_LOCAL,
            Root::Value(v) => drops_whole(b, u32_of(d), v),
            _ => false,
        }
    })
}

/// Numbers the candidates: the counted locals the body owns and the
/// non-copyable locals with no counted leaf, that no reference, shared
/// capture or cleanup suite reaches and that hold no borrowed value, and
/// the tracked values a `copy` read reads a part of, or all of, in place.
/// Whether there is any.
fn candidates(b: &Body, topo: &Topology, cx: &dyn OwnCx, t: &mut Tables) -> bool {
    let n = b.len();
    for i in 0..n {
        let [a, w] = b.data[i];
        match b.tags[i] {
            Tag::Ref => {
                if let Some(l) = b.local_in_place(a) {
                    t.addr[l.idx()] = true;
                    if w & crate::ir::ref_word::FRAME != 0 {
                        t.frame[l.idx()] = true;
                    }
                }
            }
            // A binding local holds a borrowed value: it owns no count.
            Tag::Store if b.loan_value(w).is_some() => {
                let p = b.view(a);
                if let Some(l) = p.local().filter(|_| p.whole()) {
                    t.keep_l[l as usize] = true;
                    t.holds[l as usize] = b.loan_read(w).unwrap_or(w);
                }
            }
            _ => {}
        }
    }
    // A shared capture's cell keeps a copied value whole; a value that is
    // not copied moves out of it at its last read, as from a `Ref`'s cell.
    for (l, m) in b.cap_local.iter().zip(&b.cap_mode) {
        if m.shares() {
            if cx.copies(b.local_ty[l.idx()]) == Tri::Yes {
                t.keep_l[l.idx()] = true;
            } else {
                t.addr[l.idx()] = true;
            }
        }
    }
    // A frame environment's copy of a local holds no count: the local
    // keeps it until the closure's last use, as a frame local's slot.
    for i in 0..n {
        if b.tags[i] == Tag::Closure && frame_env(b, i) {
            let rec = b.record(b.data[i][1]);
            for c in rec[0] as usize..(rec[0] + rec[1]) as usize {
                if b.cap_mode[c] == CaptureMode::Copy {
                    let l = b.cap_local[c].idx();
                    (t.frame[l], t.lent[l]) = (true, true);
                }
            }
        }
        // So is the local whose value a closure's object in the frame
        // copies (`Body::closure_to_frame_fn`).
        if b.closure_to_frame_fn(i)
            && let Some(v) = crate::ir::Ref(b.data[i][0]).as_inst()
            && b.tags[v.0 as usize] == Tag::Read
            && let Some(l) = b.view(b.data[v.0 as usize][0]).local()
        {
            (t.frame[l as usize], t.lent[l as usize]) = (true, true);
        }
    }
    // A local the body owns is in the exit set; the others (a binding
    // local, a lent parameter, the borrow pass's) hold no count to move.
    for &(_, l) in &b.exit_drops {
        t.owns[l.idx()] = true;
    }
    suspending_subs(b, topo, t);
    let mut k = 0u32;
    for l in 0..b.local_ty.len() {
        let counted = t.addr[l] || cx.counted(b.local_ty[l]);
        // A non-copyable local with no counted leaf owns no count, yet a
        // read of it moves too (`ref.move.sites`): its move takes the
        // value, as a copy of it would.
        let uncounted = !counted && cx.copies(b.local_ty[l]) != Tri::Yes;
        if !t.keep_l[l] && ((t.owns[l] && counted) || uncounted) {
            t.lnum[l] = k;
            k += 1;
        }
    }
    for i in 0..n {
        let [a, w] = b.data[i];
        if b.tags[i] != Tag::Read || w != ReadMode::Copy as u32 {
            continue;
        }
        let p = b.view(a);
        let Some(v) = p.value().map(|v| v as usize) else {
            continue;
        };
        if t.vnum[v] == NONE
            && !t.keep_v[v]
            && p.in_place(b)
            && owned_value(b, v)
            && (tracked(b, cx, v) || cx.copies(b.ty[v]) == Tri::No)
        {
            t.vnum[v] = k;
            k += 1;
        }
    }
    part_bits_of_reads(b, cx, t, &mut k);
    t.back.arena.words = (k as usize).div_ceil(64);
    k > 0
}

/// Per-part liveness: numbers from `*k` each part of a candidate that a
/// `copy` read reads (`[$l .a]`, `[%v as .Ok .0]`) and whose count a move can
/// take, so that the read moves when no path touches that part again, though
/// another part of the candidate is still read (`ref.move.field`). A local a
/// `Ref` addresses, which lives in memory, has one only for a path of fields
/// of a type no instance copies. Uses through references keep the part live
/// until the borrow ends ([`part_uses`]).
fn part_bits_of_reads(b: &Body, cx: &dyn OwnCx, t: &mut Tables, k: &mut u32) {
    let mut found = Vec::new();
    for i in 0..b.len() {
        let [a, w] = b.data[i];
        if b.tags[i] != Tag::Read || w != ReadMode::Copy as u32 {
            continue;
        }
        let p = b.view(a);
        let (candidate, addr) = match p.root {
            Root::Local(l) => (t.lnum[l as usize] != NONE, t.addr[l as usize]),
            Root::Value(v) => (t.vnum[v as usize] != NONE, false),
            _ => continue,
        };
        let frame_local = matches!(p.root, Root::Local(l) if t.frame[l as usize]);
        let copies = cx.copies(b.ty[i]) == Tri::Yes;
        if !candidate
            || p.whole()
            || !p.in_place(b)
            || (copies && (!cx.counted(b.ty[i]) || (addr && !frame_local)))
            || (addr && !p.steps(b).all(|s| matches!(s, Proj::Field(_))))
        {
            continue;
        }
        let Some(key) = t.part_key(p.root) else {
            continue;
        };
        found.push((u32_of(key), a, u32_of(i)));
    }
    found.sort_stable_by_key(|&(l, _, i)| (l, i));
    for (l, a, i) in found {
        let same = t
            .pbits
            .iter()
            .rev()
            .take_while(|&&(m, _, _)| m == l)
            .find(|&&(_, pw, _)| {
                let (x, y) = (b.view(pw), b.view(a));
                b.extra[x.from as usize..x.to as usize] == b.extra[y.from as usize..y.to as usize]
            });
        let bit = if let Some(&(_, _, bit)) = same {
            bit
        } else {
            t.pbits.push((l, a, *k));
            t.pstart[l as usize + 1] += 1;
            *k += 1;
            *k - 1
        };
        t.pread[i as usize] = bit;
    }
    for l in 0..t.pstart.len() - 1 {
        t.pstart[l + 1] += t.pstart[l];
    }
}

/// Index reference uses of addressed field candidates before the backward
/// liveness walk. Queries use bounded batches, so the number of fields is
/// not limited by the origin analysis's machine-word representation.
fn part_uses(b: &Body, cx: &dyn OwnCx, t: &mut Tables) {
    let parts: Vec<_> = t
        .pbits
        .iter()
        .copied()
        .filter(|&(l, _, _)| t.addr.get(l as usize) == Some(&true))
        .collect();
    if parts.is_empty() {
        return;
    }
    fill(&mut t.part_keep, t.back.arena.words * 64, false);
    let mut ft = std::mem::take(&mut t.frame_scratch);
    for chunk in parts.chunks(64) {
        let targets: Vec<_> = chunk.iter().map(|&(l, word, _)| (l, word)).collect();
        let escaped = super::frame::part_uses(b, cx, &mut ft, &targets, |i, k, kind| {
            if kind == UseKind::Access {
                t.part_uses.push((i, chunk[k].2));
            }
        });
        for (k, &(_, _, bit)) in chunk.iter().enumerate() {
            if escaped & (1 << k) != 0 {
                t.part_keep[bit as usize] = true;
            }
        }
    }
    t.frame_scratch = ft;
    t.part_uses.sort_stable();
    t.part_uses.dedup();
}

/// Whether the places at words `a` and `c` of one root overlap: the steps
/// of one are a prefix of the other's.
fn overlaps(b: &Body, a: u32, c: u32) -> bool {
    let (x, y) = (b.view(a), b.view(c));
    let (x, y) = (
        &b.extra[x.from as usize..x.to as usize],
        &b.extra[y.from as usize..y.to as usize],
    );
    x.iter().zip(y).all(|(u, v)| u == v)
}

/// Whether the place at word `a` holds all of the place at word `c` of
/// the same root: its steps are a prefix of the other's.
fn covers(b: &Body, a: u32, c: u32) -> bool {
    let (x, y) = (b.view(a), b.view(c));
    x.to - x.from <= y.to - y.from && overlaps(b, a, c)
}

/// Marks each sub-body that holds a suspension point: from each point,
/// up through the blocks that hold it to a sub-body's root (a closure's
/// root is listed in its parent's block too, so the climb stops at the
/// first root).
///
/// The climb follows only `blk`, yet reaches the root from a point inside
/// an `if`, `match` or loop body: every child block is listed in the block
/// around the instruction that runs it, as the builder lists each
/// instruction made while a block is open and the inliner lists the
/// copy's root. Issue #828; own/a-reference-after-a-suspension-in-* guard it.
fn suspending_subs(b: &Body, topo: &Topology, t: &mut Tables) {
    fill(&mut t.susp_sub, b.sub_root.len(), false);
    for i in (0..u32_of(b.len())).filter(|&i| b.tags[i as usize].is_await()) {
        let x = topo.enclosing(i).last().unwrap_or(i) as usize;
        if topo.is_root[x] {
            t.susp_sub[topo.sub[x] as usize] = true;
        }
    }
}

/// The instructions that touch each candidate, by bit, in index order.
fn touches(b: &Body, t: &mut Tables) {
    let n = b.len();
    let bits = t.back.arena.words * 64;
    fill(&mut t.start, bits + 1, 0);
    let mut ops = std::mem::take(&mut t.ops);
    for pass in 0..2 {
        if pass == 1 {
            for k in 0..bits {
                t.start[k + 1] += t.start[k];
            }
            t.touch.resize(t.start[bits] as usize, 0);
            t.fill.clone_from(&t.start);
        }
        for i in 0..n {
            let hit = |t: &mut Tables, bit: u32| {
                if pass == 0 {
                    t.start[bit as usize + 1] += 1;
                } else {
                    t.touch[t.fill[bit as usize] as usize] = u32_of(i);
                    t.fill[bit as usize] += 1;
                }
            };
            match b.tags[i] {
                Tag::Read | Tag::Store | Tag::Ref | Tag::Drop => {
                    if let Some(l) = b.view(b.data[i][0]).local()
                        && t.lnum[l as usize] != NONE
                    {
                        hit(t, t.lnum[l as usize]);
                    }
                    if b.tags[i] != Tag::Drop {
                        let mut bits = std::mem::take(&mut t.stack);
                        bits.clear();
                        t.place_deps(b, b.data[i][0], &mut |bit| bits.push(bit));
                        for &bit in &bits {
                            hit(t, bit);
                        }
                        t.stack = bits;
                    }
                }
                Tag::Closure => {
                    let rec = b.record(b.data[i][1]);
                    for c in rec[0] as usize..(rec[0] + rec[1]) as usize {
                        let l = b.cap_local[c].idx();
                        if t.lnum[l] != NONE {
                            hit(t, t.lnum[l]);
                        }
                    }
                }
                _ => {}
            }
            operands(b, i, &mut ops);
            for op in &ops {
                let bit = t.vnum[op.value as usize];
                if bit != NONE {
                    hit(t, bit);
                }
                if op.role != Role::Dropped {
                    let mut bits = std::mem::take(&mut t.stack);
                    bits.clear();
                    t.deps(b, op.value, &mut |bit| bits.push(bit));
                    for &bit in &bits {
                        hit(t, bit);
                    }
                    t.stack = bits;
                }
            }
        }
    }
    t.ops = ops;
}

/// The liveness walk ([`backward`]): a read decides on what is live
/// after it.
impl Backward for Tables {
    fn recording(&mut self, record: bool) {
        self.record = record;
        self.place_root = NONE;
    }
    fn stmt(&mut self, b: &Body, x: u32, s: &mut BitArena, live: usize) {
        let i = x as usize;
        let [a, w] = b.data[i];
        // Its own value is made here: dead before.
        if self.vnum[i] != NONE {
            s.set(live, self.vnum[i], false);
            let key = self.lnum.len() + i;
            let (lo, hi) = (self.pstart[key], self.pstart[key + 1]);
            for &(_, _, pb) in &self.pbits[lo as usize..hi as usize] {
                s.set(live, pb, false);
            }
        }
        self.place_root = match b.tags[i] {
            Tag::Read | Tag::Ref | Tag::Store => b.view(a).value().unwrap_or(NONE),
            _ => NONE,
        };
        match b.tags[i] {
            Tag::Read | Tag::Ref => {
                // A read through a binding local reads what its read lives on.
                self.place_deps(b, a, &mut |bit| s.set(live, bit, true));
                if let Some(bit) = self.bit(b, a) {
                    let p = b.view(a);
                    let addr = matches!(p.root, Root::Local(l) if self.addr[l as usize]);
                    let last = if s.get(live, bit) { KEEP } else { MOVE };
                    if self.record {
                        match b.tags[i] {
                            // A part with a bit of its own decides on it.
                            Tag::Read if w == ReadMode::Copy as u32 && self.pread[i] != NONE => {
                                let pbit = self.pread[i];
                                self.decide[i] = if s.get(live, pbit)
                                    || self.part_keep.get(pbit as usize) == Some(&true)
                                {
                                    KEEP
                                } else {
                                    MOVE
                                };
                            }
                            Tag::Read
                                if w == ReadMode::Copy as u32
                                    && p.in_place(b)
                                    && (!addr || p.whole()) =>
                            {
                                self.decide[i] = last;
                            }
                            // A local reference never takes its local's count
                            // (`ref.count.local`): the local lives until the
                            // reference's last use instead (frame rule 4).
                            Tag::Ref
                                if addr
                                    && p.whole()
                                    && (w & crate::ir::ref_word::LOCAL == 0
                                        || self.returned[i])
                                    && !matches!(p.root, Root::Local(l) if self.frame[l as usize]) =>
                            {
                                self.decide[i] = if last == MOVE { TAKE } else { KEEP };
                            }
                            _ => {}
                        }
                    }
                    s.set(live, bit, true);
                    self.part_bits(b, p.root, a, &mut |pb| s.set(live, pb, true));
                }
            }
            Tag::Store => {
                let p = b.view(a);
                if let Some(l) = p.local()
                    && self.lnum[l as usize] != NONE
                {
                    // A store into all of the local replaces it, in a
                    // cell too: a store makes the cell a move emptied, and
                    // no reference into the old value lives past a write
                    // (`ref.excl.shared`), nor past a loop body's
                    // declaration (`ref.excl.declare`). Into a part, it
                    // keeps the rest.
                    s.set(live, self.lnum[l as usize], !p.whole());
                    // A part the store replaces is dead before it; one it
                    // writes into keeps the rest.
                    let (lo, hi) = (self.pstart[l as usize], self.pstart[l as usize + 1]);
                    for &(_, pw, pb) in &self.pbits[lo as usize..hi as usize] {
                        if covers(b, a, pw) {
                            s.set(live, pb, false);
                        } else if overlaps(b, a, pw) {
                            s.set(live, pb, true);
                        }
                    }
                }
            }
            Tag::Closure => {
                let rec = b.record(w);
                for c in rec[0] as usize..(rec[0] + rec[1]) as usize {
                    let l = b.cap_local[c].idx();
                    if self.lnum[l] != NONE {
                        if self.record
                            && b.cap_mode[c] == CaptureMode::Copy
                            && !s.get(live, self.lnum[l])
                        {
                            self.captures.push((x, u32_of(c)));
                        }
                        s.set(live, self.lnum[l], true);
                        let (lo, hi) = (self.pstart[l], self.pstart[l + 1]);
                        for &(_, _, pb) in &self.pbits[lo as usize..hi as usize] {
                            s.set(live, pb, true);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// A use of value `v`: it and what it lives on ([`Tables::deps`]).
    fn uses(&mut self, b: &Body, v: u32, s: &mut BitArena, live: usize) {
        if let Some(&bit) = self.vnum.get(v as usize)
            && bit != NONE
        {
            s.set(live, bit, true);
            // A use of all of it reads each part; the place of an
            // instruction rooted at it reads that place's ([`Backward::stmt`]).
            if v != self.place_root {
                let key = self.lnum.len() + v as usize;
                let (lo, hi) = (self.pstart[key], self.pstart[key + 1]);
                for &(_, _, pb) in &self.pbits[lo as usize..hi as usize] {
                    s.set(live, pb, true);
                }
            }
        }
        self.deps(b, v, &mut |bit| s.set(live, bit, true));
    }

    /// A use of a frame local through what may point into it.
    fn reads(&mut self, _: &Body, x: u32, s: &mut BitArena, live: usize) {
        let k = self.frame_uses.partition_point(|u| u.0 < x);
        for &(_, bit) in self.frame_uses[k..].iter().take_while(|u| u.0 == x) {
            s.set(live, bit, true);
        }
        let k = self.part_uses.partition_point(|u| u.0 < x);
        for &(_, bit) in self.part_uses[k..].iter().take_while(|u| u.0 == x) {
            s.set(live, bit, true);
        }
    }
}

/// Turns each read the walk proved last into a `move`, and each `Ref` at
/// a local's last access into one that takes its count ([`take`]).
fn apply(
    b: &mut Body,
    topo: &Topology,
    cx: &dyn OwnCx,
    t: &mut Tables,
    edits: &mut splice::Tables,
) {
    for i in 0..b.len() {
        if t.decide[i] == TAKE && topo.blk[i] != NONE {
            // Not in a suspending sub-body: a cell between its points
            // moves by a read, and a `Ref` keeps its count. [`take`] is
            // the one writer of `TAKES`; the stage cases
            // own/a-reference-after-a-suspension-in-* cover it.
            if !t.susp_sub[topo.sub[i] as usize] {
                take(b, topo, t, edits, i);
            }
            continue;
        }
        if t.decide[i] != MOVE || topo.blk[i] == NONE {
            continue;
        }
        let x = u32_of(i);
        let word = b.data[i][0];
        let PlaceView { root, from, to } = b.view(word);
        let Some(bit) = t.bit(b, word) else {
            continue;
        };
        // The drop of the whole place right after the read, in its block.
        let drop = next_drop(b, topo, t, i, bit);
        if from == to {
            // A frame slot empties at its last whole read: insertion put the
            // local's drop directly after its last use, the read itself, or
            // the walk read every use through a reference into it
            // ([`frame_uses`]).
            if matches!(root, Root::Local(l) if t.frame[l as usize] && !t.frame_read[l as usize])
                && drop != Some(x + 1)
            {
                continue;
            }
            // A tracked whole value moves only when its drop goes with
            // it. An uncounted non-copyable value needs no runtime drop.
            if drop.is_none() && matches!(root, Root::Value(v) if tracked(b, cx, v as usize)) {
                continue;
            }
            b.data[i][1] = ReadMode::Move as u32;
            continue;
        }
        // A copyable part with no counted leaf copies for free: moving it
        // would only split the base's drop into one drop per other counted
        // part.
        if !cx.counted(b.ty[i]) && cx.copies(b.ty[i]) == Tri::Yes {
            continue;
        }
        // A copied part of a value with a hook of its own copies, so the
        // value stays whole and its hook runs (module-level rule 3).
        if cx.copies(b.ty[i]) == Tri::Yes && t.hooks.under(b, cx, word) {
            continue;
        }
        b.data[i][1] = ReadMode::Move as u32;
    }
    if !t.captures.is_empty() {
        capture_moves(b, topo, t, edits);
    }
}

/// Rule 5: each capture the walk found dead after its `Closure` moves when
/// one `Closure` reads its range, its local has no cell, and the local's
/// whole `Drop` is the next touch of it, in the closure's block; that drop
/// goes. A candidate holds a count or is not copyable, so the environment
/// takes something.
fn capture_moves(b: &mut Body, topo: &Topology, t: &Tables, edits: &mut splice::Tables) {
    // How many `Closure`s read each capture range, by its start: two
    // nonempty ranges never start together.
    let mut readers = vec![0u32; b.cap_local.len()];
    for i in (0..b.len()).filter(|&i| b.tags[i] == Tag::Closure) {
        if let [start, len, ..] = *b.record(b.data[i][1])
            && len != 0
            && let Some(r) = readers.get_mut(start as usize)
        {
            *r += 1;
        }
    }
    for &(x, c) in &t.captures {
        let i = x as usize;
        let l = b.cap_local[c as usize].raw();
        let start = b.record(b.data[i][1])[0] as usize;
        if topo.blk[i] == NONE || readers[start] != 1 || t.addr[l as usize] || frame_env(b, i) {
            continue;
        }
        let drop = t.next_touch(t.lnum[l as usize], x).filter(|&d| {
            b.tags[d as usize] == Tag::Drop
                && topo.blk[d as usize] == topo.blk[i]
                && b.data[d as usize][0] == l | place::BARE_LOCAL
        });
        if let Some(d) = drop {
            b.cap_mode[c as usize] = CaptureMode::Move;
            edits.remove(d);
        }
    }
}

/// Whether `Closure` `i` keeps its environment in the frame
/// (`sub_flags::FRAME_ENV`): its copies take no count, so none moves.
pub(crate) fn frame_env(b: &Body, i: usize) -> bool {
    b.sub_flags
        .get(b.data[i][0] as usize)
        .is_some_and(|f| f & crate::ir::sub_flags::FRAME_ENV != 0)
}

/// Whether instruction `d` is a `Drop` of all of value `v`.
fn drops_whole(b: &Body, d: u32, v: u32) -> bool {
    let p = b.view(b.data[d as usize][0]);
    b.tags[d as usize] == Tag::Drop && p.whole() && p.root == Root::Value(v)
}

/// Rule 4: `Ref` `i` of a whole local at its last access takes the
/// local's count of its cell, and the local's `Drop` right after it in its
/// block goes.
fn take(b: &mut Body, topo: &Topology, t: &Tables, edits: &mut splice::Tables, i: usize) {
    let Some(l) = b.view(b.data[i][0]).local() else {
        return;
    };
    b.data[i][1] |= crate::ir::ref_word::TAKES;
    if let Some(d) = t.next_touch(t.lnum[l as usize], u32_of(i))
        && b.tags[d as usize] == Tag::Drop
        && topo.blk[d as usize] == topo.blk[i]
        && b.data[d as usize][0] == l | place::BARE_LOCAL
    {
        edits.remove(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BodyKind, TirBuilder, local_flags};
    use hd_base::{DefId, NodeIdx, SubId, Symbol};

    fn loop_reads(width: usize, depth: usize) -> (Body, Vec<u32>, Vec<u32>) {
        let n = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let root = b.open_block();
        let locals: Vec<_> = (0..width)
            .map(|_| b.local(Ty::STRING, Symbol::NONE, local_flags::PARAM, n))
            .collect();
        let condition = b.local(Ty::BOOL, Symbol::NONE, local_flags::PARAM, n);
        let mut loops = Vec::new();
        let mut reads = Vec::new();
        for _ in 0..depth {
            let lp = b.open_loop();
            let block = b.open_block();
            let test = b.get(condition, crate::ir::ReadMode::Copy, Ty::BOOL, n);
            let exit = b.open_block();
            b.emit(Tag::Break, lp.0.raw(), NONE, Ty::NEVER, n);
            let exit = b.close_block(exit, None, Ty::NEVER, n);
            let arms = b.refs_record(&[exit]);
            b.emit(Tag::If, test.0, arms, Ty::VOID, n);
            for &local in &locals {
                reads.push(b.get(local, crate::ir::ReadMode::Copy, Ty::STRING, n).0);
            }
            loops.push((lp, block));
        }
        for (lp, block) in loops.into_iter().rev() {
            let block = b.close_block(block, None, Ty::VOID, n);
            b.close_loop(lp, block, Ty::VOID, n);
        }
        let last: Vec<_> = locals
            .iter()
            .map(|&local| b.get(local, crate::ir::ReadMode::Copy, Ty::STRING, n).0)
            .collect();
        let root = b.close_block(root, None, Ty::VOID, n);
        let mut b = b.finish(root, &[]).expect("valid loop body");
        b.exit_drops
            .extend(locals.into_iter().map(|local| (SubId::from_raw(0), local)));
        // The move pass receives reads classified by ownership insertion.
        for &read in reads.iter().chain(&last) {
            b.data[read as usize][1] = ReadMode::Copy as u32;
        }
        (b, reads, last)
    }

    fn work(width: usize, depth: usize) -> usize {
        let (mut b, reads, last) = loop_reads(width, depth);
        let topo = Topology::new(&b);
        let mut tables = Tables::default();
        let (found, work) = crate::ir::flow::work::measure(|| {
            last_uses(&mut b, &topo, &super::super::tests::Cx, &mut tables)
        });
        assert!(found);
        for read in reads {
            assert_eq!(tables.decide[read as usize], KEEP);
        }
        for read in last {
            assert_eq!(tables.decide[read as usize], MOVE);
        }
        work
    }

    #[test]
    fn last_uses_does_not_reenter_nested_loops() {
        let (small, large) = (work(1, 7), work(1, 70));
        eprintln!("last-use depth 7={small}, depth 70={large}");
        assert!(large <= small * 10, "depth 7 -> 70: {small} -> {large}");
    }

    #[test]
    fn last_uses_scales_in_width_and_depth() {
        let (small, wide, deep) = (work(100, 2), work(1000, 2), work(1000, 20));
        eprintln!("last-use width/depth 100/2={small}, 1000/2={wide}, 1000/20={deep}");
        assert!(wide <= small * 10, "width: {small} -> {wide}");
        assert!(deep <= wide * 10, "depth: {wide} -> {deep}");
    }
}
