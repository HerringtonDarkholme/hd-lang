//! The emitter's side of a ported emit stage (#3384, `hd_driver::selfhost`):
//! what a link gives an emitter written in hd, and the stored units
//! ([`crate::module::wire`]) that come back.
//!
//! A link asks once, for each instance whose unit the store does not
//! hold ([`Link`]): their settled TIR bodies (`hd_tir::wire`), what only
//! the driver knows of each, and the program's file
//! ([`hd_mono::Collected::file`]), where the stage reads the instances and
//! what they call. The answer is one unit per instance, in the form the unit
//! store keeps, or a refusal, which ends the build. Both cross as one blob
//! ([`Link::encode`], [`read_units`]), so no call crosses per function.
//!
//! Prior art: rustc's codegen units cross to a separate `lto` or Cranelift
//! worker as serialized work products, and a distributed `ThinLTO` backend
//! gets one bitcode module plus the summary index of what it imports. As
//! there, the request holds each instance's body and the whole program's
//! summary, of which a unit reads what it names.
//!
//! **What a unit read.** Its instance's row and body are in its key. The
//! stage lists each other instance whose row it read, which are its calls'
//! ([`Reads`]), and what the driver read of other bodies to answer about one
//! ([`Link::callee_bodies`]) or about a body's calls is recorded here; the
//! unit is stored with both (`crates/hd_wasm/DESIGN.md` §23.44). What the
//! emitter asks of a type (`pkg.emit.asking`) is the one part not recorded:
//! it is a function of the type's declarations and closure representations
//! and the link's mutation targets, which the unit's key or a read
//! instance's content holds.
//!
//! cost: O(the asked instances' distinct bodies and the types they name), and
//! one copy of the program's file; decoding the answer is O(the units'
//! bytes).

use std::sync::{Mutex, PoisonError};

use hd_base::SliceSort as _;
use hd_base::hash::hash_map::Entry;
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, HashMap, HashSet, InstId, NotImplemented, Stage, StageResult};
use hd_intern::{PathTable, ShardedInterner};
use hd_mono::{Sub, VTableId};
use hd_tir::ir::{Body, BodyKind};
use hd_types::wire::{TableWriter, Tables};
use hd_types::{InternPool, Ty};

use crate::module::wire::{Out, Wire};
use crate::module::{Facts, InitValue, Module, ShimRequest};
use crate::{Input, Reads as _, SummaryReads};

/// The version of [`Link::encode`]'s form, which the port checks.
pub(crate) const VERSION: u32 = 15;

/// The bits of a link's options word.
pub(crate) mod options {
    pub(crate) const WASM64: u32 = 1;
    pub(crate) const RELEASE: u32 = 1 << 1;
    pub(crate) const OPTIMIZED: u32 = 1 << 2;
    pub(crate) const CHECKED: u32 = 1 << 3;
    pub(crate) const PROMOTE_ARGS: u32 = 1 << 5;
    pub(crate) const MUL_DIVIDE: u32 = 1 << 6;
    pub(crate) const OPEN_WORLD: u32 = 1 << 7;
    pub(crate) const WIDE_ARITHMETIC: u32 = 1 << 8;
    // Bits 4, 9 and 10 say what the program's file holds, where the stage
    // reads it.
    /// Each instruction's place in the source, and what counts and locals
    /// are called, for development tools.
    pub(crate) const ORIGINS: u32 = 1 << 11;
}

/// The bits of an instance's flags word that the driver gives; the stage
/// works out the others (`pkg.emit.request`).
pub(crate) mod flags {
    /// An entry root, and one a scenario holds.
    pub(crate) const ROOT: u32 = 1 << 2;
    pub(crate) const HELD: u32 = 1 << 3;
    /// A held poll flags its frame active.
    pub(crate) const HELD_ACTIVE: u32 = 1 << 10;
    /// Its body is a function's own: a fact's, a handle's or an init's keeps
    /// its result in a cell.
    pub(crate) const FUNCTION: u32 = 1 << 11;
}

/// The count shims that a link asks for.
#[derive(Default)]
pub(crate) struct AskShims {
    pub asked: Vec<ShimRequest>,
    /// When it asks for each one that those reach too: the keys of the ones
    /// that it has.
    pub had: Option<Vec<Hash128>>,
}

