//! The bitset states of the ownership passes' dataflow walks (moves,
//! known-null and the verifier), and the walks over the structured control
//! flow they run on: backward for moves and the verifier's borrow walk,
//! forward for known-null and the verifier's read-after-move and
//! one-consumer walks.

use super::{Operand, Role, operands};

mod backward;
mod forward;
use crate::ir::{Body, NONE, Topology, u32_of};

/// Scalar fact visits and copied/cleared flow words in counted verifier tests.
#[inline]
pub(crate) fn charge(amount: usize) {
    #[cfg(test)]
    work::add(amount);
    #[cfg(not(test))]
    let _ = amount;
}

/// Bitset states of `words` words each in one growable arena, by start
/// offset, allocated and freed last in, first out.
#[derive(Default)]
pub struct BitArena {
    pub words: usize,
    cells: Vec<u64>,
}

impl BitArena {
    /// Where the next state goes.
    #[must_use]
    pub fn top(&self) -> usize {
        self.cells.len()
    }

    /// A new state of all zeros, or a copy of state `from`.
    pub fn alloc(&mut self, from: Option<usize>) -> usize {
        charge(self.words);
        let at = self.cells.len();
        match from {
            Some(f) => self.cells.extend_from_within(f..f + self.words),
            None => self.cells.resize(at + self.words, 0),
        }
        at
    }

    /// Frees state `at` and every state allocated after it.
    pub fn free(&mut self, at: usize) {
        self.cells.truncate(at);
    }

    pub fn copy(&mut self, to: usize, from: usize) {
        charge(self.words);
        self.cells.copy_within(from..from + self.words, to);
    }

    /// Empties state `at`.
    pub fn clear(&mut self, at: usize) {
        charge(self.words);
        self.cells[at..at + self.words].fill(0);
    }

    /// `to |= from`; whether `to` grew.
    pub fn union(&mut self, to: usize, from: usize) -> bool {
        charge(self.words);
        let mut grew = false;
        for k in 0..self.words {
            let v = self.cells[from + k];
            let w = &mut self.cells[to + k];
            grew |= v & !*w != 0;
            *w |= v;
        }
        grew
    }

    /// Joins `from` into `to`: a copy when `to` holds no path yet.
    pub fn join(&mut self, to: usize, any: &mut bool, from: usize) {
        if *any {
            self.union(to, from);
        } else {
            self.copy(to, from);
            *any = true;
        }
    }

    pub fn set(&mut self, at: usize, bit: u32, on: bool) {
        charge(1);
        let w = &mut self.cells[at + (bit / 64) as usize];
        if on {
            *w |= 1 << (bit % 64);
        } else {
            *w &= !(1 << (bit % 64));
        }
    }

    #[must_use]
    pub fn get(&self, at: usize, bit: u32) -> bool {
        charge(1);
        self.cells[at + (bit / 64) as usize] & (1 << (bit % 64)) != 0
    }

    /// State `at`'s words.
    #[must_use]
    pub fn row(&self, at: usize) -> &[u64] {
        &self.cells[at..at + self.words]
    }

    pub fn row_mut(&mut self, at: usize) -> &mut [u64] {
        &mut self.cells[at..at + self.words]
    }
}

/// Bit `bit` of a state's words.
pub(crate) fn get_bit(row: &[u64], bit: usize) -> bool {
    charge(1);
    row[bit / 64] & (1 << (bit % 64)) != 0
}

pub(crate) fn set_bit(row: &mut [u64], bit: usize, on: bool) {
    charge(1);
    if on {
        row[bit / 64] |= 1 << (bit % 64);
    } else {
        row[bit / 64] &= !(1 << (bit % 64));
    }
}

/// The states a `Break` and a `Continue` to a label carry.
type Jumps = [(u32, bool); 2];

/// A walk's states: the arena, and the states a jump to each open target
/// carries.
#[derive(Default)]
pub struct Flow {
    /// Only backward walks need this. The worker retains storage across
    /// bodies, but no computed result survives a rebuild.
    backward: Option<Box<backward::Scratch>>,
    pub arena: BitArena,
    /// Per label, while its target is walked, the offsets of the states a
    /// `Break` and a `Continue` to it carry, or `NONE`, each with whether
    /// a forward walk's jump reached it yet.
    jumps: Vec<Jumps>,
    /// The open matches' arm states: the first arm's offset and the count;
    /// forward, whether a path reached each arm, innermost last.
    arms: Vec<(u32, u32)>,
    hit: Vec<bool>,
    /// Forward with [`Suites::FromExits`]: the open scopes' exit states,
    /// innermost last, and per label how many were open when its target's
    /// walk began.
    scopes: Vec<u32>,
    depth: Vec<u32>,
    touched: Vec<usize>,
    marked: Vec<bool>,
    ops: Vec<Operand>,
}

