//! Where each stack value of a body comes from (#3302): a forward scan
//! answers what four backward walks each rebuilt from the instructions'
//! stack effects, as the block structure ([`super::Structure`], #3276)
//! answers where each label goes.
//!
//! A run is a straight line of one block: it ends at a branch, at an arm's
//! edge and at an instruction of no known stack effect ([`facts::stack`]).
//! Two scans read two kinds of run, and a rule builds the one it asks:
//!
//! - [`Starts`] reads operand runs, where a nested block counts as one
//!   instruction, which pops its `if`'s test and pushes its results. Per
//!   position it keeps the stack height, and per height the last position
//!   that started at it and the last that took the stack below it, so the
//!   start of the run that pushes the top value ([`Starts::start`]) and
//!   whether a stretch keeps the stack level ([`Starts::level`]) are
//!   lookups. A stretch for [`Starts::level`] may hold only panic guards
//!   ([`super::guard_end`]) of the nested blocks;
//! - [`Producers`] reads value runs, which every block edge ends. Its
//!   stack is a persistent list, one node per pushed value naming its
//!   producer, so the producer of any value ([`Producers::producer`]) is
//!   a walk down the list, a `local.tee` passing its operand's node on. A
//!   scalar `if`'s `end` starts the run after it with a join node.
//!
//! A query takes the bound its walk had (`OPERAND_REACH`,
//! `PRODUCER_REACH`, `SINGLE_USE_REACH`), so what the rules rewrite is
//! what the walks found. A scan is linear in the body; each query is
//! constant time, a producer's linear in its depth.
use super::{Arity, I, Ins, facts};
use crate::module::Symbols;
use wasm_encoder::BlockType;

const NONE: u32 = u32::MAX;

fn word(x: usize) -> u32 {
    u32::try_from(x).unwrap_or(NONE)
}

/// What a block's `end` does in the run around it: the test it pops and
/// the results it pushes; `None` for a block of a type index.
fn block_effect(opener: &Ins) -> Option<(u32, u32)> {
    let (test, bt) = match *opener {
        Ins::Op(I::If(bt)) => (1, bt),
        Ins::Op(I::Block(bt) | I::Loop(bt)) => (0, bt),
        _ => return None,
    };
    match bt {
        BlockType::Empty => Some((test, 0)),
        BlockType::Result(_) => Some((test, 1)),
        BlockType::FunctionType(_) => None,
    }
}

/// The stack effect of straight-line instruction `ins`; `None` when it
/// ends a run.
fn straight(ins: &Ins, arity: &Arity, symbols: &Symbols) -> Option<(u32, u32)> {
    let (pops, pushes) = facts::stack(ins, arity, symbols)?;
    (!facts::facts(ins).ends_run()).then(|| (word(pops), word(pushes)))
}

/// One position of an operand run.
#[derive(Clone, Copy)]
struct Row {
    /// The start of the run that pushes the top value before it.
    start: u32,
    /// The stack height before it.
    height: u32,
    /// The last earlier position of the run that took the stack below
    /// its height.
    dipped: u32,
    /// The run's first position.
    run: u32,
    /// The first position after the run's last nested block that is not
    /// a panic guard.
    wall: u32,
}

/// One body's operand runs.
pub struct Starts {
    /// One row more than the body: the stack after its last instruction.
    rows: Vec<Row>,
}

/// One block's operand run in progress. Its per-height tables are the
/// tail of the scan's shared ones from `base`: an inner block's sit after
/// its outer's and go at its `end`.
struct Frame {
    opener: usize,
    height: u32,
    run: u32,
    wall: u32,
    base: usize,
}

/// The per-height tables of the open frames.
#[derive(Default)]
struct Tables {
    /// The last position of the run that started at each height.
    last: Vec<u32>,
    /// The last position of the run that took the stack below each
    /// height.
    dip: Vec<u32>,
}

impl Frame {
    const fn new(opener: usize, run: u32, base: usize) -> Self {
        Self {
            opener,
            height: 0,
            run,
            wall: run,
            base,
        }
    }

    /// A new run from position `at`.
    const fn restart(&mut self, at: u32) {
        self.height = 0;
        self.run = at;
        self.wall = at;
    }

