//! Off-band source origins. They never participate in optimization or encoding.

use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

use crate::tir::own::Reason;
use hd_base::wire::Reader;

use crate::wasm::views::{CountAction, CountOperation};

/// Source origins of one final Wasm function, including generated functions.
#[derive(Clone, Debug)]
pub struct FunctionOrigins {
    pub index: u32,
    pub name: String,
    /// The source TIR item's stable path; generated runtime helpers have none.
    pub item: Option<String>,
    /// An instance's type arguments, each by its printed name (`i32`,
    /// `main.Body`); empty for a function of no type parameter.
    pub type_args: Vec<String>,
    /// Origins before module optimization/lowering, for pass regression checks.
    pub before_opt: Vec<Option<u32>>,
    /// Count/free operations that survived optimization, with source type labels.
    pub counts: Vec<CountOperation>,
    /// One entry per encoded instruction, including the final implicit `end`.
    pub instructions: Vec<InstructionOrigin>,
    /// Each Wasm local's name, by index, parameters first: TIR local `N`
    /// as `$N` (`$N.K` for its `K`th value when it has several), a role
    /// (`frame`, `env`, `ctx`, `providerN`, `providerN.vtable`,
    /// `args`), or `None` for a temporary.
    pub locals: Vec<Option<String>>,
    /// Each static data address the body pushes, with what it holds.
    pub statics: Vec<(u32, StaticData)>,
    /// Each global the body names: its index and its name.
    pub globals: Vec<(u32, String)>,
}

/// What a static data address holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StaticData {
    /// Bytes, such as a string literal's.
    Bytes(Vec<u8>),
    /// A named object: `empty-object`, `empty-buffer`, `""`, or the path
    /// of the top-level binding a static slot holds.
    Named(String),
    /// A vtable: the function index of each slot.
    VTable(Vec<u32>),
}

/// One encoded instruction's offset and originating TIR instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InstructionOrigin {
    /// Byte offset within the function body, including its local declarations.
    pub offset: u32,
    /// An instruction of `FunctionOrigins::item`, resolvable through its syntax map.
    pub origin: Option<u32>,
}

/// What the linker says of each function (`selfhost/src/link/origins.hd`),
/// which is next in `r`; `None` when it does not read.
pub fn read_origins(r: &mut Reader<'_>) -> Option<Vec<FunctionOrigins>> {
    let functions = all(r, |r| {
        Some(FunctionOrigins {
            index: r.u32(),
            name: text(r),
            item: maybe(r, text)?,
            type_args: all(r, |r| Some(text(r)))?,
            before_opt: all(r, |r| maybe(r, Reader::u32))?,
            counts: all(r, count)?,
            instructions: all(r, |r| {
                Some(InstructionOrigin {
                    offset: r.u32(),
                    origin: maybe(r, Reader::u32)?,
                })
            })?,
            locals: all(r, |r| maybe(r, text))?,
            statics: all(r, |r| Some((r.u32(), held(r)?)))?,
            globals: all(r, |r| Some((r.u32(), text(r))))?,
        })
    })?;
    r.ok().then_some(functions)
}

fn all<T>(r: &mut Reader<'_>, mut one: impl FnMut(&mut Reader<'_>) -> Option<T>) -> Option<Vec<T>> {
    (0..r.count()).map(|_| one(r)).collect()
}

#[allow(clippy::option_option, reason = "the outer is a read that failed")]
fn maybe<'b, T>(r: &mut Reader<'b>, one: impl FnOnce(&mut Reader<'b>) -> T) -> Option<Option<T>> {
    match r.u8() {
        0 => Some(None),
        1 => Some(Some(one(r))),
        _ => None,
    }
}

fn text(r: &mut Reader<'_>) -> String {
    r.str().to_owned()
}

fn count(r: &mut Reader<'_>) -> Option<CountOperation> {
    Some(CountOperation {
        offset: r.u32(),
        origin: maybe(r, Reader::u32)?,
        action: match r.u8() {
            0 => CountAction::Retain,
            1 => CountAction::Release,
            2 => CountAction::Free,
            _ => return None,
        },
        subject: text(r),
        reason: match r.u8() {
            0 => Reason::Stored,
            1 => Reason::SecondOwner,
            2 => Reason::LastUse,
            3 => Reason::Overwritten,
            4 => Reason::Cancelled,
            6 => Reason::PointerLoan,
            7 => Reason::ByDesign,
            8 => Reason::Conservative(kept(r.str())),
            _ => return None,
        },
    })
}

fn held(r: &mut Reader<'_>) -> Option<StaticData> {
    Some(match r.u8() {
        0 => StaticData::Bytes(r.blob().to_vec()),
        1 => StaticData::Named(text(r)),
        2 => StaticData::VTable(all(r, |r| Some(r.u32()))?),
        _ => return None,
    })
}

/// A compiler-written reason (`Reason::Conservative`): each distinct one is
/// kept once for the process, so their number is that of the literals in the
/// compiler, however many functions are read.
fn kept(reason: &str) -> &'static str {
    static KEPT: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = kept.get(reason) {
        return known;
    }
    let new: &'static str = Box::leak(reason.to_owned().into_boxed_str());
    kept.insert(new);
    new
}