/// One instance to emit.
struct Inst {
    /// Its row in the program.
    id: InstId,
    /// Its body among [`Link::bodies`]; none for an adapter that forwards
    /// to its target.
    body: Option<u32>,
    flags: u32,
    /// The one call of an adapter's body.
    call: Option<u32>,
    /// The constant bindings in memory that an initializer starts
    /// ([`crate::module::Facts::slot_consts`]), and those of several values
    /// ([`crate::module::Facts::init_values`]).
    consts: Vec<(Hash128, Ty, u64)>,
    aggregates: Vec<InitValue>,
}

/// What an instance's part of a request was made from, beside the
/// instance itself: what its unit is stored with.
pub(crate) struct Reads {
    /// Each instance the part holds a fact of, by key.
    pub(crate) insts: Vec<Hash128>,
    /// What making it read of other bodies ([`crate::UnitStore::record`]).
    pub(crate) summaries: SummaryReads,
}

/// What one link asks of a ported emitter.
pub struct Link<'i, 'a> {
    input: &'i Input<'a>,
    m: &'i Module,
    options: u32,
    bodies: Vec<&'a Body>,
    /// What each body's calls do with counts and memory, with what answering
    /// it read, which every instance of the body reads.
    body_calls: Vec<(crate::BodyCalls, SummaryReads)>,
    insts: Vec<Inst>,
    /// The count shims it asks for.
    shims: AskShims,
    /// What reading each callee's body read, by its key, once the stage asked
    /// about it.
    callees: Mutex<HashMap<Hash128, SummaryReads>>,
}

/// What a callee's own body says, for the stage: whether it is a function's,
/// its parameters as its locals have them, which is what it counts by, and
/// what it does with those it may take by address ([`Body::taken`]).
pub struct CalleeBody {
    pub function: bool,
    pub params: Vec<Ty>,
    pub taken: Vec<u32>,
}

/// One unit's stored bytes and the types they name.
pub type Unit = (Vec<u8>, Vec<Ty>);

/// A unit, with the instances that the stage read other than its own.
pub type Emitted = (Unit, Vec<Hash128>);

/// What a link asks of the program's tables (`pkg.tables.program`).
pub struct TableAsks<'a> {
    /// Each distinct coercion to a trait value that a unit names: collection's
    /// table for it, and its payload's type.
    pub coercions: Vec<(VTableId, Ty)>,
    /// The functions the entry runs, as it lists them.
    pub roots: Vec<DefId>,
    /// [`Input::host_refs`].
    pub refs: &'a [(Ty, Hash128)],
    /// `std.core.Result`.
    pub result: DefId,
    pub open: bool,
    /// Whether the program runs steps.
    pub steps: bool,
    /// The program ([`hd_mono::Collected::file`]).
    pub program: &'a [u8],
}

impl<'a> TableAsks<'a> {
    /// What every ask of `input`'s link says.
    pub(crate) fn new(input: &'a Input<'_>, m: &'a Facts) -> Self {
        TableAsks {
            coercions: Vec::new(),
            roots: Vec::new(),
            refs: input.host_refs,
            result: input.result,
            open: m.open_world,
            steps: input.entry.steps(),
            program: &input.collected.file,
        }
    }
}

/// A program's tables in the stored form of `pkg.emit.tables`, which the
/// linker alone reads; and the count shims they ask for, each with its shape.
pub struct Program {
    pub(crate) bytes: Vec<u8>,
    pub(crate) shims: Vec<(Hash128, ShimRequest)>,
}

impl Program {
    /// The tables `bytes`, which ask for the shims stored as `shims` over
    /// `types`; `None` when these do not read.
    #[must_use]
    pub fn read(bytes: Vec<u8>, shims: &[u8], types: &[Ty]) -> Option<Self> {
        let shims = crate::module::wire::read(shims, types)?;
        Some(Program { bytes, shims })
    }
}

/// Why the emitter made no unit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub why: String,
    /// The limit of the language that the link's types broke first.
    pub limit: Option<Broken>,
}

/// What breaks a limit of the language, so that it has no layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Broken {
    /// A value of the type is too large.
    TooLarge(Ty),
    /// So are a closure's captures together.
    Captures,
    /// The vector type has no such number of lanes.
    Lanes(Ty),
}