    /// Instruction `at` pops `pops` and pushes `pushes`.
    fn apply(&mut self, t: &mut Tables, at: u32, pops: u32, pushes: u32) {
        let low = self.height.checked_sub(pops);
        let from = self.base + low.map_or(0, |l| l as usize + 1);
        let to = self.base + self.height as usize;
        if t.dip.len() <= to {
            t.dip.resize(to + 1, NONE);
        }
        if from <= to {
            t.dip[from..=to].fill(at);
        }
        self.height = low.unwrap_or(0) + pushes;
    }

    /// The entry of table `of` for height `h`, if this run wrote it.
    fn get(&self, of: &[u32], h: u32) -> u32 {
        let k = of.get(self.base + h as usize).copied().unwrap_or(NONE);
        if k != NONE && k >= self.run { k } else { NONE }
    }
}

impl Starts {
    /// Scans `body` once.
    #[must_use]
    pub fn new(body: &[Ins], arity: &Arity, symbols: &Symbols) -> Self {
        let mut rows = Vec::with_capacity(body.len() + 1);
        let mut t = Tables::default();
        let mut frames = vec![Frame::new(usize::MAX, 0, 0)];
        for (at, ins) in body.iter().map(Some).chain([None]).enumerate() {
            let p = word(at);
            let Some(f) = frames.last_mut() else { break };
            let mut start = NONE;
            if let Some(y) = f.height.checked_sub(1) {
                let k = f.get(&t.last, y);
                let dip = f.get(&t.dip, y);
                if k != NONE && (dip == NONE || dip < k) {
                    start = k;
                }
            }
            rows.push(Row {
                start,
                height: f.height,
                dipped: f.get(&t.dip, f.height),
                run: f.run,
                wall: f.wall,
            });
            let h = f.base + f.height as usize;
            if t.last.len() <= h {
                t.last.resize(h + 1, NONE);
            }
            t.last[h] = p;
            let Some(ins) = ins else { break };
            match ins {
                Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) => {
                    let base = t.last.len().max(t.dip.len());
                    frames.push(Frame::new(at, p.saturating_add(1), base));
                }
                Ins::Op(I::Else) => f.restart(p.saturating_add(1)),
                Ins::Op(I::End) => {
                    if frames.len() == 1 {
                        continue;
                    }
                    let Some(inner) = frames.pop() else { break };
                    t.last.truncate(inner.base);
                    t.dip.truncate(inner.base);
                    let o = inner.opener;
                    let Some(f) = frames.last_mut() else { break };
                    match block_effect(&body[o]) {
                        Some((test, results)) => {
                            f.apply(&mut t, word(o), test, results);
                            if test == 0 || results != 0 || super::guard_end(body, o) != Some(at) {
                                f.wall = p.saturating_add(1);
                            }
                        }
                        None => f.restart(p.saturating_add(1)),
                    }
                }
                _ => match straight(ins, arity, symbols) {
                    Some((pops, pushes)) => f.apply(&mut t, p, pops, pushes),
                    None => f.restart(p.saturating_add(1)),
                },
            }
        }
        Self { rows }
    }

    /// The start of the operand run before `at` that pushes the top value
    /// `at` takes and reaches no stack value below, at most `reach`
    /// instructions back: the place a block can open around both.
    #[must_use]
    pub fn start(&self, at: usize, reach: usize) -> Option<usize> {
        let k = self.rows.get(at)?.start;
        (k != NONE && at - k as usize <= reach).then_some(k as usize)
    }

    /// Whether `k + 1` to `j`, at most `reach` apart and of one operand
    /// run with no nested block but panic guards, leaves the stack as it
    /// found it without reaching below; `None` when they are not such a
    /// stretch.
    #[must_use]
    pub fn level(&self, k: usize, j: usize, reach: usize) -> Option<bool> {
        let from = k + 1;
        if j.checked_sub(k)? > reach || from > j {
            return None;
        }
        let (a, b) = (self.rows.get(from)?, self.rows.get(j)?);
        if a.run != b.run || b.wall as usize > from {
            return None;
        }
        Some(a.height == b.height && (b.dipped == NONE || (b.dipped as usize) < from))
    }
}

