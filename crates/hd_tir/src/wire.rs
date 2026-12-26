//! The wire form of a body (`docs/compiler/data-structures.md` §3.18, §3.20.2;
//! `crates/hd_tir/DESIGN.md` §4.13.11): entry-local tables, then the columns,
//! with every run ID (item, type, type list, symbol) replaced by a table
//! row. The tables are per body, so the TIR hash is a function of the body
//! alone (reconciliation, SK-N9). An owned body, after the ownership
//! passes, adds their columns after the locations. Each column is listed
//! once, in [`columns!`], which makes the writer, the reader and
//! `Body::new`.
//!
//! Remapping knows the ID-carrying words of each tag. A tag whose words
//! are not mapped yet is refused with a structured error, never written
//! with run IDs. Only the `extra` records a body reaches are written
//! ([`compact`]), so a record a rebuild orphaned carries none either.

use hd_base::SliceSort as _;
use hd_base::wire::{Reader, Writer};
use hd_base::{
    DefId, Hash128, LocalId, NodeIdx, NotImplemented, PathId, Range32, Stage, StageResult, SubId,
    Symbol, hash128,
};
use hd_intern::{PathTable, ShardedInterner};
use hd_types::wire::{TableWriter, Tables, Told};
use hd_types::{InternPool, Ty, TyList};

use crate::ir::{
    Body, BodyKind, CaptureMode, ChoiceKind, Inlined, LoanField, LoanSlot, Op, Phase, Pointers,
    Storage, Tag, place,
};

/// The run's tables, which name the ids that a body holds.
pub type Names<'p> = (&'p InternPool, &'p PathTable, &'p ShardedInterner);

const KINDS: [BodyKind; 7] = [
    BodyKind::Fn,
    BodyKind::Init,
    BodyKind::TestCase,
    BodyKind::Fact,
    BodyKind::Default,
    BodyKind::DeriveInstance,
    BodyKind::Handle,
];

/// Where a word of `extra` holds an ID.
#[derive(Clone, Copy, Debug)]
pub(crate) enum IdWord {
    Def(usize),
    Ty(usize),
    List(usize),
}

impl IdWord {
    fn at(self) -> usize {
        match self {
            IdWord::Def(at) | IdWord::Ty(at) | IdWord::List(at) => at,
        }
    }
}

/// Where a word that points into `extra` sits ([`Reach::Span`]).
#[derive(Clone, Copy, Debug)]
enum Holder {
    /// Data word `k` of instruction `i`.
    Data(usize, usize),
    /// A footer payload word inside a reached record.
    Extra(u32),
    /// A sub-body's parameter record (`Body::sub_params`).
    SubParams(usize),
    /// The place word of a `CellFlag`, the constant row its one argument
    /// names ([`crate::ir::IntrinsicOp::CellFlag`]).
    Const(usize),
}

/// One reference of a body into `extra` ([`references`]).
#[derive(Clone, Copy, Debug)]
enum Reach {
    /// The word at `at` points at `start`, and the words `start..end` are
    /// what it reaches: a record with its length word, or a range.
    Span { at: Holder, start: u32, end: u32 },
    /// A word of a reached record that holds an ID.
    Id(IdWord),
}

/// The ID words of one instruction's records, as `extra` positions: those
/// of its place operands, then its tag's.
pub(crate) fn id_words(b: &Body, i: usize) -> StageResult<Vec<IdWord>> {
    let mut out = Vec::new();
    inst_refs(b, i, &mut |r| {
        if let Reach::Id(w) = r {
            out.push(w);
        }
    })?;
    Ok(out)
}

/// Every reference of `b` into `extra`, in first-reach order: each
/// instruction's place operands, then its records and their ID words,
/// then the columns that point into `extra`. The one enumeration of how a
/// word reaches a record: the ID remapper ([`body_id_words`]) and the
/// compaction ([`compact`]) both read it. A tag or record whose
/// references are not known is refused.
fn references(b: &Body, f: &mut dyn FnMut(Reach)) -> StageResult<()> {
    for i in 0..b.len() {
        inst_refs(b, i, f)?;
    }
    for (s, r) in b.sub_params.iter().enumerate() {
        // The range length, not the prefix word, defines its payload.
        // Empty ranges reach nothing, including a copied body's root.
        if r.len > 0 {
            let payload = bounded(b, r.start, 1)?;
            f(Reach::Span {
                at: Holder::SubParams(s),
                start: r.start,
                end: bounded(b, payload, r.len)?,
            });
        }
    }
    Ok(())
}

/// `start + len`, when the words `start..start + len` are in `extra`.
fn bounded(b: &Body, start: u32, len: u32) -> StageResult<u32> {
    start
        .checked_add(len)
        .filter(|&end| end as usize <= b.extra.len())
        .ok_or_else(|| NotImplemented::bug(Stage::ModuleFinish, "a TIR record past `extra`"))
}

/// The record at `at`, `[len, words...]`, held by `holder`.
fn record_span(b: &Body, holder: Holder, at: u32, f: &mut dyn FnMut(Reach)) -> StageResult<()> {
    let len = *b
        .extra
        .get(at as usize)
        .ok_or_else(|| NotImplemented::bug(Stage::ModuleFinish, "a TIR record past `extra`"))?;
    f(Reach::Span {
        at: holder,
        start: at,
        end: bounded(b, at, len.saturating_add(1))?,
    });
    Ok(())
}

/// A place record: its span, and a global root's `DefId` and `Ty`,
/// `[len, 1, def, ty, ...]`.
fn place_refs(b: &Body, holder: Holder, word: u32, f: &mut dyn FnMut(Reach)) -> StageResult<()> {
    record_span(b, holder, word, f)?;
    if b.extra.get(word as usize + 1) == Some(&place::ROOT_GLOBAL) {
        f(Reach::Id(IdWord::Def(word as usize + 2)));
        f(Reach::Id(IdWord::Ty(word as usize + 3)));
    }
    Ok(())
}

/// Instruction `i`'s references: its place operands' records and IDs,
/// then its other records, then their ID words.
fn inst_refs(b: &Body, i: usize, f: &mut dyn FnMut(Reach)) -> StageResult<()> {
    let tag = b.tags[i];
    let (oa, ob) = tag.operands();
    let sides = [(0, b.data[i][0], oa), (1, b.data[i][1], ob)];
    for (k, word, op) in sides {
        if op == Op::Place && word & place::BARE_LOCAL == 0 {
            place_refs(b, Holder::Data(i, k), word, f)?;
        }
    }
    for (k, word, op) in sides {
        // `ProviderGet` and `ItemRef` keep their IDs in one-word records
        // their meta word points at.
        let record = matches!(op, Op::Record | Op::Values | Op::Blocks)
            || (k == 0 && matches!(tag, Tag::ProviderGet | Tag::ItemRef));
        if record && word != crate::ir::NONE {
            record_span(b, Holder::Data(i, k), word, f)?;
        }
    }
    if let Some((c, word)) = b.cell_flag_place(i)
        && word & place::BARE_LOCAL == 0
    {
        place_refs(b, Holder::Const(c), word, f)?;
    }
    if let Some(footer) = b.call_footer(i)
        && let crate::ir::Providers::Pairs(r) = b.call_providers(i)
        && r.len > 0
    {
        f(Reach::Span {
            at: Holder::Extra(crate::ir::u32_of(footer + 1)),
            start: r.start,
            end: bounded(b, r.start, r.len)?,
        });
        for k in (0..r.len).step_by(2) {
            f(Reach::Id(IdWord::Ty((r.start + k) as usize)));
        }
    }
    tag_ids(b, i, f)
}

/// The ID words of instruction `i`'s tag-specific records.
fn tag_ids(b: &Body, i: usize, f: &mut dyn FnMut(Reach)) -> StageResult<()> {
    let [a, _] = b.data[i];
    let mut id = |w| f(Reach::Id(w));
    match b.tags[i] {
        Tag::Call | Tag::Await => {
            call_ids(b, a as usize + 1, &mut id)?;
        }
        Tag::Coerce if b.row_adaptation(i).is_some() => {
            id(IdWord::List(b.data[i][1] as usize + 2));
        }
        Tag::ProviderGet => id(IdWord::Ty(a as usize + 1)),
        // `With` and `ContextNew`: (key type, provider) pairs.
        Tag::With | Tag::ContextNew => {
            let n = b.extra.get(a as usize).copied().unwrap_or(0) as usize;
            for k in 0..n / 2 {
                id(IdWord::Ty(a as usize + 1 + 2 * k));
            }
        }

        Tag::DefaultCall => {
            id(IdWord::Def(a as usize + 1));
            id(IdWord::List(a as usize + 2));
        }
        // A generic local function's instantiation: its type arguments
        // are the record's fourth word; its optional fifth word carries
        // sparse enclosing arguments (`sub_flags::GENERIC`).
        Tag::Closure if b.is_instantiation(i) => {
            let at = b.data[i][1] as usize;
            id(IdWord::List(at + 4));
            if b.record(b.data[i][1]).len() == 5 {
                id(IdWord::List(at + 5));
            }
        }
        Tag::ItemRef => {
            id(IdWord::Def(a as usize + 1));
            id(IdWord::List(b.data[i][1] as usize + 1));
        }
        Tag::RefDyn | Tag::RefIdentity => {}
        // A global root's IDs are the place's ([`place_refs`]).
        Tag::Read | Tag::Store | Tag::Ref => {}
        // The ownership statements of an owned body (`write_body`): a
        // place's IDs are its own, and a count's record names a part of
        // the instruction it counts, no ID.
        Tag::Drop
        | Tag::LoanEnd
        | Tag::Retain
        | Tag::Release
        | Tag::FlagSet
        | Tag::FlagClear
        | Tag::Box
        | Tag::LoanBegin
        | Tag::LoanClose
        | Tag::OwnLoans => {}
        Tag::Prim
        | Tag::Vector
        | Tag::CallValue
        | Tag::AwaitValue
        | Tag::AwaitAll
        | Tag::Intrinsic
        | Tag::NewStruct
        | Tag::CopyStruct
        | Tag::NewVariant
        | Tag::NewTuple
        | Tag::Closure
        | Tag::Coerce
        | Tag::And
        | Tag::Or
        | Tag::Is
        | Tag::Block
        | Tag::Scope
        | Tag::Defer
        | Tag::If
        | Tag::Loop
        | Tag::Break
        | Tag::Continue
        | Tag::Return
        | Tag::Match
        | Tag::SwitchTag
        | Tag::SwitchInt
        | Tag::Guard
        | Tag::ToArm
        | Tag::Unreachable
        | Tag::Poison => {}
        other @ Tag::Hole => {
            return Err(NotImplemented::new(
                Stage::ModuleFinish,
                format!("wire form of TIR tag {}", other.name()),
            ));
        }
    }
    Ok(())
}

/// The ID words of a callee record starting at `at`.
fn call_ids(b: &Body, at: usize, id: &mut dyn FnMut(IdWord)) -> StageResult<()> {
    match b.extra.get(at) {
        Some(0) => {
            id(IdWord::Def(at + 1));
            id(IdWord::List(at + 2));
        }
        Some(1) => {
            id(IdWord::Def(at + 1));
            id(IdWord::Def(at + 2));
            id(IdWord::Ty(at + 3));
            id(IdWord::List(at + 4));
            // An impl choice and a trait-value choice carry the item's ID.
            if matches!(
                b.extra.get(at + 5),
                Some(&k) if k == ChoiceKind::Impl as u32 || k == ChoiceKind::TraitValue as u32
            ) {
                id(IdWord::Def(at + 6));
            }
        }
        _ => {
            return Err(NotImplemented::bug(
                Stage::ModuleFinish,
                "wire form of a malformed callee record",
            ));
        }
    }
    Ok(())
}