/// The emitter, outside this crate: the driver's, which has the program's
/// tables to write a [`Link`] with and runs the stage.
pub trait Emitter: Sync {
    /// The units of `link`'s instances and count shims, in order, each or
    /// why the stage refused it.
    fn emit(&self, link: &Link<'_, '_>) -> StageResult<Vec<Result<Emitted, Refused>>>;
    /// The program's tables that `asks` asks for.
    fn tables(&self, asks: &TableAsks<'_>) -> StageResult<Program>;
    /// What a value of each of `tys` takes, its size and alignment; `None` for
    /// one that is too large for a value.
    fn sizes(&self, tys: &[Ty]) -> StageResult<Vec<Option<(u32, u32)>>>;
    /// The module of the link that `request` asks for
    /// (`crate::module::request`).
    fn link(&self, request: Vec<u8>) -> StageResult<Vec<u8>>;
}

impl<'i, 'a> Link<'i, 'a> {
    /// What the link of `input`, prepared in `m`, asks of instances `ids`.
    /// `groups` numbers its distinct bodies.
    ///
    /// # Errors
    /// What the program answers of a body's calls ([`Input::body_calls`]).
    pub(crate) fn new(
        input: &'i Input<'a>,
        m: &'i Module,
        groups: &crate::emit::BodyGroups<'a>,
        ids: &[InstId],
    ) -> StageResult<Self> {
        let mut link = Self::of_shims(input, m, AskShims::default());
        let numbers = link.ask_calls(groups, ids)?;
        for &id in ids {
            let body = groups.index(id).and_then(|at| numbers.get(&at));
            link.insts.push(link.inst(id, body.copied()));
        }
        Ok(link)
    }

    /// What the link of `input`, merged in `m`, asks of count shims `shims`.
    pub(crate) fn of_shims(input: &'i Input<'a>, m: &'i Module, shims: AskShims) -> Self {
        let bit = |on: bool, b: u32| if on { b } else { 0 };
        let options = bit(m.target.memory64(), options::WASM64)
            | bit(input.release(), options::RELEASE)
            | bit(input.optimized(), options::OPTIMIZED)
            | bit(input.runtime.checked.is_some(), options::CHECKED)
            | bit(input.promote_args(), options::PROMOTE_ARGS)
            | bit(input.mul_divide(), options::MUL_DIVIDE)
            | bit(m.open_world, options::OPEN_WORLD)
            | bit(input.features.wide_arithmetic, options::WIDE_ARITHMETIC)
            | bit(m.track_origins, options::ORIGINS);
        Link {
            input,
            m,
            options,
            bodies: Vec::new(),
            body_calls: Vec::new(),
            insts: Vec::new(),
            shims,
            callees: Mutex::default(),
        }
    }

    /// Whether an answer of `n` units holds what this link asks for.
    fn answers(&self, n: usize) -> bool {
        let least = self.insts.len() + self.shims.asked.len();
        n == least || self.shims.had.is_some() && n > least
    }

    fn asked(&self) -> std::sync::MutexGuard<'_, HashMap<Hash128, SummaryReads>> {
        self.callees.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the body of instance `row` says to its callers; `None` for one
    /// with no body of its own, whose signature says it.
    pub fn callee_body(&self, row: u32) -> Option<CalleeBody> {
        let id = InstId::from_raw(row);
        let key = *self.input.collected.table.key.get(id.idx())?;
        let (body, reads) = crate::recorded(self.input, || (self.input.body)(id));
        self.asked().insert(key, reads);
        let b = body?;
        Some(CalleeBody {
            function: b.kind == BodyKind::Fn,
            params: crate::emit::params_of(b),
            taken: b.taken.clone(),
        })
    }

