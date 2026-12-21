//! The link's body verifier (#3299): after each phase of the table
//! (`hd_opt::steps::phases`), in builds that verify, each function's body
//! has the properties the table says hold there. Every body has no
//! emission marker, a stack height that each instruction, block, branch
//! and the function's results agree with, and only its own locals; once
//! wide signatures are lowered, none is wider than [`crate::wide::WIDTH`];
//! once tail calls are lowered, a marked call is a `return_call` whose
//! results are the function's.
//!
//! The heights follow the Wasm validation algorithm's operand stack, with
//! each control frame's height and an unreachable frame's polymorphic
//! stack, as wasmparser's operator validator does without the types. A
//! call whose callee's arity is not known yet (an instance defined later)
//! leaves its frame polymorphic, as `unreachable` does, so the check is
//! exact wherever every callee is known, and never refuses a valid body.
//!
//! Cost: one pass over a body, O(instructions), in a build that verifies;
//! a build that does not tests one flag per phase.

use std::sync::Mutex;

use hd_base::{NotImplemented, Stage, StageResult};
use hd_opt::steps::Gates;
use hd_opt::steps::phases::{Order, Phase, prop};
use wasm_encoder::BlockType;

use crate::module::{Count, Func, Ins, Sym, SymId, Symbols};
use crate::op::{Op as I, simd};

/// The arity of each function the link has, by symbol, where known.
pub(crate) type Arity = crate::opt::Arity;

/// What a call of each symbol pops and pushes, where its function is
/// known.
pub(crate) type Funcs<'a> = &'a dyn Fn(SymId) -> Option<(usize, usize)>;

/// What a call of `id` pops and pushes: its function's, else what its
/// symbol declares.
fn callee(symbols: &Symbols, funcs: Funcs<'_>, id: SymId) -> Option<(usize, usize)> {
    if let Some(known) = funcs(id) {
        return Some(known);
    }
    match &*symbols.get(id) {
        Sym::Helper(h) => Some(crate::rt::arity(h)),
        Sym::Import(im) => Some((im.params.len(), im.results.len())),
        Sym::Shim(_, _, width, _) => Some((*width as usize, 0)),
        Sym::CellDrop(_) => Some((1, 0)),
        Sym::Inst(_) | Sym::Part(..) => None,
    }
}

/// The verifier of one link: the properties along the table for its
/// gates, and the first body that lacked them.
pub(crate) struct Check {
    order: Option<Order>,
    failed: Mutex<Option<String>>,
}

impl Check {
    /// The check of a link with `gates`: off unless the build verifies.
    ///
    /// # Errors
    /// A compiler bug: a phase the gates run where the table's order
    /// does not give the properties it requires.
    pub(crate) fn new(gates: &Gates) -> StageResult<Self> {
        let order = if gates.verifies() {
            Some(
                hd_opt::steps::phases::order(gates)
                    .map_err(|e| NotImplemented::bug(Stage::Link, e))?,
            )
        } else {
            None
        };
        Ok(Self {
            order,
            failed: Mutex::new(None),
        })
    }

    /// Whether the link verifies.
    pub(crate) const fn on(&self) -> bool {
        self.order.is_some()
    }

    /// Checks function `f` as `phase` left it, whose callees have
    /// `arity`; the first failure is kept for [`Check::result`].
    pub(crate) fn after(&self, phase: Phase, f: &Func, arity: &Arity) {
        let Some(order) = &self.order else { return };
        let funcs = |id: SymId| arity.get(id.idx()).copied().flatten();
        if let Err(e) = body(f, order.after(phase), &funcs) {
            let mut failed = self
                .failed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            failed.get_or_insert_with(|| {
                format!(
                    "after phase {}, function {}: {e}",
                    phase.info().name,
                    f.name
                )
            });
        }
    }

    /// The first failure since the last call, as a compiler bug.
    ///
    /// # Errors
    /// A body that lacked a property the table says it has.
    pub(crate) fn result(&self) -> StageResult<()> {
        let failed = self
            .failed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        failed.map_or(Ok(()), |e| Err(NotImplemented::bug(Stage::Link, e)))
    }
}

/// One control frame: the height below its operands, its label's arity,
/// its results, and whether its stack is polymorphic (code after a branch,
/// `return` or `unreachable`).
struct Frame {
    height: usize,
    label: usize,
    results: usize,
    kind: Kind,
    polymorphic: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Body,
    Block,
    Loop,
    If,
    Else,
}

struct Stack {
    frames: Vec<Frame>,
    height: usize,
}

impl Stack {
    fn top(&mut self) -> Result<&mut Frame, String> {
        self.frames
            .last_mut()
            .ok_or_else(|| "code after the body's end".to_owned())
    }

    fn pop(&mut self, n: usize) -> Result<(), String> {
        let height = self.height;
        let top = self.top()?;
        if height >= top.height + n {
            self.height -= n;
        } else if top.polymorphic {
            self.height = top.height;
        } else {
            return Err(format!("pops {n} of {} operands", height - top.height));
        }
        Ok(())
    }