/// [`Starts`] of a body, scanned at the first query: a rule that asks
/// at few sites pays one scan, and one that asks nothing none.
pub struct Lazy<'a> {
    body: &'a [Ins],
    arity: &'a Arity,
    symbols: &'a Symbols,
    built: std::cell::OnceCell<Starts>,
}

impl<'a> Lazy<'a> {
    #[must_use]
    pub const fn new(body: &'a [Ins], arity: &'a Arity, symbols: &'a Symbols) -> Self {
        Self {
            body,
            arity,
            symbols,
            built: std::cell::OnceCell::new(),
        }
    }

    fn get(&self) -> &Starts {
        self.built
            .get_or_init(|| Starts::new(self.body, self.arity, self.symbols))
    }

    /// [`Starts::start`].
    pub fn start(&self, at: usize, reach: usize) -> Option<usize> {
        self.get().start(at, reach)
    }

    /// [`Starts::level`].
    pub fn level(&self, k: usize, j: usize, reach: usize) -> Option<bool> {
        self.get().level(k, j, reach)
    }
}

/// A value on a value run's stack.
#[derive(Clone, Copy)]
struct Node {
    /// Its producer's position; [`NONE`] for a value from before the run.
    at: u32,
    /// Which of the producer's results it is; [`JOIN`] for the result of
    /// the `if` whose `end` is at `at`.
    result: u32,
    below: u32,
}

const JOIN: u32 = u32::MAX;

/// What [`Producers::producer`] finds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// The instruction at a position, and which of its results.
    At(usize, usize),
    /// The result of the `if` whose `end` is at a position.
    Join(usize),
}

/// One body's value runs.
pub struct Producers {
    /// Per position, and one past the body, the top node before it.
    top: Vec<u32>,
    nodes: Vec<Node>,
}

impl Producers {
    /// Scans `body` once.
    #[must_use]
    pub fn new(body: &[Ins], arity: &Arity, symbols: &Symbols) -> Self {
        let mut s = Self {
            top: Vec::with_capacity(body.len() + 1),
            nodes: Vec::new(),
        };
        let mut top = NONE;
        let mut openers = Vec::new();
        for (at, ins) in body.iter().enumerate() {
            s.top.push(top);
            let p = word(at);
            top = match ins {
                Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) => {
                    openers.push(at);
                    NONE
                }
                Ins::Op(I::Else) => NONE,
                Ins::Op(I::End) => match openers.pop().and_then(|o| block_effect(&body[o])) {
                    Some((_, 1)) => s.push(p, JOIN, NONE),
                    _ => NONE,
                },
                // The value a tee pushes is its operand's.
                Ins::Op(I::LocalTee(_)) if top != NONE => top,
                Ins::Op(I::LocalTee(_)) => s.push(NONE, 0, NONE),
                _ => match straight(ins, arity, symbols) {
                    Some((pops, pushes)) => {
                        for _ in 0..pops {
                            top = s.below(top);
                        }
                        for r in 0..pushes {
                            top = s.push(p, r, top);
                        }
                        top
                    }
                    None => NONE,
                },
            };
        }
        s.top.push(top);
        s
    }

    fn push(&mut self, at: u32, result: u32, below: u32) -> u32 {
        let id = word(self.nodes.len());
        self.nodes.push(Node { at, result, below });
        id
    }

    fn below(&self, node: u32) -> u32 {
        self.nodes.get(node as usize).map_or(NONE, |n| n.below)
    }

    /// [`Self::producer`] of an instruction: its position and which of
    /// its results.
    #[must_use]
    pub fn at(&self, at: usize, depth: usize, reach: usize) -> Option<(usize, usize)> {
        match self.producer(at, depth, reach)? {
            Source::At(p, r) => Some((p, r)),
            Source::Join(_) => None,
        }
    }

    /// The producer of the value `depth` places below the top before
    /// `at`, in its value run, at most `reach` instructions back.
    #[must_use]
    pub fn producer(&self, at: usize, depth: usize, reach: usize) -> Option<Source> {
        let mut node = *self.top.get(at)?;
        for _ in 0..depth {
            node = self.below(node);
        }
        let n = self.nodes.get(node as usize)?;
        if n.at == NONE || at - n.at as usize > reach {
            return None;
        }
        Some(if n.result == JOIN {
            Source::Join(n.at as usize)
        } else {
            Source::At(n.at as usize, n.result as usize)
        })
    }
}