    /// Instance `id`'s part, whose body, if it is asked for, is `body`.
    fn inst(&self, id: InstId, body: Option<u32>) -> Inst {
        let (input, m) = (self.input, self.m);
        let t = &input.collected.table;
        let (key, item) = (t.key[id.idx()], t.item[id.idx()]);
        let b = body.map(|at| self.bodies[at as usize]);
        let bit = |on: bool, b: u32| if on { b } else { 0 };
        let held = input.entry.held(item);
        Inst {
            id,
            body,
            flags: bit(input.entry.root(item), flags::ROOT)
                | bit(held.is_some(), flags::HELD)
                | bit(held == Some(true), flags::HELD_ACTIVE)
                | bit(b.is_some_and(|b| b.kind == BodyKind::Fn), flags::FUNCTION),
            call: (b.filter(|_| t.sub[id.idx()] == Sub::Adapter)).map(crate::emit::one_call),
            consts: m.slot_consts.get(&key).cloned().unwrap_or_default(),
            aggregates: m.init_values.get(&key).cloned().unwrap_or_default(),
        }
    }

    /// Numbers the bodies of instances `ids`, each once, and asks what their
    /// calls do, all together: they name mostly the same callees. Returns the
    /// numbers, by each body's group.
    ///
    /// Cost: one look at each instance.
    fn ask_calls(
        &mut self,
        groups: &crate::emit::BodyGroups<'a>,
        ids: &[InstId],
    ) -> StageResult<HashMap<usize, u32>> {
        let input = self.input;
        let mut numbers = HashMap::default();
        for &id in ids {
            let Some(at) = groups.index(id) else {
                continue;
            };
            // An adapter that forwards to its target runs no body.
            let adapter = matches!(input.collected.table.sub[id.idx()], Sub::Adapter);
            if adapter && !input.collected.instance_bodies.contains_key(&id) {
                continue;
            }
            if let Entry::Vacant(new) = numbers.entry(at) {
                new.insert(hd_tir::ir::u32_of(self.bodies.len()));
                self.bodies.push(groups.distinct[at]);
            }
        }
        let named = self.options & (options::ORIGINS | options::CHECKED) != 0;
        let out = &mut self.body_calls;
        (input.body_calls)(&self.bodies, named, &mut |make| {
            crate::work::body_calls();
            out.push(crate::recorded(input, &mut *make));
        })?;
        Ok(numbers)
    }

    /// What unit `k` of the answer, for which the stage read `insts`, was made
    /// from.
    pub(crate) fn reads_of(&self, k: usize, insts: Vec<Hash128>) -> Reads {
        let input = self.input;
        let callees = self.asked();
        let ((), summaries) = crate::recorded(input, || {
            if let Some(body) = self.insts.get(k).and_then(|i| i.body) {
                crate::absorb(input, &self.body_calls[body as usize].1);
            }
            for reads in insts.iter().filter_map(|key| callees.get(key)) {
                crate::absorb(input, reads);
            }
        });
        Reads { insts, summaries }
    }