    fn push(&mut self, n: usize) {
        self.height += n;
    }

    /// Nothing after here is reached: the frame's stack is polymorphic.
    fn unreachable(&mut self) -> Result<(), String> {
        let top = self.top()?;
        top.polymorphic = true;
        self.height = top.height;
        Ok(())
    }

    /// The arity of the label `depth` frames out.
    fn label(&self, depth: u32) -> Result<usize, String> {
        let k = (self.frames.len().checked_sub(1))
            .and_then(|last| last.checked_sub(depth as usize))
            .ok_or_else(|| format!("a branch {depth} frames out of {}", self.frames.len()))?;
        Ok(self.frames[k].label)
    }

    /// The frame on top ends with its results on the stack.
    fn ends(&mut self) -> Result<(), String> {
        let height = self.height;
        let top = self.top()?;
        let want = top.height + top.results;
        if height > want || (height < want && !top.polymorphic) {
            return Err(format!(
                "ends with {} values, not {}",
                height - top.height,
                top.results
            ));
        }
        Ok(())
    }

    fn open(&mut self, kind: Kind, bt: BlockType) -> Result<(), String> {
        let results = match bt {
            BlockType::Empty => 0,
            BlockType::Result(_) => 1,
            BlockType::FunctionType(_) => {
                return Err("a block of a function type, which the link never writes".into());
            }
        };
        self.frames.push(Frame {
            height: self.height,
            label: if kind == Kind::Loop { 0 } else { results },
            results,
            kind,
            polymorphic: false,
        });
        Ok(())
    }
}

/// Checks body `f` against `props` (`hd_opt::steps::phases::prop`), with
/// callees of `arity`.
///
/// # Errors
/// The first instruction that breaks one, by its position.
pub(crate) fn body(f: &Func, props: u8, funcs: Funcs<'_>) -> Result<(), String> {
    if f.raw.is_some() {
        return Ok(());
    }
    let width = crate::wide::WIDTH;
    if props & prop::WIDE_LOWERED != 0 && (f.results.len() > width || f.params.len() > width + 1) {
        return Err(format!(
            "a signature of {} parameters and {} results after wide lowering",
            f.params.len(),
            f.results.len()
        ));
    }
    let locals = f.params.len() + f.locals.len();
    let tails = props & prop::FINAL != 0;
    let mut s = Stack {
        frames: vec![Frame {
            height: 0,
            label: f.results.len(),
            results: f.results.len(),
            kind: Kind::Body,
            polymorphic: false,
        }],
        height: 0,
    };
    for (k, ins) in f.body.iter().enumerate() {
        step(f, &mut s, ins, (locals, tails), funcs)
            .map_err(|e| format!("at {k} ({ins:?}): {e}"))?;
    }
    if s.frames.len() != 1 {
        return Err(format!("{} blocks left open", s.frames.len() - 1));
    }
    s.ends().map_err(|e| format!("the body {e}"))
}

fn step(
    f: &Func,
    s: &mut Stack,
    ins: &Ins,
    (locals, tails): (usize, bool),
    funcs: Funcs<'_>,
) -> Result<(), String> {
    let (pops, pushes) = match *ins {
        Ins::LoadAll | Ins::SpillBase => return Err("an emission marker left".into()),
        Ins::Call(id, site) | Ins::Count(Count { to: id, .. }, site) => {
            let Some((params, results)) = callee(&f.symbols, funcs, id) else {
                // An instance defined later: from here its frame's
                // heights are not known.
                return s.unreachable();
            };
            if tails && site.tail {
                return tail(f, s, params, results);
            }
            (params, results)
        }
        Ins::CallIndirect(sig, site) => {
            let signature = f.symbols.signature(sig);
            let (params, results) = (signature.0.len() + 1, signature.1.len());
            if tails && site.tail {
                return tail(f, s, params, results);
            }
            (params, results)
        }
        Ins::GlobalGet(_)
        | Ins::TableSlot(_)
        | Ins::Glue(_)
        | Ins::VTable(_)
        | Ins::Descriptor(..)
        | Ins::Static(_)
        | Ins::Static64(_) => (0, 1),
        Ins::GlobalSet(_) => (1, 0),
        Ins::DrainGlue(_) => (0, 0),
        Ins::Op(op) => return control(f, s, op, locals),
    };
    s.pop(pops)?;
    s.push(pushes);
    Ok(())
}

/// A `return_call`: it pops its arguments and returns the callee's
/// results as the function's.
fn tail(f: &Func, s: &mut Stack, params: usize, results: usize) -> Result<(), String> {
    if results != f.results.len() {
        return Err(format!(
            "a tail call of {results} results from a function of {}",
            f.results.len()
        ));
    }
    s.pop(params)?;
    s.unreachable()
}