impl Flow {
    fn reset(&mut self, b: &Body) {
        // Reset only targets opened by the previous walk, including
        // their depth on malformed cross-sub-body jumps. A label is
        // recorded once even if a loop opens it on many iterations.
        for label in self.touched.drain(..) {
            charge(1);
            self.jumps[label] = [(NONE, false); 2];
            self.depth[label] = 0;
            self.marked[label] = false;
        }
        charge(b.label_inst.len().saturating_sub(self.jumps.len()));
        self.jumps.resize(b.label_inst.len(), [(NONE, false); 2]);
        self.depth.resize(b.label_inst.len(), 0);
        self.marked.resize(b.label_inst.len(), false);
        self.arms.clear();
        self.hit.clear();
        self.scopes.clear();
    }

    /// Points a `Break` to `x`'s label, if it has one, at a new state, a
    /// copy of `from` or empty, and a `Continue` at state `cont`; the
    /// label's states before.
    fn open(&mut self, topo: &Topology, x: u32, from: Option<usize>, cont: u32) -> Jumps {
        let label = topo.label_of[x as usize] as usize;
        if label >= self.jumps.len() {
            return [(NONE, false); 2];
        }
        if !self.marked[label] {
            self.marked[label] = true;
            self.touched.push(label);
        }
        self.depth[label] = u32_of(self.scopes.len());
        let at = u32_of(self.arena.alloc(from));
        std::mem::replace(&mut self.jumps[label], [(at, false), (cont, false)])
    }

    /// Gives `x`'s label back its states `old` and frees the states from
    /// `first` on.
    fn restore(&mut self, topo: &Topology, x: u32, old: Jumps, first: usize) {
        let label = topo.label_of[x as usize] as usize;
        if label < self.jumps.len() {
            self.jumps[label] = old;
        }
        self.arena.free(first);
    }
}

/// A backward analysis over the structured control flow ([`backward`]):
/// one bit per fact in state `live` of `s`, joins are unions ("on any
/// path"). The analysis gives each instruction's transfer; the walk gives
/// the paths. Transfers must only generate/kill fixed facts independently;
/// inspecting live facts may record observations but must not change the
/// transfer. The solver composes block transfers with zero/one probes.
pub(crate) trait Backward {
    /// Transfer probes set/clear facts without recording observations.
    /// Observations run once, in lexical order, at the solved fixed point.
    /// Reset any lexical callback stack at the start of each pass.
    fn recording(&mut self, record: bool);
    /// Instruction `x` over `live`, what holds after it, before the walk
    /// enters its blocks: what it defines and writes.
    fn stmt(&mut self, b: &Body, x: u32, s: &mut BitArena, live: usize);
    /// A use of value `v`: an operand of an instruction, which it reads
    /// before it runs any block, or a block's tail at the block's end.
    fn uses(&mut self, b: &Body, v: u32, s: &mut BitArena, live: usize);
    /// What else `x` reads, after its operands' uses.
    fn reads(&mut self, _: &Body, _x: u32, _s: &mut BitArena, _live: usize) {}
    /// `x` over `live` once the walk has been through the blocks it runs,
    /// before its operands' uses: what holds before it runs them.
    fn ran(&mut self, _: &Body, _x: u32, _s: &mut BitArena, _live: usize) {}
    /// Block `blk` over `live`, the state at its start: observation only.
    fn enter(&mut self, _: &Body, _blk: u32, _s: &mut BitArena, _live: usize) {}
    /// Root block `blk`'s end, where a path falls out of its sub-body: what
    /// the caller reads there.
    fn end(&mut self, _: &Body, _blk: u32, _s: &mut BitArena, _live: usize) {}
}

/// Walks each sub-body of `b` backward, from nothing live at its end, with
/// the states in `s`.
pub(crate) fn backward<A: Backward>(b: &Body, s: &mut Flow, a: &mut A) {
    // Sub-bodies have separate control-flow graphs and empty exit states,
    // like separate MIR bodies in rustc. Do not keep their solved matrices
    // alive together just because hd stores their instructions together.
    for &root in &b.sub_root {
        backward_blocks(b, s, a, &[root]);
    }
}

/// Walks each block of `roots` backward, from nothing live at its end, with
/// the states in `s`.
pub(crate) fn backward_blocks<A: Backward>(b: &Body, s: &mut Flow, a: &mut A, roots: &[u32]) {
    backward::run(b, s, a, roots);
}