/// Every ID word of a body, in first-reach order, each position once:
/// instructions may share a place record, whose IDs are remapped once.
fn body_id_words(b: &Body) -> StageResult<Vec<IdWord>> {
    collect_words(b, |_, _, _| {})
}

/// Visit spans alongside the ID words so writing needs one walk of the
/// instruction records. A reader only needs the IDs.
fn collect_words(b: &Body, mut span: impl FnMut(Holder, u32, u32)) -> StageResult<Vec<IdWord>> {
    let mut seen = vec![false; b.extra.len()];
    let mut out = Vec::new();
    references(b, &mut |r| {
        // A word out of range is kept: the caller's lookup refuses it.
        if let Reach::Span { at, start, end } = r {
            span(at, start, end);
        } else if let Reach::Id(w) = r
            && !seen.get(w.at()).is_some_and(|&s| s)
        {
            if let Some(s) = seen.get_mut(w.at()) {
                *s = true;
            }
            out.push(w);
        }
    })?;
    Ok(out)
}

/// `b` with only the `extra` words its references reach ([`references`]),
/// laid out in first-reach order and every pointer renumbered. A rebuild
/// leaves records nothing reaches, such as an inlined call's callee
/// record, whose IDs no remapping sees; dropping them makes the wire form
/// a function of the body's content (#1423). Overlapping spans, a record
/// shared or a range inside one, move together.
fn compact(b: &Body) -> StageResult<(std::borrow::Cow<'_, Body>, Vec<IdWord>)> {
    let mut spans = Vec::new();
    let mut prefix = Some(0);
    let mut words = collect_words(b, |at, start, end| {
        spans.push((at, start, end));
        // Every span extends or lies inside the prefix reached so far.
        // Even overlapping runs are then already in first-reach order.
        prefix = prefix.filter(|&n| start <= n).map(|n| n.max(end));
    })?;
    if prefix.is_some_and(|n| n as usize == b.extra.len()) {
        return Ok((std::borrow::Cow::Borrowed(b), words));
    }
    // The reached intervals, by start: (start, end, first reach).
    let mut by_start: Vec<usize> = (0..spans.len()).collect();
    by_start.sort_stable_by_key(|&k| spans[k].1);
    let mut runs: Vec<(u32, u32, usize)> = Vec::new();
    for k in by_start {
        let (_, start, end) = spans[k];
        match runs.last_mut() {
            Some(run) if start < run.1 => {
                run.1 = run.1.max(end);
                run.2 = run.2.min(k);
            }
            _ => runs.push((start, end, k)),
        }
    }
    // Each interval's new start, in first-reach order.
    let mut order: Vec<usize> = (0..runs.len()).collect();
    order.sort_stable_by_key(|&r| runs[r].2);
    // cost: disjoint runs visit at most extra.len() words. The same
    // relocation table serves pointers and IDs, including shared records.
    let mut offsets = vec![crate::ir::NONE; b.extra.len()];
    let mut extra = Vec::with_capacity(b.extra.len());
    let mut next = 0;
    for &r in &order {
        let (start, end, _) = runs[r];
        for (old, new) in (start..end).zip(next..) {
            offsets[old as usize] = new;
        }
        next += end - start;
        extra.extend_from_slice(&b.extra[start as usize..end as usize]);
    }
    if extra == b.extra {
        return Ok((std::borrow::Cow::Borrowed(b), words));
    }
    let moved = |p: u32| offsets[p as usize];
    for word in &mut words {
        let (IdWord::Def(at) | IdWord::Ty(at) | IdWord::List(at)) = word;
        *at = offsets
            .get(*at)
            .copied()
            .filter(|&to| to != crate::ir::NONE)
            .ok_or_else(|| {
                NotImplemented::bug(Stage::ModuleFinish, "a TIR ID outside the reached records")
            })? as usize;
    }
    let mut out = b.clone();
    out.extra = extra;
    for (at, start, _) in spans {
        let to = moved(start);
        match at {
            Holder::Data(i, k) => out.data[i][k] = to,
            Holder::Extra(at) => out.extra[moved(at) as usize] = to,
            Holder::SubParams(s) => out.sub_params[s].start = to,
            Holder::Const(c) => out.consts[c].1 = u64::from(to),
        }
    }
    Ok((std::borrow::Cow::Owned(out), words))
}

// Like rustc_serialize's opaque integer codec, give small indices a
// single byte. A prefix also gives NONE one byte and caps every read
// at two payload reads without a continuation loop.
fn put_word(w: &mut Writer, word: u32) {
    match word {
        0..=252 => w.u8(word.to_le_bytes()[0]),
        crate::ir::NONE => w.u8(253),
        253..=65535 => {
            w.u8(254);
            w.bytes.extend_from_slice(&word.to_le_bytes()[..2]);
        }
        _ => {
            w.u8(255);
            w.u32(word);
        }
    }
}

#[inline]
fn get_word(r: &mut &[u8]) -> Option<u32> {
    let tag = r.split_off_first()?;
    Some(match *tag {
        253 => crate::ir::NONE,
        254 => u32::from(u16::from_le_bytes(r.split_off(..2)?.try_into().ok()?)),
        255 => u32::from_le_bytes(r.split_off(..4)?.try_into().ok()?),
        value => u32::from(value),
    })
}

/// Encodes a body: tables, then columns, with only the `extra` records
/// it reaches ([`compact`]). A debug build decodes the bytes and checks
/// that they encode back the same.
pub fn write_body(
    b: &Body,
    pool: &InternPool,
    paths: &PathTable,
    syms: &ShardedInterner,
) -> StageResult<Vec<u8>> {
    Ok(write_body_named(b, pool, paths, syms)?.0)
}

/// [`write_body`], with every path the body names (its tables' path
/// rows, each declaration with its ancestors): what a key on the
/// declarations the body reads starts from.
pub fn write_body_named(
    b: &Body,
    pool: &InternPool,
    paths: &PathTable,
    syms: &ShardedInterner,
) -> StageResult<(Vec<u8>, Vec<PathId>)> {
    write_body_knowing(b, pool, paths, syms, &[])
}

/// As [`write_body_named`], with types pinned by the entry key. An
/// instance owns its type arguments by position, so its body can refer
/// to one without writing its transitive type table again. Consumers
/// must include the argument identities in keys derived from the bytes
/// and account for the arguments' declarations separately.
pub fn write_body_knowing(
    b: &Body,
    pool: &InternPool,
    paths: &PathTable,
    syms: &ShardedInterner,
    known: &[Ty],
) -> StageResult<(Vec<u8>, Vec<PathId>)> {
    let (bytes, names, _) = write_body_for(b, pool, paths, syms, &Told::of(known))?;
    Ok((bytes, names))
}

/// An ID word of a told body is its position times this, and its kind.
const ID_KINDS: usize = 4;

/// Writes a body of a talk ([`Told`]) as [`read_told_body`] reads it: how
/// many types the talk had told, the tables, the item and kind, the columns
/// ([`Form::Plain`]), then where the ID words of `extra` are.
pub fn tell_body(
    b: &Body,
    pool: &InternPool,
    paths: &PathTable,
    syms: &ShardedInterner,
    told: &mut Told,
    w: &mut Writer,
) -> StageResult<()> {
    let (body, words) = compact(b)?;
    let mut t = TableWriter::new(pool, paths, syms).telling(told);
    let (item, columns, _) = encode_columns(&body, &words, Form::Plain, &mut t)?;
    w.u32(crate::ir::u32_of(told.types().len()));
    t.write(w);
    w.u32(item);
    w.u8(b.kind as u8);
    w.bytes.extend_from_slice(&columns.bytes);
    w.u32(wire_length(Some(words.len()))?);
    for word in &words {
        let at = wire_length(word.at().checked_mul(ID_KINDS))?;
        w.u32(
            at + match word {
                IdWord::Def(_) => 0,
                IdWord::Ty(_) => 1,
                IdWord::List(_) => 2,
            },
        );
    }
    let made = t.made();
    told.learn(&made);
    Ok(())
}

/// Reads what the other side of a talk wrote for [`tell_body`]'s reader;
/// `None` when it does not read, or `told` is not what its writer had.
pub fn read_told_body(
    r: &mut Reader<'_>,
    pool: &InternPool,
    paths: &PathTable,
    syms: &ShardedInterner,
    told: &mut Told,
) -> Option<Body> {
    if r.u32() as usize != told.types().len() {
        return None;
    }
    let mut made = Vec::new();
    let t = Tables::read_making(r, pool, paths, syms, told.types(), &mut made)?;
    let mut b = read_rest(r, &t, Form::Plain)?;
    let ids: Vec<u32> = read_whole(r, &t)?;
    for id in ids {
        let at = id as usize / ID_KINDS;
        let word = match id as usize % ID_KINDS {
            0 => IdWord::Def(at),
            1 => IdWord::Ty(at),
            2 => IdWord::List(at),
            _ => return None,
        };
        name_word(&mut b, word, &t)?;
    }
    told.learn(&made);
    Some(b)
}

/// A body's bytes for a reader that has `told`, the paths it names, and the
/// types it writes in full.
fn write_body_for(
    b: &Body,
    pool: &InternPool,
    paths: &PathTable,
    syms: &ShardedInterner,
    told: &Told,
) -> StageResult<(Vec<u8>, Vec<PathId>, Vec<Ty>)> {
    let (body, words) = compact(b)?;
    let out = encode(&body, &words, pool, paths, syms, told)?;
    debug_assert!(
        matches!(
            read_body_knowing(&out.0, pool, paths, syms, told.types()).map(|(back, _)| {
                encode(&back, &body_id_words(&back)?, pool, paths, syms, told)
            }),
            Some(Ok(again)) if again.0 == out.0
        ),
        "item {}: a decoded body encodes differently",
        b.item.raw()
    );
    Ok(out)
}

/// [`write_body_named`] of a compacted body. The columns are written
/// first, assigning table rows in column order, then the tables that
/// name them; the bytes are the tables, the item and kind, then the
/// columns.
fn encode(
    b: &Body,
    words: &[IdWord],
    pool: &InternPool,
    paths: &PathTable,
    syms: &ShardedInterner,
    told: &Told,
) -> StageResult<(Vec<u8>, Vec<PathId>, Vec<Ty>)> {
    let mut t = TableWriter::new(pool, paths, syms).telling(told);
    let (item, columns, hashed_columns) = encode_columns(b, words, Form::Packed, &mut t)?;
    let mut w = Writer::default();
    t.write(&mut w);
    w.u32(item);
    w.u8(b.kind as u8);
    // Locations, after the hashed prefix: moving a body in its file
    // changes node indices, not the body (`crates/hd_cache/DESIGN.md` §5.3).
    let hashed = wire_length(w.bytes.len().checked_add(hashed_columns))?;
    let mut out = Vec::with_capacity(4 + w.bytes.len() + columns.bytes.len());
    out.extend_from_slice(&hashed.to_le_bytes());
    out.extend_from_slice(&w.bytes);
    out.extend_from_slice(&columns.bytes);
    let names = t.paths().collect();
    Ok((out, names, t.made()))
}

/// Encodes `b` against `t`, the tables that several bodies share: its item,
/// its kind, then its columns, with no table of its own. So a type, a path or
/// a name that many bodies name is written once, and a chain of bodies over
/// nested types costs their columns, not each one's whole nest.
///
/// # Errors
/// As [`write_body`]; `t` may then hold rows that no body names.
pub fn write_body_in(b: &Body, t: &mut TableWriter<'_>) -> StageResult<Vec<u8>> {
    let (body, words) = compact(b)?;
    let (item, columns, _) = encode_columns(&body, &words, Form::Packed, t)?;
    let mut w = Writer::default();
    w.u32(item);
    w.u8(b.kind as u8);
    w.bytes.extend_from_slice(&columns.bytes);
    Ok(w.bytes)
}