    /// The request's bytes (`pkg.emit.request`): the version, the build's
    /// `settings`, the type tables, the types it names by row, then the
    /// options, bodies, addressed bindings, instances and shims, each type by
    /// its position in that list, and the program. A body with no wire form
    /// costs only the instances made from it ([`Request`]).
    ///
    /// # Errors
    /// A type that no cache entry can hold.
    pub fn encode(
        &self,
        settings: &[u8],
        pool: &InternPool,
        paths: &PathTable,
        syms: &ShardedInterner,
    ) -> StageResult<Request> {
        let (input, m) = (self.input, self.m);
        let mut o = Out::default();
        // The tables of the whole request, its bodies' included.
        let mut tw = TableWriter::new(pool, paths, syms);
        o.w.u32(self.options);
        for key in [
            input.float_ops.pow,
            input.float_ops.rem,
            input.float_ops.pow_f32,
        ] {
            key.put(&mut o);
        }
        input.runtime.retain.put(&mut o);
        o.w.len_of(&self.bodies);
        // The top-level bindings a body can refer to: every path its form
        // names.
        let refused = put_bodies(&self.bodies, &mut o.w, &mut tw);
        let named: HashSet<Hash128> = tw.paths().map(|p| paths.hash(p)).collect();
        for (calls, _) in &self.body_calls {
            calls.owned.put(&mut o);
            calls.kept.put(&mut o);
            calls.quiet.put(&mut o);
        }
        let started: HashSet<Hash128> = (self.insts.iter())
            .flat_map(|i| {
                (i.consts.iter().map(|c| c.0)).chain(i.aggregates.iter().map(|v| v.binding))
            })
            .collect();
        let mut addressed: Vec<_> = (m.addressed.iter())
            .filter(|&(h, _)| named.contains(h) || started.contains(h))
            .collect();
        addressed.sort_stable_by_key(|a| *a.0);
        o.w.len_of(&addressed);
        for (h, at) in addressed {
            h.put(&mut o);
            at.put(&mut o);
            m.objects.contains(h).put(&mut o);
        }
        let loan = input.runtime.loan;
        for key in [
            loan.share,
            loan.unshare,
            loan.shared,
            input.runtime.cycle.marking,
        ] {
            key.put(&mut o);
        }
        o.w.len_of(&self.insts);
        for i in &self.insts {
            i.put(&mut o);
        }
        o.w.len_of(&self.shims.asked);
        for ask in &self.shims.asked {
            // Only a unit's own request says the shape.
            Hash128::default().put(&mut o);
            ask.put(&mut o);
        }
        self.shims.had.put(&mut o);
        o.w.blob(&input.collected.file);
        let mut w = Writer::default();
        w.u32(VERSION);
        w.blob(settings);
        let tys = (o.tys.iter().map(|&t| tw.ty(t))).collect::<StageResult<Vec<u32>>>()?;
        let items = [input.shim_items.0, input.shim_items.1].map(|d| tw.def(d));
        tw.write(&mut w);
        w.len_of(&tys);
        for row in tys.into_iter().chain(items) {
            w.u32(row);
        }
        w.bytes.extend_from_slice(&o.w.bytes);
        let refused = (self.insts.iter().enumerate())
            .filter_map(|(k, i)| Some((k, refused.get(&i.body?)?.clone())))
            .collect();
        Ok(Request {
            bytes: w.bytes,
            refused,
        })
    }
}

impl Inst {
    fn put(&self, o: &mut Out) {
        o.w.u32(self.id.raw());
        self.body.put(o);
        self.flags.put(o);
        self.call.put(o);
        o.w.len_of(&self.consts);
        for (binding, t, bits) in &self.consts {
            binding.put(o);
            t.put(o);
            o.w.u64(*bits);
        }
        o.w.len_of(&self.aggregates);
        for v in &self.aggregates {
            v.binding.put(o);
            v.ty.put(o);
            v.words.put(o);
            v.written.put(o);
            v.reruns.put(o);
        }
    }
}

/// A link's request, and the instances it could not ask for: their bodies
/// have no wire form.
pub struct Request {
    pub bytes: Vec<u8>,
    /// Each such instance by its place in the link, and the writer's reason.
    refused: Vec<(usize, String)>,
}

impl Request {
    /// Gives each instance this request could not ask for its own reason, in
    /// place of what the stage says of the empty body it was sent.
    pub fn settle<T>(&self, units: &mut [Result<T, Refused>]) {
        for (k, why) in &self.refused {
            units[*k] = Err(Refused {
                why: why.clone(),
                limit: None,
            });
        }
    }
}

/// Writes each body as a blob whose rows are in `t`, the request's tables. A
/// body with no wire form is an empty blob, which the stage refuses alone, so one
/// such body costs the link its instances and no other. Returns those bodies'
/// places, each with the writer's reason.
///
/// cost: one encoding of each distinct body's columns, and one row for each
/// type, path and name of them all.
fn put_bodies(bodies: &[&Body], w: &mut Writer, t: &mut TableWriter<'_>) -> HashMap<u32, String> {
    let mut refused = HashMap::default();
    for (at, b) in bodies.iter().enumerate() {
        let from = w.bytes.len();
        w.u32(0);
        if let Err(why) = hd_tir::wire::write_body_in(b, t, w) {
            w.bytes.truncate(from + 4);
            refused.insert(hd_tir::ir::u32_of(at), why.what);
        }
        let size = hd_tir::ir::u32_of(w.bytes.len() - from - 4);
        w.bytes[from..from + 4].copy_from_slice(&size.to_le_bytes());
    }
    refused
}

/// What the stage's answer says of a unit (`pkg.emit.emitter`).
const REFUSED: u8 = 0;
const UNIT: u8 = 1;
const TOO_LARGE: u8 = 2;
const CAPTURES: u8 = 3;
const LANES: u8 = 4;

/// Reads the stage's answer: the steps it took, then the units `link` asks
/// for, with why it refused each other.
///
/// # Errors
/// Bytes that are not those units: a bug of the stage that wrote them.
pub fn read_units(
    bytes: &[u8],
    link: &Link<'_, '_>,
    pool: &InternPool,
    paths: &PathTable,
    syms: &ShardedInterner,
) -> StageResult<Vec<Result<Emitted, Refused>>> {
    let bug = |why: &str| {
        NotImplemented::bug(
            Stage::Emit,
            format!("the `code` stage did not emit the link's units: {why}"),
        )
    };
    let r = &mut Reader::new(bytes);
    if r.u8() == 0 {
        return Err(bug(r.str()));
    }
    let mut read = || {
        crate::work::emission(r.u64());
        let tables = Tables::read(r, pool, paths, syms)?;
        let n = r.count();
        if !link.answers(n) {
            return None;
        }
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            let status = r.u8();
            if status == UNIT {
                let tys = (0..r.count())
                    .map(|_| tables.ty(r.u32()))
                    .collect::<Option<Vec<_>>>()?;
                let read = (0..r.count()).map(|_| r.hash()).collect();
                out.push(Ok(((r.blob().to_vec(), tys), read)));
                continue;
            }
            let ty = r.u32();
            let limit = match status {
                REFUSED => None,
                TOO_LARGE => Some(Broken::TooLarge(tables.ty(ty)?)),
                CAPTURES => Some(Broken::Captures),
                LANES => Some(Broken::Lanes(tables.ty(ty)?)),
                _ => return None,
            };
            let why = r.str().to_owned();
            out.push(Err(Refused { why, limit }));
        }
        (r.ok() && r.at_end()).then_some(out)
    };
    read().ok_or_else(|| bug("the answer is of another form"))
}