/// The blocks a switch with record `w` may run: each case's, then the
/// default's.
fn cases(b: &Body, w: u32) -> impl Iterator<Item = u32> + '_ {
    let r = b.record(w);
    let (cases, default) = r.split_at(r.len().saturating_sub(1));
    cases.iter().skip(1).step_by(2).chain(default).copied()
}

/// Where a forward walk starts the cleanup suites of a `Scope`.
pub enum Suites {
    /// From the body's end, where a path reaches it. The scope's value is
    /// the union of the body's end and every suite's end (`union`), or the
    /// last suite's end that a path falls out of.
    FromEnd { union: bool },
    /// From the union of the states at the body's exits: its end and each
    /// jump that leaves it. The scope's value is the union of the body's
    /// end and every suite's end.
    FromExits,
}

/// A forward analysis over the structured control flow ([`forward`]):
/// one bit per fact in state `st` of `s`, joins are unions ("on any
/// path"). The analysis gives each instruction's transfer; the walk gives
/// the paths.
pub trait Forward {
    const SUITES: Suites;
    /// What a loop's `Break`s carry joins over every round, not only the
    /// last round's.
    const ALL_ROUNDS: bool = false;
    /// Instruction `x` over `st`, unless it runs blocks: a jump before it
    /// leaves.
    fn stmt(&mut self, b: &Body, x: u32, s: &mut BitArena, st: usize);
    /// The operands of `x`, which runs blocks, before it runs them.
    fn enter(&mut self, b: &Body, x: u32, s: &mut BitArena, st: usize);
    /// A switch's selected block, or an `If`'s (`NONE` for an absent arm),
    /// before any instruction in that block.
    fn case(&mut self, _: &Body, _x: u32, _blk: u32, _s: &mut BitArena, _st: usize) {}
    /// `x`'s own value, where a path falls out of the blocks it runs.
    fn leave(&mut self, _: &Body, _x: u32, _s: &mut BitArena, _st: usize) {}
    /// Block `blk`'s tail at its end, where the instruction that runs it
    /// has a value.
    fn tail(&mut self, _: &Body, _blk: u32, _s: &mut BitArena, _st: usize) {}
    /// `x` goes round loop `lp` again: a `Continue`, or the end of the
    /// loop's body (`x == lp`).
    fn back(&mut self, _: &Body, _x: u32, _lp: u32, _s: &mut BitArena, _st: usize) {}
    /// `Return` `x` leaves the sub-body.
    fn exit(&mut self, _: &Body, _x: u32, _s: &mut BitArena, _st: usize) {}
    /// Suspension point `x`'s cancel exit, from `st`: the point's value
    /// is never made on it.
    fn cancel(&mut self, _: &Body, _x: u32, _s: &mut BitArena, _st: usize) {}
    /// Whether member `x` of a block is gone and the walk skips it.
    fn skip(&self, _x: u32) -> bool {
        false
    }
    /// The walk enters a scope's cleanup suites (`true`), or leaves them.
    fn suites(&mut self, _inside: bool) {}
}

/// Walks block `blk` of `b` forward from state `st` of `s`; false when no
/// path falls out of its end.
pub fn forward<A: Forward>(
    b: &Body,
    topo: &Topology,
    s: &mut Flow,
    a: &mut A,
    blk: u32,
    st: usize,
) -> bool {
    s.reset(b);
    forward::run(b, topo, s, a, blk, st)
}

#[cfg(test)]
pub(crate) mod work {
    use std::cell::Cell;
    thread_local! { static COUNT: Cell<Option<usize>> = const { Cell::new(None) }; }
    thread_local! { static STORAGE: Cell<Option<usize>> = const { Cell::new(None) }; }
    pub(super) fn storage(bytes: usize) {
        STORAGE.with(|peak| {
            if let Some(before) = peak.get() {
                peak.set(Some(before.max(bytes)));
            }
        });
    }
    pub(crate) fn storage_peak<T>(run: impl FnOnce() -> T) -> (T, usize) {
        let outer = STORAGE.with(|peak| peak.replace(Some(0)));
        let result = run();
        let peak = STORAGE.with(|peak| peak.replace(outer).unwrap_or(0));
        (result, peak)
    }
    pub(super) fn add(amount: usize) {
        COUNT.with(|count| {
            if let Some(n) = count.get() {
                count.set(Some(n + amount));
            }
        });
    }
    pub(crate) fn measure<T>(run: impl FnOnce() -> T) -> (T, usize) {
        COUNT.with(|count| count.set(Some(0)));
        let result = run();
        let work = COUNT.with(|count| count.replace(None).unwrap_or(0));
        (result, work)
    }
}