/// The row of `b`'s item, its columns with their run IDs as rows of `t`, and
/// the length of the hashed ones.
fn encode_columns(
    b: &Body,
    words: &[IdWord],
    form: Form,
    t: &mut TableWriter<'_>,
) -> StageResult<(u32, Writer, usize)> {
    let mut extra = b.extra.clone();
    for i in 0..b.len() {
        if b.tags[i] == Tag::Coerce {
            // RowAdapt evidence is remapped by tag_ids. An in-frame
            // closure's is a flag, which names nothing and is written as
            // it is. Other coercions carry no evidence.
            if b.row_adaptation(i).is_none()
                && !b.closure_to_frame_fn(i)
                && b.record(b.data[i][1]).get(1).copied() != Some(crate::ir::NONE)
            {
                return Err(NotImplemented::new(
                    Stage::ModuleFinish,
                    "wire form of coercion evidence",
                ));
            }
        }
    }
    for &w in words {
        let slot = extra
            .get_mut(w.at())
            .ok_or_else(|| NotImplemented::bug(Stage::ModuleFinish, "a TIR ID past `extra`"))?;
        *slot = match w {
            IdWord::Def(_) => t.def(DefId::from_raw(*slot)),
            IdWord::Ty(_) => t.ty(Ty(*slot))?,
            IdWord::List(_) => t.list(TyList(*slot))?,
        };
    }
    let item = t.def(b.item);
    let mut columns = Writer::default();
    let hashed = write_columns(b, &mut Enc { t, extra, form }, &mut columns)?;
    Ok((item, columns, hashed))
}

/// What a column writer has: the table rows it names run IDs by, and
/// `extra` with its ID words already replaced by rows ([`encode`]).
struct Enc<'e, 'p> {
    t: &'e mut TableWriter<'p>,
    extra: Vec<u32>,
    form: Form,
}

/// What a column reader has: the tables its rows name, and the form.
#[derive(Clone, Copy)]
struct Dec<'d> {
    t: &'d Tables,
    form: Form,
}

/// How a body's columns lie in the bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    /// As stored: each word in one, three or five bytes ([`put_word`]), and
    /// empty columns at the end left out, since a stored byte is hashed,
    /// written and read back.
    Packed,
    /// As the two sides of a talk give each other a body: every column, its
    /// words whole, so each side copies a column as a block, and after them
    /// where the ID words are, so the reader does not look for them again.
    /// Cap'n Proto and Arrow lay out messages so for the same reason.
    Plain,
}

/// Where the words of a column's rows go.
trait Put {
    fn word(&mut self, word: u32);
}

/// Where they come from; `None` past the end or on a malformed word.
trait Take {
    fn word(&mut self) -> Option<u32>;
}

struct Packed<'w>(&'w mut Writer);

impl Put for Packed<'_> {
    fn word(&mut self, word: u32) {
        put_word(self.0, word);
    }
}

impl Take for &[u8] {
    fn word(&mut self) -> Option<u32> {
        get_word(self)
    }
}

/// Words of `N` bytes, the lowest first: four, or one for a [`Row::BYTE`].
struct Whole<T, const N: usize>(T);

impl<const N: usize> Put for Whole<&mut Writer, N> {
    fn word(&mut self, word: u32) {
        self.0.bytes.extend_from_slice(&word.to_le_bytes()[..N]);
    }
}

impl<const N: usize> Take for Whole<&[u8], N> {
    fn word(&mut self) -> Option<u32> {
        let mut out = [0; 4];
        out[..N].copy_from_slice(self.0.split_off(..N)?);
        Some(u32::from_le_bytes(out))
    }
}

/// One row of a column as `u32` words, its run IDs as table rows.
trait Row: Sized {
    /// The words of one row.
    const N: usize;
    /// Whether a row is one word below 256, which [`Form::Plain`] gives one
    /// byte.
    const BYTE: bool = false;
    fn put(&self, t: &mut TableWriter<'_>, out: &mut impl Put) -> StageResult<()>;
    /// The next row of `r`, `N` words; `None` on a malformed word.
    fn get(r: &mut impl Take, t: &Tables) -> Option<Self>;
}

/// [`Row`]s of one word.
macro_rules! word_rows {
    ($($ty:ty $(= $byte:literal)?: |$x:ident, $t:ident| $put:expr, $get:expr;)*) => {$(
        impl Row for $ty {
            const N: usize = 1;
            $(const BYTE: bool = $byte;)?
            fn put(&self, $t: &mut TableWriter<'_>, out: &mut impl Put) -> StageResult<()> {
                let $x = *self;
                out.word($put);
                Ok(())
            }
            fn get(r: &mut impl Take, $t: &Tables) -> Option<Self> {
                let $x = r.word()?;
                $get
            }
        }
    )*};
}

word_rows! {
    u32: |x, _t| x, Some(x);
    u16: |x, _t| u32::from(x), u16::try_from(x).ok();
    u8 = true: |x, _t| u32::from(x), u8::try_from(x).ok();
    Tag = true: |x, _t| x as u32, Tag::from_u32(x);
    LocalId: |x, _t| x.raw(), Some(LocalId::from_raw(x));
    SubId: |x, _t| x.raw(), Some(SubId::from_raw(x));
    NodeIdx: |x, _t| x.raw(), Some(NodeIdx::from_raw(x));
    Ty: |x, t| t.ty(x)?, t.ty(x);
    Symbol: |x, t| t.sym(x), t.sym(x);
    DefId: |x, t| t.def(x), t.def(x);
    CaptureMode = true: |x, _t| x as u32, [
        CaptureMode::Copy,
        CaptureMode::Move,
        CaptureMode::Shared,
        CaptureMode::Frame,
    ]
    .get(x as usize)
    .copied();
    Storage: |x, _t| x as u32,
        [Storage::Slot, Storage::Cell, Storage::Static].get(x as usize).copied();
}

impl<const K: usize> Row for [u32; K] {
    const N: usize = K;
    fn put(&self, _: &mut TableWriter<'_>, out: &mut impl Put) -> StageResult<()> {
        for &word in self {
            out.word(word);
        }
        Ok(())
    }
    fn get(r: &mut impl Take, _: &Tables) -> Option<Self> {
        let mut out = [0; K];
        for word in &mut out {
            *word = r.word()?;
        }
        Some(out)
    }
}

/// A parameter range; an empty one writes start 0, whatever offset a
/// copy left in it.
impl Row for Range32 {
    const N: usize = 2;
    fn put(&self, _: &mut TableWriter<'_>, out: &mut impl Put) -> StageResult<()> {
        out.word(if self.len == 0 { 0 } else { self.start });
        out.word(self.len);
        Ok(())
    }
    fn get(r: &mut impl Take, _: &Tables) -> Option<Self> {
        Some(Range32::new(r.word()?, r.word()?))
    }
}

impl<A: Row, B: Row> Row for (A, B) {
    const N: usize = A::N + B::N;
    fn put(&self, t: &mut TableWriter<'_>, out: &mut impl Put) -> StageResult<()> {
        self.0.put(t, out)?;
        self.1.put(t, out)
    }
    fn get(r: &mut impl Take, t: &Tables) -> Option<Self> {
        Some((A::get(r, t)?, B::get(r, t)?))
    }
}

impl<A: Row, B: Row, C: Row> Row for (A, B, C) {
    const N: usize = A::N + B::N + C::N;
    fn put(&self, t: &mut TableWriter<'_>, out: &mut impl Put) -> StageResult<()> {
        self.0.put(t, out)?;
        self.1.put(t, out)?;
        self.2.put(t, out)
    }
    fn get(r: &mut impl Take, t: &Tables) -> Option<Self> {
        Some((A::get(r, t)?, B::get(r, t)?, C::get(r, t)?))
    }
}

/// How one `Body` field is written and read, in the order [`columns!`]
/// lists it.
trait Field {
    type T: Default + PartialEq;
    /// Whether the column may be left off the end of the owned section
    /// ([`Trailing`]).
    const TRAILING: bool = false;
    fn write(x: &Self::T, e: &mut Enc<'_, '_>, w: &mut Writer) -> StageResult<()>;
    fn read(r: &mut Reader<'_>, d: Dec<'_>) -> Option<Self::T>;
}

/// One length-prefixed blob per column so location queries still skip
/// instructions in O(1). A nonempty blob begins with the word count.
struct Col<R>(std::marker::PhantomData<R>);

/// Both word counts and byte lengths occupy one u32 on the wire.
/// Compression makes neither count a bound on the whole body.
fn wire_length(length: Option<usize>) -> StageResult<u32> {
    length
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| NotImplemented::bug(Stage::ModuleFinish, "TIR wire length exceeds u32"))
}

fn write_col<R: Row>(
    x: &[R],
    t: &mut TableWriter<'_>,
    form: Form,
    w: &mut Writer,
) -> StageResult<()> {
    if form == Form::Plain {
        w.u32(wire_length(Some(x.len()))?);
        w.bytes
            .reserve(x.len() * R::N * if R::BYTE { 1 } else { 4 });
        for row in x {
            if R::BYTE {
                row.put(t, &mut Whole::<_, 1>(&mut *w))?;
            } else {
                row.put(t, &mut Whole::<_, 4>(&mut *w))?;
            }
        }
        return Ok(());
    }
    let offset = w.bytes.len();
    w.u32(0);
    if !x.is_empty() {
        let words = wire_length(x.len().checked_mul(R::N))?;
        w.u32(words);
        w.bytes.reserve(words as usize);
        // cost: one bounded write per word. Patch the byte count in
        // place instead of staging a second copy or sizing in a prepass.
        for row in x {
            row.put(t, &mut Packed(w))?;
        }
        let bytes = wire_length(Some(w.bytes.len() - offset - 4))?;
        w.bytes[offset..offset + 4].copy_from_slice(&bytes.to_le_bytes());
    }
    Ok(())
}

fn read_col<R>(
    r: &mut Reader<'_>,
    width: usize,
    mut row: impl FnMut(&mut &[u8]) -> Option<R>,
) -> Option<Vec<R>> {
    let bytes = r.blob();
    if bytes.is_empty() {
        return r.ok().then(Vec::new);
    }
    let (count, mut payload) = bytes.split_first_chunk::<4>()?;
    let words = u32::from_le_bytes(*count) as usize;
    if words > payload.len() || !words.is_multiple_of(width) {
        return None;
    }
    let mut rows = Vec::with_capacity(words / width);
    for _ in 0..words / width {
        rows.push(row(&mut payload)?);
    }
    payload.is_empty().then_some(rows)
}

/// The rows of a [`Form::Plain`] column.
fn read_whole<R: Row>(r: &mut Reader<'_>, t: &Tables) -> Option<Vec<R>> {
    let rows = r.u32() as usize;
    let width = R::N * if R::BYTE { 1 } else { 4 };
    let bytes = r.take(rows.checked_mul(width)?);
    if !r.ok() {
        return None;
    }
    let (mut each, mut words) = (Whole::<_, 1>(bytes), Whole::<_, 4>(bytes));
    // The bytes were there, so the count is no more than they hold.
    let mut out = Vec::with_capacity(rows);
    for _ in 0..rows {
        out.push(if R::BYTE {
            R::get(&mut each, t)?
        } else {
            R::get(&mut words, t)?
        });
    }
    Some(out)
}

impl<R: Row + PartialEq> Field for Col<R> {
    type T = Vec<R>;
    fn write(x: &Vec<R>, e: &mut Enc<'_, '_>, w: &mut Writer) -> StageResult<()> {
        write_col(x, e.t, e.form, w)
    }
    fn read(r: &mut Reader<'_>, d: Dec<'_>) -> Option<Vec<R>> {
        match d.form {
            Form::Packed => read_col(r, R::N, |payload| R::get(payload, d.t)),
            Form::Plain => read_whole(r, d.t),
        }
    }
}