#[cfg(test)]
mod tests {
    use super::{Refused, Request, Unit, put_bodies};
    use hd_base::NodeIdx;
    use hd_base::wire::{Reader, Writer};
    use hd_intern::{PathTable, ShardedInterner};
    use hd_tir::ir::{Body, BodyKind, Coercion, NONE, Tag, TirBuilder};
    use hd_types::wire::TableWriter;
    use hd_types::{InternPool, Ty};

    /// A body with no wire form costs a link the units made from it, with
    /// the writer's reason, and no other unit.
    #[test]
    fn a_body_with_no_wire_form_declines_its_own_units() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let body = |name: &str, evidence: u32| -> Body {
            let mut b = TirBuilder::new(paths.item("app", "main", name), BodyKind::Fn);
            let node = NodeIdx::from_raw(0);
            let block = b.open_block();
            let value = b.const_value(Ty::I32, 3);
            let record = u32::try_from(b.body_mut().extra.len()).expect("a small body");
            let coercion = [2, Coercion::WrapSome as u32, evidence];
            b.body_mut().extra.extend(coercion);
            let made = b.emit(Tag::Coerce, value.0, record, Ty::I32, node);
            let root = b.close_block(block, Some(made), Ty::I32, node);
            b.finish(root, &[]).expect("a coercion's body")
        };
        let (first, none, last) = (body("first", NONE), body("none", 1), body("last", NONE));
        let mut w = Writer::default();
        let mut t = TableWriter::new(&pool, &paths, &syms);
        let refused = put_bodies(&[&first, &none, &last], &mut w, &mut t);
        let mut r = Reader::new(&w.bytes);
        let sizes = [(); 3].map(|()| r.blob().len());
        assert!(r.ok() && r.at_end());
        assert!(sizes[0] > 0 && sizes[1] == 0 && sizes[2] > 0, "{sizes:?}");
        let why = "wire form of coercion evidence";
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[&1], why);

        // The stage refuses the empty body in its own words.
        let made = |n: u8| -> Result<Unit, Refused> { Ok((vec![n], Vec::new())) };
        let refusal = |why: &str| -> Result<Unit, Refused> {
            Err(Refused {
                why: why.to_owned(),
                limit: None,
            })
        };
        let mut units = vec![made(0), refusal("a malformed body"), made(2)];
        let request = Request {
            bytes: w.bytes,
            refused: vec![(1, refused[&1].clone())],
        };
        request.settle(&mut units);
        assert_eq!(units, [made(0), refusal(why), made(2)]);
    }
}