fn control(f: &Func, s: &mut Stack, op: I, locals: usize) -> Result<(), String> {
    match op {
        I::Block(bt) => s.open(Kind::Block, bt),
        I::Loop(bt) => s.open(Kind::Loop, bt),
        I::If(bt) => {
            s.pop(1)?;
            s.open(Kind::If, bt)
        }
        I::Else => {
            s.ends()?;
            let top = s.top()?;
            if top.kind != Kind::If {
                return Err("an else outside an if".into());
            }
            top.kind = Kind::Else;
            top.polymorphic = false;
            s.height = top.height;
            Ok(())
        }
        I::End => {
            s.ends()?;
            let top = s.top()?;
            if top.kind == Kind::Body {
                return Err("an end of no block".into());
            }
            if top.kind == Kind::If && top.results != 0 {
                return Err("an if without else that has results".into());
            }
            let (height, results) = (top.height, top.results);
            s.frames.pop();
            s.height = height + results;
            Ok(())
        }
        I::Br(depth) => {
            let n = s.label(depth)?;
            s.pop(n)?;
            s.unreachable()
        }
        I::BrIf(depth) => {
            s.pop(1)?;
            let n = s.label(depth)?;
            s.pop(n)?;
            s.push(n);
            Ok(())
        }
        I::BrTable(list, default) => {
            s.pop(1)?;
            let n = s.label(default)?;
            for &depth in f.labels.get(list.0 as usize).map_or(&[][..], Vec::as_slice) {
                if s.label(depth)? != n {
                    return Err(format!("a table's label {depth} of another arity"));
                }
            }
            s.pop(n)?;
            s.unreachable()
        }
        I::Return => {
            s.pop(f.results.len())?;
            s.unreachable()
        }
        I::Unreachable => s.unreachable(),
        I::LocalGet(l) | I::LocalSet(l) | I::LocalTee(l) if l as usize >= locals => {
            Err(format!("local {l} of {locals}"))
        }
        other => {
            let (pops, pushes) = effect(other).ok_or("no stack effect known")?;
            s.pop(pops)?;
            s.push(pushes);
            Ok(())
        }
    }
}

/// What a straight-line `op` pops and pushes.
fn effect(op: I) -> Option<(usize, usize)> {
    if let Some(known) = crate::opt::op_effect(&op) {
        return Some(known);
    }
    Some(match op {
        I::AtomicFence => (0, 0),
        I::I32AtomicLoad(_) | I::I64AtomicLoad(_) => (1, 1),
        I::I32AtomicStore(_) | I::I64AtomicStore(_) => (2, 0),
        I::I32AtomicRmwAdd(_)
        | I::I32AtomicRmwSub(_)
        | I::I32AtomicRmwAnd(_)
        | I::I32AtomicRmwOr(_)
        | I::I32AtomicRmwXor(_)
        | I::I32AtomicRmwXchg(_)
        | I::I64AtomicRmwAdd(_)
        | I::I64AtomicRmwSub(_)
        | I::I64AtomicRmwAnd(_)
        | I::I64AtomicRmwOr(_)
        | I::I64AtomicRmwXor(_)
        | I::I64AtomicRmwXchg(_)
        | I::MemoryAtomicNotify(_) => (2, 1),
        I::I32AtomicRmwCmpxchg(_) | I::I64AtomicRmwCmpxchg(_) | I::MemoryAtomicWait32(_) => (3, 1),
        I::V128Const(..) => (0, 1),
        I::I8x16Shuffle(..) => (2, 1),
        I::SimdMem(code, _) => match code {
            simd::STORE | simd::STORE8_LANE..=simd::STORE64_LANE => (2, 0),
            0x54..=0x57 => (2, 1),
            _ => (1, 1),
        },
        I::Simd(code, _) => simd_effect(code)?,
        _ => return None,
    })
}

/// What SIMD128 instruction `code` (after the `0xfd` prefix) pops and
/// pushes, by the opcode map of the Wasm SIMD proposal.
fn simd_effect(code: u32) -> Option<(usize, usize)> {
    const UNARY: &[std::ops::RangeInclusive<u32>] = &[
        0x0f..=0x16,
        0x18..=0x19,
        0x1b..=0x1b,
        0x1d..=0x1d,
        0x1f..=0x1f,
        0x21..=0x21,
        0x4d..=0x4d,
        0x53..=0x53,
        0x5e..=0x64,
        0x67..=0x6a,
        0x74..=0x75,
        0x7a..=0x7a,
        0x7c..=0x81,
        0x83..=0x84,
        0x87..=0x8a,
        0x94..=0x94,
        0xa0..=0xa1,
        0xa3..=0xa4,
        0xa7..=0xaa,
        0xc0..=0xc1,
        0xc3..=0xc4,
        0xc7..=0xca,
        0xe0..=0xe1,
        0xe3..=0xe3,
        0xec..=0xed,
        0xef..=0xef,
        0xf8..=0xff,
    ];
    Some(match code {
        0x52 => (3, 1),
        c if UNARY.iter().any(|r| r.contains(&c)) => (1, 1),
        0x0e | 0x17 | 0x1a | 0x1c | 0x1e | 0x20 | 0x22 | 0x23..=0x4c | 0x4e..=0x51 => (2, 1),
        0x65..=0xf7 => (2, 1),
        _ => return None,
    })
}