/// [`Field`]s written and read by hand.
macro_rules! fields {
    ($($(#[$m:meta])* $name:ident: $ty:ty =
        |$x:tt, $e:tt, $w:ident| $write:block,
        |$r:ident, $d:tt| $read:expr;)*) => {$(
        $(#[$m])*
        struct $name;
        impl Field for $name {
            type T = $ty;
            fn write($x: &$ty, $e: &mut Enc<'_, '_>, $w: &mut Writer) -> StageResult<()> {
                $write
                Ok(())
            }
            fn read($r: &mut Reader<'_>, $d: Dec<'_>) -> Option<$ty> {
                $read
            }
        }
    )*};
}

fields! {
    /// `extra`, as [`encode`] remapped it; its ID words are mapped back
    /// once the whole body is read ([`read_body`]).
    Extra: Vec<u32> = |_, e, w| {
        write_col(&e.extra, e.t, e.form, w)?;
    }, |r, d| <Col<u32> as Field>::read(r, d);
    /// The two data words of each instruction: pairs as stored, since most
    /// are small together, and in a talk two columns, as the stage has them.
    Data: Vec<[u32; 2]> = |x, e, w| {
        if e.form == Form::Packed {
            return Col::write(x, e, w);
        }
        for k in 0..2 {
            let words: Vec<u32> = x.iter().map(|row| row[k]).collect();
            Col::write(&words, e, w)?;
        }
    }, |r, d| {
        if d.form == Form::Packed {
            return Col::read(r, d);
        }
        let (a, b): (Vec<u32>, Vec<u32>) = (Col::read(r, d)?, Col::read(r, d)?);
        (a.len() == b.len()).then(|| a.into_iter().zip(b).map(|(a, b)| [a, b]).collect())
    };
    /// The phase, one byte.
    PhaseByte: Phase = |x, _, w| { w.u8(*x as u8); }, |r, _| Phase::from_u8(r.u8());
    /// The instance mark, one byte, 0 or 1: an instance body and its
    /// item's checked body are different bodies.
    Mark: bool = |x, _, w| { w.u8(u8::from(*x)); }, |r, _| match r.u8() {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    /// The constants: a count, then each type row and its 64 bits.
    Consts: Vec<(Ty, u64)> = |x, e, w| {
        w.len_of(x);
        for &(ct, bits) in x {
            w.u32(e.t.ty(ct)?);
            w.u64(bits);
        }
    }, |r, d| (0..r.count()).map(|_| Some((d.t.ty(r.u32())?, r.u64()))).collect();
    /// The string pieces: a count, then each string.
    Strings: Vec<Box<str>> = |x, _, w| {
        w.len_of(x);
        for s in x {
            w.str(s);
        }
    }, |r, _| Some((0..r.count()).map(|_| r.str().into()).collect());
    /// One string.
    Text: Box<str> = |x, _, w| { w.str(x); }, |r, _| Some(r.str().into());
    /// The loan slots: a count, then each slot with its field path.
    LoanSlots: Vec<LoanSlot> = |x, _, w| {
        w.len_of(x);
        for slot in x {
            w.u32(slot.call);
            w.u32(slot.arg);
            w.u32(slot.origin);
            w.u8(u8::from(slot.expand));
            w.len_of(&slot.path);
            for step in &slot.path {
                let (kind, index) = match *step {
                    LoanField::Field(index) => (0, index),
                    LoanField::Variant(index) => (1, index),
                };
                w.u8(kind);
                w.u32(index);
            }
        }
    }, |r, _| (0..r.count()).map(|_| read_loan_slot(r)).collect();
    /// The inliner's rows: four columns; a frame's callee (its third
    /// word) is a table row.
    InlinedRows: Inlined = |x, e, w| {
        let frames: Vec<[u32; 4]> = x
            .frames
            .iter()
            .map(|&[first, len, callee, call]| [first, len, e.t.def(DefId::from_raw(callee)), call])
            .collect();
        Col::write(&frames, e, w)?;
        Col::write(&x.origins, e, w)?;
        Col::write(&x.shared, e, w)?;
        Col::write(&x.captures, e, w)?;
        Col::write(&x.borrowed, e, w)?;
    }, |r, d| {
        let frames: Vec<[u32; 4]> = Col::read(r, d)?;
        Some(Inlined {
            frames: frames
                .into_iter()
                .map(|[first, len, callee, call]| Some([first, len, d.t.def(callee)?.raw(), call]))
                .collect::<Option<_>>()?,
            origins: Col::read(r, d)?,
            shared: Col::read(r, d)?,
            captures: Col::read(r, d)?,
            borrowed: Col::read(r, d)?,
        })
    };
    PointerRows: Pointers = |x, e, w| {
        Col::write(&x.words, e, w)?;
        Col::write(&x.types, e, w)?;
        Col::write(&x.defs, e, w)?;
    }, |r, t| {
        Some(Pointers {
            words: Col::read(r, t)?,
            types: Col::read(r, t)?,
            defs: Col::read(r, t)?,
        })
    };
}

fn read_loan_slot(r: &mut Reader<'_>) -> Option<LoanSlot> {
    let (call, arg, origin, expand) = (r.u32(), r.u32(), r.u32(), r.u8());
    let path = (0..r.count())
        .map(|_| match (r.u8(), r.u32()) {
            (0, index) => Some(LoanField::Field(index)),
            (1, index) => Some(LoanField::Variant(index)),
            _ => None,
        })
        .collect::<Option<_>>()?;
    (expand <= 1).then_some(LoanSlot {
        call,
        arg,
        origin,
        path,
        expand: expand != 0,
    })
}

/// One of the last columns, written only when it or a later one is not
/// empty ([`write_columns`]), so a body without them encodes as before
/// they existed.
struct Trailing<C>(std::marker::PhantomData<C>);

impl<C: Field> Field for Trailing<C> {
    type T = C::T;
    const TRAILING: bool = true;
    fn write(x: &C::T, e: &mut Enc<'_, '_>, w: &mut Writer) -> StageResult<()> {
        C::write(x, e, w)
    }
    fn read(r: &mut Reader<'_>, d: Dec<'_>) -> Option<C::T> {
        if d.form == Form::Packed && r.at_end() {
            Some(C::T::default())
        } else {
            C::read(r, d)
        }
    }
}

/// The `Body` columns, each listed once with its [`Field`], in wire
/// order (`crates/hd_tir/DESIGN.md` §4.13.11), as `tags!` lists each
/// tag's operands. From the table come `Body::new`, the writer and the
/// reader:
///
/// - `hashed`: the TIR hash covers them (with the tables, item and kind
///   before them);
/// - `locations`: the node indices and fallback rows, which a moved body
///   changes; [`read_locations`] and [`read_closure_sources`] step over
///   the hashed columns by count, so that order is part of the format;
/// - `owned`: the ownership passes' output, written only when one of them
///   is not empty, so a checker's body encodes as it always has. Outside
///   the hashed prefix: a cache of owned bodies keys one by its checked
///   body, never by this encoding's hash.
macro_rules! columns {
    (
        hashed { $($h:ident: $hc:ty,)* }
        locations { $($l:ident: $lc:ty,)* }
        owned { $($o:ident: $oc:ty,)* }
    ) => {
        impl Body {
            /// An empty body of `item`: every column empty, phase
            /// `Checked`.
            #[must_use]
            pub fn new(item: DefId, kind: BodyKind) -> Self {
                Self {
                    item,
                    kind,
                    $($h: <<$hc as Field>::T as Default>::default(),)*
                    $($l: <<$lc as Field>::T as Default>::default(),)*
                    $($o: <<$oc as Field>::T as Default>::default(),)*
                }
            }
        }

        /// Writes every column of `b`: the length of the hashed ones.
        fn write_columns(b: &Body, e: &mut Enc<'_, '_>, w: &mut Writer) -> StageResult<usize> {
            $(<$hc as Field>::write(&b.$h, e, w)?;)*
            let hashed = w.bytes.len();
            $(<$lc as Field>::write(&b.$l, e, w)?;)*
            // Per owned column: whether it or a later one is not empty.
            let mut later = [$(b.$o != <<$oc as Field>::T as Default>::default()),*];
            for k in (1..later.len()).rev() {
                later[k - 1] |= later[k];
            }
            if later[0] || e.form == Form::Plain {
                let mut later = later.into_iter();
                $(if later.next() == Some(true) || !<$oc as Field>::TRAILING || e.form == Form::Plain {
                    <$oc as Field>::write(&b.$o, e, w)?;
                })*
            }
            Ok(hashed)
        }

        /// Reads every column into `b` ([`write_columns`]); `None` on a
        /// malformed row.
        fn read_columns(b: &mut Body, r: &mut Reader<'_>, d: Dec<'_>) -> Option<()> {
            $(b.$h = <$hc as Field>::read(r, d)?;)*
            $(b.$l = <$lc as Field>::read(r, d)?;)*
            if d.form == Form::Plain || !r.at_end() {
                $(b.$o = <$oc as Field>::read(r, d)?;)*
            }
            Some(())
        }
    };
}

columns! {
    hashed {
        phase: PhaseByte,
        instance: Mark,
        tags: Col<Tag>,
        data: Data,
        ty: Col<Ty>,
        extra: Extra,
        local_ty: Col<Ty>,
        local_name: Col<Symbol>,
        local_flags: Col<u16>,
        sub_root: Col<u32>,
        sub_params: Col<Range32>,
        sub_flags: Col<u8>,
        label_inst: Col<u32>,
        cap_local: Col<LocalId>,
        cap_mode: Col<CaptureMode>,
        consts: Consts,
        strings: Strings,
        label: Text,
        held_args: Col<(u32, u32)>,
        loan_slots: LoanSlots,
        const_inits: Col<(DefId, Ty, [u32; 2])>,
        const_values: Col<(DefId, Ty, Range32)>,
        const_words: Col<u32>,
    }
    locations {
        syn: Col<NodeIdx>,
        local_syn: Col<NodeIdx>,
        fallback: Col<[u32; 2]>,
    }
    owned {
        exit_drops: Col<(SubId, LocalId)>,
        storage: Col<(SubId, LocalId, Storage)>,
        cancel: Col<(u32, u32)>,
        anchors: Col<u32>,
        inlined: InlinedRows,
        forwarded_reads: Trailing<Col<(u32, u32)>>,
        tail_calls: Trailing<Col<u32>>,
        exit_tree: Trailing<Col<[u32; 3]>>,
        exits: Trailing<Col<(u32, u32)>>,
        exit_empty: Trailing<Col<(u32, LocalId)>>,
        pointers: Trailing<PointerRows>,
        taken: Trailing<Col<u32>>,
    }
}

/// The source locations of a body's wire form ([`write_body`]): what a
/// panic frame's line reads of it.
pub struct Locations {
    /// The body's kind, when asked for or read anyway.
    pub kind: Option<BodyKind>,
    /// Each instruction's syntax node.
    pub syn: Vec<NodeIdx>,
    /// Each operation whose `usize` type is a literal's default, with the
    /// name of the local it reads, if any (`Body::fallback`).
    pub fallback: Vec<(u32, Option<String>)>,
}

/// [`Locations`] of the body `bytes` encode, read without interning its
/// tables or decoding its columns: the locations sit past the hashed
/// prefix, whose length the first word gives. The tables are stepped over
/// only for the kind (`kind`) or for a body with fallback rows, whose
/// local names come from the symbol table and the `local_name` column.
/// Cost: the locations' words, and with the tables one step per table row
/// and per column.
#[must_use]
pub fn read_locations(bytes: &[u8], kind: bool) -> Option<Locations> {
    let hashed = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    let mut at = Reader::new(bytes.get(4usize.checked_add(hashed)?..)?);
    let syn = col(&mut at)?.into_iter().map(NodeIdx::from_raw).collect();
    at.blob();
    let rows = col(&mut at)?;
    if !at.ok() {
        return None;
    }
    if !kind && rows.is_empty() {
        return Some(Locations {
            kind: None,
            syn,
            fallback: Vec::new(),
        });
    }
    let mut r = Reader::new(bytes.get(4..)?);
    for _ in 0..r.count() {
        r.u32();
        r.u8();
        r.blob();
    }
    let syms: Vec<&str> = (0..r.count()).map(|_| r.str()).collect();
    for _ in 0..r.count() {
        r.u8();
        let n = r.count();
        r.skip(n.checked_mul(4)?);
    }
    r.u32();
    let kind = *KINDS.get(r.u8() as usize)?;
    // phase and instance mark, then tags, data, ty, extra and local_ty
    // before local_name.
    r.u8();
    r.u8();
    for _ in 0..5 {
        r.blob();
    }
    let local_name = col(&mut r)?;
    let fallback = rows
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| {
            let name = c[1]
                .checked_sub(1)
                .and_then(|l| local_name.get(l as usize))
                .and_then(|&s| syms.get(s as usize))
                .map(|s| (*s).to_owned());
            (c[0], name)
        })
        .collect();
    r.ok().then_some(Locations {
        kind: Some(kind),
        syn,
        fallback,
    })
}

/// What the driver asks of a body it only stores: its kind, and whether one
/// of its instructions is a hole or poison ([`crate::ir::poison_sites`]).
#[derive(Clone, Copy, Debug)]
pub struct Outline {
    pub kind: BodyKind,
    pub poisoned: bool,
    /// Where the kind's byte is.
    kind_at: usize,
}

/// The [`Outline`] of the body that `bytes` encode; `None` when they are
/// malformed there. Cost: one step per table row, and the tags.
#[must_use]
pub fn outline(bytes: &[u8]) -> Option<Outline> {
    let mut r = Reader::new(bytes.get(4..)?);
    for _ in 0..r.count() {
        r.u32();
        r.u8();
        r.blob();
    }
    for _ in 0..r.count() {
        r.blob();
    }
    for _ in 0..r.count() {
        r.u8();
        let n = r.count();
        r.skip(n.checked_mul(4)?);
    }
    r.u32();
    let kind_at = 4 + r.pos();
    let kind = *KINDS.get(r.u8() as usize)?;
    r.u8();
    r.u8();
    let tags = read_col(&mut r, 1, |w| Tag::from_u32(get_word(w)?))?;
    let marked = |t: &Tag| matches!(t, Tag::Hole | Tag::Poison);
    let poisoned = if tags.iter().any(marked) {
        let data = read_col(&mut r, 2, |w| Some([get_word(w)?, get_word(w)?]))?;
        if data.len() != tags.len() {
            return None;
        }
        let none = [crate::ir::NONE; 2];
        (tags.iter().zip(&data)).any(|(t, d)| *t == Tag::Poison || (*t == Tag::Hole && *d != none))
    } else {
        false
    };
    r.ok().then_some(Outline {
        kind,
        poisoned,
        kind_at,
    })
}

impl Outline {
    /// Makes `kind` the kind of the body `bytes`, whose outline this is.
    pub fn set_kind(&mut self, bytes: &mut [u8], kind: BodyKind) {
        self.kind = kind;
        bytes[self.kind_at] = kind as u8;
    }
}

/// A cached body's sub-body roots as syntax nodes, for nominal closure
/// definition-site queries. Reads location metadata without interning types
/// or decoding instructions. The caller caches this index, not each lookup.
#[must_use]
pub fn read_closure_sources(bytes: &[u8]) -> Option<Vec<NodeIdx>> {
    let hashed = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    let mut locations = Reader::new(bytes.get(4usize.checked_add(hashed)?..)?);
    let syn = col(&mut locations)?;
    if !locations.ok() {
        return None;
    }
    let mut r = Reader::new(bytes.get(4..)?);
    for _ in 0..r.count() {
        r.u32();
        r.u8();
        r.blob();
    }
    for _ in 0..r.count() {
        r.str();
    }
    for _ in 0..r.count() {
        r.u8();
        let n = r.count();
        r.skip(n.checked_mul(4)?);
    }
    r.u32();
    // kind, phase and instance mark, then tags, data, ty, extra,
    // local_ty, local_name, local_flags.
    r.u8();
    r.u8();
    r.u8();
    for _ in 0..7 {
        r.blob();
    }
    let roots = col(&mut r)?
        .into_iter()
        .map(|root| {
            crate::ir::Ref(root)
                .as_inst()
                .and_then(|inst| syn.get(inst.0 as usize).copied())
                .map_or(NodeIdx::NONE, NodeIdx::from_raw)
        })
        .collect();
    r.ok().then_some(roots)
}

fn col(r: &mut Reader<'_>) -> Option<Vec<u32>> {
    read_col(r, 1, get_word)
}

/// Decodes a body into this run's tables; `None` on a malformed entry.
#[must_use]
pub fn read_body(
    bytes: &[u8],
    pool: &InternPool,
    paths: &PathTable,
    syms: &ShardedInterner,
) -> Option<Body> {
    read_body_named(bytes, pool, paths, syms).map(|(b, _)| b)
}

/// The stable hashes of the paths a body's bytes name
/// ([`read_body_named`]'s), each with its ancestors, read without
/// decoding the body or interning a path: the declarations a stored owned
/// form records of the bodies its passes read (#3342). Interning none
/// keeps the run's path numbers as a run without the read gives them.
/// Cost: one hash per path row.
#[must_use]
pub fn body_path_hashes(bytes: &[u8]) -> Option<Vec<Hash128>> {
    Tables::read_path_hashes(&mut Reader::new(bytes.get(4..)?))
}

/// [`read_body`], with the paths its tables name: the ones
/// [`write_body_named`] gave for these bytes, in the same order.
#[must_use]
pub fn read_body_named(
    bytes: &[u8],
    pool: &InternPool,
    paths: &PathTable,
    syms: &ShardedInterner,
) -> Option<(Body, Vec<PathId>)> {
    read_body_knowing(bytes, pool, paths, syms, &[])
}

/// Decode [`write_body_knowing`] using this run's types in key order.
/// An out-of-range argument is a cache miss.
#[must_use]
pub fn read_body_knowing(
    bytes: &[u8],
    pool: &InternPool,
    paths: &PathTable,
    syms: &ShardedInterner,
    known: &[Ty],
) -> Option<(Body, Vec<PathId>)> {
    decode(bytes, pool, paths, syms, known, &mut Vec::new())
}

/// [`read_body_knowing`], and into `made` the types the bytes hold in full.
fn decode(
    bytes: &[u8],
    pool: &InternPool,
    paths: &PathTable,
    syms: &ShardedInterner,
    known: &[Ty],
    made: &mut Vec<Ty>,
) -> Option<(Body, Vec<PathId>)> {
    let mut r = Reader::new(bytes.get(4..)?);
    let t = Tables::read_making(&mut r, pool, paths, syms, known, made)?;
    let mut b = read_rest(&mut r, &t, Form::Packed)?;
    for word in body_id_words(&b).ok()? {
        name_word(&mut b, word, &t)?;
    }
    Some((b, t.paths))
}

/// The body after its tables, its ID words still rows of `t`.
fn read_rest(r: &mut Reader<'_>, t: &Tables, form: Form) -> Option<Body> {
    let item = t.def(r.u32())?;
    let kind = *KINDS.get(r.u8() as usize)?;
    let mut b = Body::new(item, kind);
    read_columns(&mut b, r, Dec { t, form })?;
    (r.ok() && b.data.len() == b.tags.len() && b.ty.len() == b.tags.len()).then_some(b)
}

/// Replaces the table row at `word` by the run ID it names.
fn name_word(b: &mut Body, word: IdWord, t: &Tables) -> Option<()> {
    let slot = b.extra.get_mut(word.at())?;
    *slot = match word {
        IdWord::Def(_) => t.def(*slot)?.raw(),
        IdWord::Ty(_) => t.ty(*slot)?.0,
        IdWord::List(_) => t.list(*slot)?.0,
    };
    Some(())
}

/// Rewrites every run ID of a body through `def` and `ty`: the item, the
/// type columns, the constants' types, and the ID words of each record,
/// the ones the wire form remaps. A derive instance is its template's
/// checked body with the template's parameters replaced this way
/// (`crates/hd_tir/DESIGN.md` §4.13.9).
///
/// # Errors
/// A tag whose ID words are not mapped yet, as for the wire form.
pub fn map_ids(
    b: &mut Body,
    def: &dyn Fn(DefId) -> DefId,
    ty: &dyn Fn(Ty) -> Ty,
    list: &dyn Fn(TyList) -> TyList,
) -> StageResult<()> {
    for w in body_id_words(b)? {
        match w {
            IdWord::Def(at) => b.extra[at] = def(DefId::from_raw(b.extra[at])).raw(),
            IdWord::Ty(at) => b.extra[at] = ty(Ty(b.extra[at])).0,
            IdWord::List(at) => b.extra[at] = list(TyList(b.extra[at])).0,
        }
    }
    b.item = def(b.item);
    for frame in &mut b.inlined.frames {
        frame[2] = def(DefId::from_raw(frame[2])).raw();
    }
    for t in b.ty.iter_mut().chain(b.local_ty.iter_mut()) {
        *t = ty(*t);
    }
    for c in &mut b.consts {
        c.0 = ty(c.0);
    }
    for t in &mut b.pointers.types {
        *t = ty(*t);
    }
    for d in &mut b.pointers.defs {
        *d = def(*d);
    }
    Ok(())
}

/// The TIR hash (§4.13.11): the hash of the body's wire bytes before the
/// location columns, so it is a function of the body's content alone.
#[must_use]
pub fn tir_hash(bytes: &[u8]) -> Hash128 {
    let n = bytes
        .get(..4)
        .and_then(|b| b.try_into().ok())
        .map_or(0, u32::from_le_bytes) as usize;
    hash128(bytes.get(4..4 + n).unwrap_or(bytes))
}

/// The hash of everything a body's wire bytes hold but its node indices
/// (`syn`, `local_syn`): what emission reads of the body, the owned
/// section included, so the key of an emitted unit (`hd_wasm`'s unit
/// store, #2423). A body moved in its file keeps it; emission reads no
/// node index. Cost: one pass over the bytes.
#[must_use]
pub fn content_hash(bytes: &[u8]) -> Hash128 {
    let mut r = Reader::new(bytes);
    let n = r.u32() as usize;
    let prefix = bytes.get(4..4 + n).unwrap_or(&[]);
    // The two node-index columns, each a byte length and its bytes
    // (`write_col`).
    let mut at = 4 + n;
    for _ in 0..2 {
        let len = bytes
            .get(at..at + 4)
            .and_then(|b| b.try_into().ok())
            .map_or(0, u32::from_le_bytes) as usize;
        at = at.saturating_add(4 + len);
    }
    let mut h = hd_base::StableHasher::new("tir-content");
    h.len(prefix.len());
    h.bytes(prefix);
    h.bytes(bytes.get(at..).unwrap_or(&[]));
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::{map_ids, read_body, tir_hash, write_body};
    use crate::ir::{
        BodyKind, Callee, Coercion, NONE, Place, PlaceRoot, Providers, ReadMode, Tag, TirBuilder,
        local_flags, map_body_types,
    };
    use hd_base::NodeIdx;
    use hd_intern::{PathTable, ShardedInterner};
    use hd_types::{InternPool, Ty, TyData};

    #[test]
    fn wire_lengths_check_arithmetic_and_the_u32_boundary() {
        let max = u32::MAX as usize;
        assert_eq!(super::wire_length(Some(max)).ok(), Some(u32::MAX));
        assert!(super::wire_length(max.checked_add(1)).is_err());
        assert!(super::wire_length(usize::MAX.checked_mul(2)).is_err());
    }

    #[test]
    fn packed_word_boundaries_and_truncation() {
        use hd_base::wire::Writer;
        for (value, size) in [
            (0, 1),
            (252, 1),
            (253, 3),
            (254, 3),
            (255, 3),
            (65535, 3),
            (65536, 5),
            (1 << 31, 5),
            (u32::MAX - 1, 5),
            (u32::MAX, 1),
        ] {
            let mut w = Writer::default();
            super::put_word(&mut w, value);
            assert_eq!(w.bytes.len(), size);
            for end in 0..=size {
                let mut r = &w.bytes[..end];
                assert_eq!(super::get_word(&mut r), (end == size).then_some(value));
                if end == size {
                    assert!(r.is_empty());
                }
            }
        }
    }

    /// A told body reads back as the body, and a cut one does not read.
    #[test]
    fn a_told_body_reads_back_whole() {
        use hd_base::wire::{Reader, Writer};
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let mut b = TirBuilder::new(paths.item("app", "main", "value"), BodyKind::Fn);
        let node = NodeIdx::from_raw(70_000);
        let block = b.open_block();
        let value = b.const_value(Ty::I32, 3);
        let made = b.coerce(Coercion::ClosureToFn, 1, value, Ty::I32, node);
        let root = b.close_block(block, Some(made), Ty::I32, node);
        let mut body = b.finish(root, &[]).expect("a body");
        body.anchors = vec![0, 252, 70_000, NONE];
        body.exit_tree = vec![[1, 2, 3]];
        let want = write_body(&body, &pool, &paths, &syms).expect("its stored form");
        let (mut to, mut w) = (super::Told::default(), Writer::default());
        super::tell_body(&body, &pool, &paths, &syms, &mut to, &mut w).expect("told");
        let read = |bytes: &[u8], told: &mut super::Told| {
            super::read_told_body(&mut Reader::new(bytes), &pool, &paths, &syms, told)
        };
        let mut told = super::Told::default();
        let back = read(&w.bytes, &mut told).expect("reads back");
        assert_eq!(told.types(), to.types());
        let again = write_body(&back, &pool, &paths, &syms).expect("writes again");
        assert_eq!(again, want);
        for end in 0..w.bytes.len() {
            assert!(read(&w.bytes[..end], &mut super::Told::default()).is_none());
        }
    }

    /// Only an in-frame closure's flag and a row adapter's types are
    /// evidence with a wire form.
    #[test]
    fn an_in_frame_closures_evidence_crosses_and_other_evidence_does_not() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let coerced = |kind: Coercion, evidence: u32| {
            let mut b = TirBuilder::new(paths.item("app", "main", "value"), BodyKind::Fn);
            let node = NodeIdx::from_raw(7);
            let block = b.open_block();
            let value = b.const_value(Ty::I32, 3);
            let made = b.coerce(kind, evidence, value, Ty::I32, node);
            let root = b.close_block(block, Some(made), Ty::I32, node);
            b.finish(root, &[]).expect("a coercion's body")
        };
        let at = |b: &crate::ir::Body| (0..b.len()).position(|i| b.tags[i] == Tag::Coerce);
        let whole = coerced(Coercion::ClosureToFn, NONE);
        let whole = write_body(&whole, &pool, &paths, &syms).expect("a whole closure's form");
        let body = coerced(Coercion::ClosureToFn, 1);
        let bytes = write_body(&body, &pool, &paths, &syms).expect("an in-frame closure's form");
        assert_ne!(tir_hash(&bytes), tir_hash(&whole), "the flag is hashed");
        let back = read_body(&bytes, &pool, &paths, &syms).expect("reads back");
        assert!(back.closure_to_frame_fn(at(&back).expect("the coercion")));
        let again = write_body(&back, &pool, &paths, &syms).expect("writes again");
        assert_eq!(again, bytes);
        for (kind, evidence) in [(Coercion::ClosureToFn, 2), (Coercion::WrapSome, 1)] {
            let refused = write_body(&coerced(kind, evidence), &pool, &paths, &syms);
            assert_eq!(
                refused.expect_err("no wire form").what,
                "wire form of coercion evidence"
            );
        }
    }

    #[test]
    fn truncated_location_metadata_is_a_cache_miss_for_both_read_modes() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let mut builder = TirBuilder::new(paths.item("app", "main", "value"), BodyKind::Fn);
        let node = NodeIdx::from_raw(7);
        let block = builder.open_block();
        let value = builder.const_value(Ty::I32, 3);
        let root = builder.close_block(block, Some(value), Ty::I32, node);
        let mut body = builder.finish(root, &[]).expect("valid constant body");
        for kind in [BodyKind::Fn, BodyKind::Init, BodyKind::TestCase] {
            body.kind = kind;
            let bytes = write_body(&body, &pool, &paths, &syms).expect("wire body");
            let locations = 4 + u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
            assert_eq!(super::read_closure_sources(&bytes), Some(vec![node]));
            for end in [0, 3, locations, locations + 1] {
                assert!(super::read_closure_sources(&bytes[..end]).is_none());
            }
            for read_kind in [false, true] {
                let complete =
                    super::read_locations(&bytes, read_kind).expect("complete locations");
                assert_eq!(complete.kind, read_kind.then_some(kind));
                assert_eq!(complete.syn, body.syn);
                assert!(complete.fallback.is_empty());
                for end in [locations, locations + 1, bytes.len() - 1] {
                    assert!(super::read_locations(&bytes[..end], read_kind).is_none());
                }
            }
        }
    }

    #[test]
    fn instance_tables_stop_at_the_type_supplied_by_the_key() {
        let pool = InternPool::new();
        let paths = PathTable::new();
        let syms = ShardedInterner::default();
        let f = paths.item("app", "main", "wrap");
        let w = hd_types::AdtId::Declared(paths.item("app", "main", "W"));
        for depth in [7, 28] {
            let mut arg = Ty::I32;
            let mut rows = 0;
            for _ in 0..depth {
                let ty = pool.intern_ty(&TyData::Adt(w, pool.list(&[arg])));
                let mut b = TirBuilder::new(f, BodyKind::Fn);
                let n = NodeIdx::from_raw(0);
                let blk = b.open_block();
                let x = b.local(ty, syms.intern("p"), local_flags::PARAM, n);
                let get = b.get(x, crate::ir::ReadMode::Use, ty, n);
                b.emit(Tag::Return, get.0, crate::ir::NONE, Ty::NEVER, n);
                let root = b.close_block(blk, None, Ty::NEVER, n);
                let body = b.finish(root, &[]).expect("verifies");
                let (bytes, _) =
                    super::write_body_knowing(&body, &pool, &paths, &syms, &[arg]).expect("write");
                let mut r = super::Reader::new(&bytes[4..]);
                let tables = super::Tables::read_knowing(&mut r, &pool, &paths, &syms, &[arg])
                    .expect("tables");
                rows += tables.rows.len();
                let (back, _) =
                    super::read_body_knowing(&bytes, &pool, &paths, &syms, &[arg]).expect("read");
                assert_eq!(back.local_ty, body.local_ty);
                assert!(read_body(&bytes, &pool, &paths, &syms).is_none());
                arg = ty;
            }
            // One wrapper, its argument list, a positional reference and never.
            assert!(rows <= 4 * depth, "{rows} rows at depth {depth}");
        }
    }

    #[test]
    fn a_body_round_trips_into_a_fresh_run_with_an_equal_hash() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let f = paths.item("app", "main", "f");
        let g = paths.item("app", "main", "g");
        let point = pool.intern_ty(&TyData::Adt(
            hd_types::AdtId::Declared(paths.item("app", "geo", "Point")),
            pool.list(&[]),
        ));
        let mut b = TirBuilder::new(f, BodyKind::Fn);
        let n = NodeIdx::from_raw(0);
        let blk = b.open_block();
        let x = b.local(point, syms.intern("p"), local_flags::PARAM, n);
        let one = b.const_value(Ty::I32, 1);
        let get = b.get(x, crate::ir::ReadMode::Use, point, n);
        let call = b.call(
            &Callee::Item {
                def: g,
                targs: pool.list(&[point]),
            },
            &[get, one],
            Providers::None,
            Ty::I32,
            n,
        );
        let ops = b.refs_record(&[one]);
        let splat = crate::ir::VecOp::Splat as u32;
        b.emit(Tag::Vector, splat, ops, point, n);
        b.emit(Tag::Return, call.0, crate::ir::NONE, Ty::NEVER, n);
        let root = b.close_block(blk, None, Ty::NEVER, n);
        let mut body = b.finish(root, &[]).expect("verifies");
        body.loan_slots = vec![
            crate::ir::LoanSlot {
                call: call.0,
                arg: 0,
                path: vec![
                    crate::ir::LoanField::Variant(1),
                    crate::ir::LoanField::Field(0),
                ],
                origin: 7,
                expand: false,
            },
            crate::ir::LoanSlot {
                call: call.0,
                arg: crate::ir::LoanSlot::RESULT,
                path: vec![],
                origin: 7,
                expand: true,
            },
        ];
        let bytes = write_body(&body, &pool, &paths, &syms).expect("wire");
        let (pool2, paths2, syms2) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        paths2.item("zzz", "a", "b");
        let back = read_body(&bytes, &pool2, &paths2, &syms2).expect("read");
        let again = write_body(&back, &pool2, &paths2, &syms2).expect("wire");
        assert_eq!(body.loan_slots, back.loan_slots);
        let vector = back.tags.iter().position(|&t| t == Tag::Vector);
        assert_eq!(vector.map(|i| back.data[i][0]), Some(splat));
        assert_eq!(tir_hash(&bytes), tir_hash(&again));
        assert_eq!(back.item, paths2.item("app", "main", "f"));
    }
    #[test]
    fn a_local_instantiations_enclosing_types_relocate_into_a_fresh_pool() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let item = paths.item("app", "main", "f");
        let point_def = paths.item("app", "geo", "Point");
        let point = pool.intern_ty(&TyData::Adt(
            hd_types::AdtId::Declared(point_def),
            pool.list(&[]),
        ));
        let index = pool.intern_ty(&TyData::Const(hd_types::ConstValue::Int {
            prim: hd_types::Prim::U32,
            bits: 0,
        }));
        let own = pool.list(&[Ty::I32]);
        let context = pool.list(&[index, point]);
        // Wire-format input: a generic function instance whose runtime
        // signature is empty. The sparse context is compile-time metadata.
        let mut body = crate::ir::Body::new(item, BodyKind::Fn);
        body.extra.extend([5, 0, 0, 1, own.0, context.0]);
        body.tags.push(Tag::Closure);
        body.data.push([0, 0]);
        body.ty.push(Ty::VOID);
        body.syn.push(NodeIdx::NONE);
        body.sub_root.push(0);
        body.sub_params.push(hd_base::Range32::new(0, 0));
        body.sub_flags.push(0);
        let bytes = write_body(&body, &pool, &paths, &syms).expect("wire");
        let (pool2, paths2, syms2) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        paths2.item("other", "module", "first");
        pool2.list(&[Ty::BOOL, Ty::STRING, Ty::I32]);
        let back = read_body(&bytes, &pool2, &paths2, &syms2).expect("read");
        let record = back.record(back.data[0][1]);
        assert_eq!(pool2.list_items(hd_types::TyList(record[3])), [Ty::I32]);
        let context = pool2.list_items(hd_types::TyList(record[4]));
        assert_eq!(pool2.get(context[0]), pool.get(index));
        assert!(
            matches!(pool2.get(context[1]), TyData::Adt(hd_types::AdtId::Declared(def), _)
            if def == paths2.item("app", "geo", "Point"))
        );
        let again = write_body(&back, &pool2, &paths2, &syms2).expect("wire");
        assert_eq!(tir_hash(&bytes), tir_hash(&again));
    }

    /// The phase rides in the hashed prefix: an instance body decodes as
    /// one, and hashes apart from the same columns marked checked.
    #[test]
    fn an_instance_body_keeps_its_phase_and_hashes_apart() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let mut b = TirBuilder::new(paths.item("app", "main", "f"), BodyKind::Fn);
        let n = NodeIdx::from_raw(0);
        let blk = b.open_block();
        let one = b.const_value(Ty::I32, 1);
        b.emit(Tag::Return, one.0, crate::ir::NONE, Ty::NEVER, n);
        let root = b.close_block(blk, None, Ty::NEVER, n);
        let mut body = b.finish(root, &[]).expect("verifies");
        let checked = write_body(&body, &pool, &paths, &syms).expect("wire");
        body.instance = true;
        let bytes = write_body(&body, &pool, &paths, &syms).expect("wire");
        assert_ne!(tir_hash(&bytes), tir_hash(&checked));
        let back = read_body(&bytes, &pool, &paths, &syms).expect("read");
        assert!(back.instance);
        assert_eq!(
            read_body(&checked, &pool, &paths, &syms).map(|b| b.instance),
            Some(false)
        );
    }

    /// An owned body's pass columns ride in the owned section, the
    /// inliner's callee remapped like any ID; a checker's body writes no
    /// such section, so its bytes and hash do not change.
    #[test]
    fn an_owned_body_round_trips_its_pass_columns_into_a_fresh_run() {
        use crate::ir::Storage;
        use hd_base::{LocalId, SubId};
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let f = paths.item("app", "main", "f");
        let g = paths.item("app", "main", "g");
        let mut b = TirBuilder::new(f, BodyKind::Fn);
        let n = NodeIdx::from_raw(0);
        let blk = b.open_block();
        let x = b.local(Ty::I32, syms.intern("x"), local_flags::PARAM, n);
        let get = b.get(x, crate::ir::ReadMode::Use, Ty::I32, n);
        b.emit(Tag::Return, get.0, crate::ir::NONE, Ty::NEVER, n);
        let root = b.close_block(blk, None, Ty::NEVER, n);
        let mut body = b.finish(root, &[]).expect("verifies");
        let checked = write_body(&body, &pool, &paths, &syms).expect("wire");
        body.exit_drops = vec![(SubId::from_raw(0), LocalId::from_raw(0))];
        body.storage = vec![(SubId::from_raw(0), LocalId::from_raw(0), Storage::Static)];
        body.cancel = vec![(1, 2)];
        body.forwarded_reads = vec![(2, 0)];
        body.tail_calls = vec![2];
        body.exit_tree = vec![[0, 2, crate::ir::NONE]];
        body.exits = vec![(1, 0)];
        body.exit_empty = vec![(1, LocalId::from_raw(0))];
        body.pointers.words = vec![1, 0, 0];
        body.pointers.types = vec![Ty::I32];
        body.pointers.defs = vec![g];
        body.taken = vec![2, 0];
        body.anchors = vec![0, crate::ir::NONE, 2];
        body.inlined.frames = vec![[3, 2, g.raw(), 1]];
        body.inlined.origins = vec![[4, 1]];
        body.inlined.shared = vec![(SubId::from_raw(0), 0)];
        body.inlined.captures = vec![(
            SubId::from_raw(0),
            LocalId::from_raw(1),
            LocalId::from_raw(0),
        )];
        let bytes = write_body(&body, &pool, &paths, &syms).expect("wire");
        assert_ne!(
            tir_hash(&bytes),
            tir_hash(&checked),
            "the callee's path row"
        );
        let (pool2, paths2, syms2) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        paths2.item("zzz", "a", "b");
        let back = read_body(&bytes, &pool2, &paths2, &syms2).expect("read");
        assert_eq!(
            back.inlined.frames,
            vec![[3, 2, paths2.item("app", "main", "g").raw(), 1]]
        );
        let mut want = body.clone();
        want.item = back.item;
        want.inlined.frames = back.inlined.frames.clone();
        want.pointers.defs = vec![paths2.item("app", "main", "g")];
        want.local_name = back.local_name.clone();
        assert_eq!(back, want);
        let again = write_body(&back, &pool2, &paths2, &syms2).expect("wire");
        assert_eq!(bytes, again);
        // A checker's body reads back with no pass column.
        let plain = read_body(&checked, &pool2, &paths2, &syms2).expect("read");
        assert!(plain.anchors.is_empty() && plain.inlined.frames.is_empty());
    }

    /// Borrow provenance belongs to the owned section: it survives a
    /// fresh run, changes emission's key, and leaves checked TIR unchanged.
    #[test]
    fn borrowed_parameter_provenance_round_trips_and_clears() -> Result<(), String> {
        use hd_base::LocalId;
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let reference = pool.intern_ty(&TyData::Ref {
            inner: Ty::I32,
            mutable: true,
            counted: false,
        });
        let mut builder = TirBuilder::new(paths.item("app", "main", "f"), BodyKind::Fn);
        let node = NodeIdx::from_raw(0);
        let block = builder.open_block();
        let parameter = builder.local(
            reference,
            syms.intern("parameter"),
            local_flags::PARAM,
            node,
        );
        let argument = builder.get(parameter, crate::ir::ReadMode::Use, reference, node);
        let first = builder.local(reference, syms.intern("first"), 0, node);
        builder.set(first, argument, node);
        let nested_argument = builder.get(first, crate::ir::ReadMode::Use, reference, node);
        let nested = builder.local(reference, syms.intern("nested"), 0, node);
        builder.set(nested, nested_argument, node);
        let root = builder.close_block(block, None, Ty::VOID, node);
        let mut body = builder
            .finish(root, &[])
            .map_err(|error| format!("{error:?}"))?;
        let encode = |body: &crate::ir::Body| {
            write_body(body, &pool, &paths, &syms).map_err(|error| format!("{error:?}"))
        };
        let checked = encode(&body)?;
        let rows = vec![
            (first, argument.0),
            (nested, nested_argument.0),
            (LocalId::from_raw(crate::ir::NONE), argument.0),
        ];
        body.inlined.borrowed = rows.clone();
        let owned = encode(&body)?;
        assert_eq!(tir_hash(&checked), tir_hash(&owned));
        assert_ne!(super::content_hash(&checked), super::content_hash(&owned));
        let (other_pool, other_paths, other_syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        other_paths.item("other", "module", "first");
        other_pool.intern_ty(&TyData::Ref {
            inner: Ty::BOOL,
            mutable: false,
            counted: true,
        });
        let restored = read_body(&owned, &other_pool, &other_paths, &other_syms)
            .ok_or("borrowed provenance did not decode")?;
        assert_eq!(restored.inlined.borrowed, rows);
        let again = write_body(&restored, &other_pool, &other_paths, &other_syms)
            .map_err(|error| format!("{error:?}"))?;
        assert_eq!(again, owned);
        let plain = read_body(&checked, &other_pool, &other_paths, &other_syms)
            .ok_or("checked body did not decode")?;
        assert!(plain.inlined.borrowed.is_empty());
        body.inlined.borrowed[1].1 = argument.0;
        assert_ne!(
            super::content_hash(&owned),
            super::content_hash(&encode(&body)?)
        );
        body.inlined.borrowed.clear();
        assert_eq!(encode(&body)?, checked);
        Ok(())
    }

    /// The location columns' byte lengths, not their word counts, bound
    /// what the content hash skips: a long body's owned rows stay in it,
    /// and moving its nodes, which changes a packed column's length,
    /// stays out.
    #[test]
    fn the_content_hash_covers_a_long_bodys_owned_rows() -> Result<(), String> {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let mut builder = TirBuilder::new(paths.item("app", "main", "f"), BodyKind::Fn);
        let node = NodeIdx::from_raw(0);
        let block = builder.open_block();
        let x = builder.local(Ty::I32, syms.intern("x"), local_flags::PARAM, node);
        for _ in 0..64 {
            builder.get(x, crate::ir::ReadMode::Copy, Ty::I32, node);
        }
        let root = builder.close_block(block, None, Ty::VOID, node);
        let mut body = builder
            .finish(root, &[])
            .map_err(|error| format!("{error:?}"))?;
        let hash = |body: &crate::ir::Body| {
            write_body(body, &pool, &paths, &syms)
                .map(|bytes| super::content_hash(&bytes))
                .map_err(|error| format!("{error:?}"))
        };
        let mut hashes = vec![hash(&body)?];
        body.tail_calls = vec![3];
        hashes.push(hash(&body)?);
        body.tail_calls = vec![4];
        hashes.push(hash(&body)?);
        body.fallback = vec![[5, 0]];
        hashes.push(hash(&body)?);
        for (k, h) in hashes.iter().enumerate() {
            assert!(
                !hashes[..k].contains(h),
                "row change {k} left the hash as it was"
            );
        }
        body.syn.fill(NodeIdx::from_raw(70_000));
        body.local_syn.fill(NodeIdx::from_raw(300));
        assert_eq!(hash(&body)?, hashes[3], "a moved body keeps its hash");
        Ok(())
    }

    /// The encoded bytes of a body with every column written, checker's
    /// and owned, are pinned: changes to the format require a cache layout bump.
    #[test]
    fn every_column_encodes_to_the_pinned_bytes() {
        use crate::ir::{CaptureMode, Storage};
        use hd_base::{LocalId, SubId};
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let g = paths.item("app", "main", "g");
        let mut b = TirBuilder::new(paths.item("app", "main", "f"), BodyKind::Fn);
        let n = NodeIdx::from_raw(5);
        let blk = b.open_block();
        let x = b.local(
            Ty::prim(hd_types::Prim::I64),
            syms.intern("x"),
            local_flags::PARAM,
            n,
        );
        let get = b.get(
            x,
            crate::ir::ReadMode::Use,
            Ty::prim(hd_types::Prim::I64),
            n,
        );
        let wide = b.const_value(Ty::prim(hd_types::Prim::I64), u64::MAX - 1);
        let sum = b.prim(
            crate::ir::PrimOp::Add as u32,
            &[get, wide],
            Ty::prim(hd_types::Prim::I64),
            n,
        );
        b.emit(Tag::Return, sum.0, crate::ir::NONE, Ty::NEVER, n);
        let root = b.close_block(blk, None, Ty::NEVER, n);
        let mut body = b.finish(root, &[]).expect("verifies");
        let checked = write_body(&body, &pool, &paths, &syms).expect("wire");
        body.strings = vec!["piece".into()];
        body.label = "label".into();
        body.const_inits = vec![(g, Ty::prim(hd_types::Prim::I64), [7, 0])];
        body.const_values = vec![(
            g,
            Ty::prim(hd_types::Prim::I64),
            hd_base::Range32::new(0, 3),
        )];
        body.const_words = vec![crate::ir::const_value::SCALAR, 7, 0];
        body.cap_local = vec![LocalId::from_raw(0)];
        body.cap_mode = vec![CaptureMode::Shared];
        body.held_args = vec![(1, 0)];
        body.fallback = vec![[2, 1]];
        body.loan_slots = vec![crate::ir::LoanSlot {
            call: 1,
            arg: 0,
            path: vec![crate::ir::LoanField::Field(2)],
            origin: 3,
            expand: true,
        }];
        body.instance = true;
        body.exit_drops = vec![(SubId::from_raw(0), LocalId::from_raw(0))];
        body.storage = vec![(SubId::from_raw(0), LocalId::from_raw(0), Storage::Cell)];
        body.cancel = vec![(1, 2)];
        body.forwarded_reads = vec![(2, 0)];
        body.anchors = vec![0, crate::ir::NONE, 2];
        body.inlined.frames = vec![[3, 2, g.raw(), 1]];
        body.inlined.origins = vec![[4, 1]];
        body.inlined.shared = vec![(SubId::from_raw(0), 0)];
        body.inlined.captures = vec![(
            SubId::from_raw(0),
            LocalId::from_raw(1),
            LocalId::from_raw(0),
        )];
        let owned = write_body(&body, &pool, &paths, &syms).expect("wire");
        let hex = |bytes: &[u8]| format!("{:032x}", hd_base::hash128(bytes).0);
        assert_eq!(
            (checked.len(), hex(&checked), owned.len(), hex(&owned)),
            (
                276,
                "613eb4fa81b020bb4ea6af9d9f7f9236".to_owned(),
                466,
                "3c37a8f162a53971de182a3d60efbbce".to_owned()
            )
        );
    }

    #[test]
    fn compact_preserves_first_reach_of_shared_ids() -> Result<(), String> {
        let paths = PathTable::new();
        let f = paths.item("app", "main", "f");
        let n = NodeIdx::from_raw(0);
        for width in [1, 64, 1024] {
            for reverse in [false, true] {
                let mut b = TirBuilder::new(f, BodyKind::Fn);
                let block = b.open_block();
                let mut places = Vec::new();
                for i in 0..width {
                    let def = paths.item("app", "main", &format!("global{i}"));
                    let place = Place {
                        root: PlaceRoot::Global(def, Ty::I32),
                        proj: vec![],
                    };
                    if reverse {
                        b.place(&place); // leave a gap before each reached record
                    }
                    places.push((b.place(&place), def));
                }
                if reverse {
                    places.reverse();
                }
                for &(at, _) in &places {
                    let value = b.emit(Tag::Read, at, ReadMode::Use as u32, Ty::I32, n);
                    b.emit(Tag::Store, at, value.0, Ty::VOID, n);
                }
                let root = b.close_block(block, None, Ty::VOID, n);
                let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
                let (packed, words) = super::compact(&body).map_err(|e| format!("{e:?}"))?;
                assert_eq!(matches!(packed, std::borrow::Cow::Borrowed(_)), !reverse);
                assert_eq!(words.len(), 2 * width);
                let fresh = super::body_id_words(&packed).map_err(|e| format!("{e:?}"))?;
                assert_eq!(fresh.len(), words.len());
                for ((pair, expected), (_, def)) in words
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .zip(fresh.as_chunks::<2>().0)
                    .zip(places)
                {
                    assert!(matches!(
                        pair,
                        [super::IdWord::Def(_), super::IdWord::Ty(_)]
                    ));
                    assert_eq!(pair[0].at(), expected[0].at());
                    assert_eq!(pair[1].at(), expected[1].at());
                    assert_eq!(packed.extra[pair[0].at()], def.raw());
                }
            }
        }
        Ok(())
    }

    /// A record nothing reaches, such as an inlined call's callee record,
    /// is not written: two runs that intern paths in another order write
    /// the same bytes, and the reached records move with their pointers.
    #[test]
    fn an_unreached_record_is_not_written() {
        let encode = |earlier: usize| {
            let (pool, paths, syms) = (
                InternPool::new(),
                PathTable::new(),
                ShardedInterner::default(),
            );
            for k in 0..earlier {
                paths.item("app", "other", &format!("x{k}"));
            }
            let f = paths.item("app", "main", "f");
            let g = paths.item("app", "main", "g");
            let mut b = TirBuilder::new(f, BodyKind::Fn);
            let n = NodeIdx::from_raw(0);
            let blk = b.open_block();
            let x = b.local(Ty::I32, syms.intern("x"), local_flags::PARAM, n);
            let get = b.get(x, crate::ir::ReadMode::Use, Ty::I32, n);
            let call = b.call(
                &Callee::Item {
                    def: g,
                    targs: pool.list(&[]),
                },
                &[get],
                Providers::None,
                Ty::I32,
                n,
            );
            b.emit(Tag::Return, call.0, crate::ir::NONE, Ty::NEVER, n);
            let root = b.close_block(blk, None, Ty::NEVER, n);
            let mut body = b.finish(root, &[]).expect("verifies");
            assert!(body.sub_param_locals(0).is_empty());
            // A dead callee record in front of every live one.
            let dead = paths.item("app", "main", "dead").raw();
            let shift = 4;
            for i in 0..body.len() {
                let (oa, ob) = body.tags[i].operands();
                for (k, op) in [oa, ob].into_iter().enumerate() {
                    let w = body.data[i][k];
                    let pointer = matches!(
                        op,
                        crate::ir::Op::Record | crate::ir::Op::Values | crate::ir::Op::Blocks
                    ) || (op == crate::ir::Op::Place
                        && w & crate::ir::place::BARE_LOCAL == 0);
                    if pointer && w != crate::ir::NONE {
                        body.data[i][k] = w + shift;
                    }
                }
            }
            // A root with a parameter record points into `extra` too.
            let list = u32::try_from(body.extra.len()).expect("extra");
            body.extra.extend([1, 0]);
            body.sub_params[0] = hd_base::Range32::new(list, 1);
            body.extra.splice(0..0, [3, 0, dead, 0]);
            for r in &mut body.sub_params {
                r.start += shift;
            }
            // A nested range is authoritative even when its prefix names
            // more words. Empty nested ranges may have unrelated or stale
            // offsets, just like a copied body's default root.
            let child = list + 2 + shift;
            body.extra.extend([7, 0]);
            for range in [
                hd_base::Range32::new(child, 1),
                hd_base::Range32::default(),
                hd_base::Range32::new(u32::MAX, 0),
            ] {
                body.sub_root.push(root.0);
                body.sub_params.push(range);
                body.sub_flags.push(0);
            }
            assert_eq!(body.sub_param_locals(1), &[0]);
            assert!(body.sub_param_locals(2).is_empty());
            assert!(body.sub_param_locals(3).is_empty());
            let bytes = write_body(&body, &pool, &paths, &syms).expect("wire");
            let back = read_body(&bytes, &pool, &paths, &syms).expect("read");
            assert_eq!(back.extra.len() + 4, body.extra.len());
            assert_eq!(super::read_closure_sources(&bytes), Some(vec![n; 4]));
            assert_eq!(back.sub_param_locals(0), &[0]);
            assert_eq!(back.sub_param_locals(1), &[0]);
            for sub in [2, 3] {
                assert!(back.sub_param_locals(sub).is_empty());
                assert_eq!(back.sub_params[sub], hd_base::Range32::default());
            }
            let words = back.record(back.data[call.0 as usize][0]);
            assert_eq!(
                words[1],
                g.raw(),
                "the live callee record moved with its call"
            );
            bytes
        };
        assert_eq!(encode(0), encode(3));
    }

    /// An elaborated drop's `CellFlag` holds its place word in a constant
    /// (`pkg.own.elaborate`): a record nothing reaches before the place's
    /// moves it when the wire form compacts `extra`, and the constant
    /// moves with it, so the flag still names the drop's place.
    #[test]
    fn a_cell_flag_place_moves_with_its_record() {
        use crate::ir::{IntrinsicOp, Proj, Ref};
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let f = paths.item("app", "main", "f");
        let mut b = TirBuilder::new(f, BodyKind::Fn);
        let n = NodeIdx::from_raw(0);
        let blk = b.open_block();
        let x = b.local(Ty::I32, syms.intern("x"), local_flags::PARAM, n);
        b.words_record(&[7, 7, 7]);
        let want = Place {
            root: PlaceRoot::Local(x),
            proj: vec![Proj::Deref, Proj::Field(1)],
        };
        let at = b.place(&want);
        let word = b.const_value(Ty::I32, u64::from(at));
        let args = b.refs_record(&[word]);
        b.emit(
            Tag::Intrinsic,
            IntrinsicOp::CellFlag as u32,
            args,
            Ty::BOOL,
            n,
        );
        let root = b.close_block(blk, None, Ty::VOID, n);
        let body = b.finish(root, &[]).expect("verifies");
        let bytes = write_body(&body, &pool, &paths, &syms).expect("wire");
        let back = read_body(&bytes, &pool, &paths, &syms).expect("read");
        let Ref(k) = Ref(back.record(back.data[0][1])[0]);
        let moved = back.consts[(k & !Ref::CONST_BIT) as usize].1;
        assert_ne!(moved, u64::from(at), "the unreached record left `extra`");
        let moved = u32::try_from(moved).expect("a place word");
        assert_eq!(back.decode_place(moved), Some(want));
    }

    /// `counter.count += 1` on a top-level binding: a `Read` and a `Store`
    /// sharing one place record whose root's `DefId` and `Ty` are IDs.
    #[test]
    fn a_shared_global_place_is_remapped_once() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let counter_ty = |pool: &InternPool, paths: &PathTable| {
            pool.intern_ty(&TyData::Adt(
                hd_types::AdtId::Declared(paths.item("app", "main", "Counter")),
                pool.list(&[]),
            ))
        };
        let f = paths.item("app", "main", "f");
        let counter = paths.item("app", "main", "counter");
        let ty = counter_ty(&pool, &paths);
        let mut b = TirBuilder::new(f, BodyKind::Fn);
        let n = NodeIdx::from_raw(0);
        let blk = b.open_block();
        let at = b.place(&Place {
            root: PlaceRoot::Global(counter, ty),
            proj: vec![crate::ir::Proj::Field(0)],
        });
        let read = b.emit(Tag::Read, at, ReadMode::Use as u32, Ty::I32, n);
        let one = b.const_value(Ty::I32, 1);
        let sum = b.prim(crate::ir::PrimOp::Add as u32, &[read, one], Ty::I32, n);
        b.emit(Tag::Store, at, sum.0, Ty::VOID, n);
        let root = b.close_block(blk, None, Ty::VOID, n);
        let body = b.finish(root, &[]).expect("verifies");
        let bytes = write_body(&body, &pool, &paths, &syms).expect("wire");
        let (pool2, paths2, syms2) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        paths2.item("zzz", "a", "b");
        pool2.product(pool2.list(&[Ty::I32, Ty::BOOL]), None);
        let back = read_body(&bytes, &pool2, &paths2, &syms2).expect("read");
        let want = Place {
            root: PlaceRoot::Global(
                paths2.item("app", "main", "counter"),
                counter_ty(&pool2, &paths2),
            ),
            proj: vec![crate::ir::Proj::Field(0)],
        };
        for i in [0, 2] {
            assert_eq!(back.decode_place(back.data[i][0]).as_ref(), Some(&want));
        }
        let again = write_body(&back, &pool2, &paths2, &syms2).expect("wire");
        assert_eq!(tir_hash(&bytes), tir_hash(&again));
        // The other two mappers, once per shared word too.
        let mut moved = body.clone();
        map_body_types(&mut moved, &|t| Ty(t.0 + 100), &|l| l);
        let PlaceRoot::Global(_, t) = moved.decode_place(at).expect("place").root else {
            panic!("a global root");
        };
        assert_eq!(t, Ty(ty.0 + 100));
        let mut moved = body;
        map_ids(
            &mut moved,
            &|d| hd_base::DefId::from_raw(d.raw() + 100),
            &|t| t,
            &|l| l,
        )
        .expect("mapped");
        let PlaceRoot::Global(d, _) = moved.decode_place(at).expect("place").root else {
            panic!("a global root");
        };
        assert_eq!(d.raw(), counter.raw() + 100);
    }
}
