//! The emitter's side of a ported emit stage (#3384, `hd_driver::selfhost`):
//! what a link gives an emitter written in hd, and the stored units
//! ([`crate::module::wire`]) that come back.
//!
//! A link asks once, for each instance whose unit the store does not
//! hold ([`Link`]): their settled TIR
//! bodies (`hd_tir::wire`), each call's target, and the link's facts. The
//! answer is one unit per instance, in the form the unit store keeps, or a
//! refusal, which ends the build. Both cross as one blob
//! ([`Link::encode`], [`read_units`]), so no call crosses per function.
//!
//! Prior art: rustc's codegen units cross to a separate `lto` or Cranelift
//! worker as serialized work products, and a distributed `ThinLTO` backend
//! gets one bitcode module plus the summary index of what it imports. As
//! there, the request holds each instance's body and only facts about its
//! callees. hd differs in one way: the facts of every callee are in one
//! table of the link, not repeated per unit.
//!
//! **What a unit read.** The emitter sees the request and nothing else, so
//! a unit is a function of its instance's part of it, and what making that
//! part read is all the unit can depend on. [`Link::new`] makes each part
//! under a recording of its own, and lists each instance the part holds a fact of ([`Reads`]); the
//! unit is stored with both (`crates/hd_wasm/DESIGN.md` §23.44). So the
//! stage reports nothing, and a read it might forget to report cannot
//! exist. What the emitter asks of a type (`pkg.emit.asking`) is the one part
//! not recorded: it is a function of the type's declarations and closure
//! representations and the link's mutation targets, which the unit's key
//! or a read instance's content holds.
//!
//! cost: O(the asked instances' distinct bodies, the types they name, and
//! one row per call), and one pass over the link's loan facts; decoding
//! the answer is O(the units' bytes).

use std::collections::hash_map::Entry;
use std::sync::Arc;

use hd_base::SliceSort as _;
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, HashMap, HashSet, InstId, NotImplemented, Stage, StageResult};
use hd_intern::{PathTable, ShardedInterner};
use hd_mono::dyn_graph::DynPaths;
use hd_mono::{Sub, Target, TargetKind, VTableId};
use hd_tir::ir::{Body, BodyKind, Callee as IrCallee, Coercion, Tag};
use hd_types::wire::{TableWriter, Tables};
use hd_types::{InternPool, Ty, TyData, TyList};

use crate::emit::{ctx, dyn_value};
use crate::module::wire::{Out, Stored, Wire};
use crate::module::{Address, Facts, InitValue, Module, ShimRequest};
use crate::{Input, Reads as _};

/// The version of [`Link::encode`]'s form, which the port checks.
pub const VERSION: u32 = 13;

/// The bits of a link's options word.
pub mod options {
    pub const WASM64: u32 = 1;
    pub const RELEASE: u32 = 1 << 1;
    pub const OPTIMIZED: u32 = 1 << 2;
    pub const CHECKED: u32 = 1 << 3;
    pub const THREADS: u32 = 1 << 4;
    pub const PROMOTE_ARGS: u32 = 1 << 5;
    pub const MUL_DIVIDE: u32 = 1 << 6;
    pub const OPEN_WORLD: u32 = 1 << 7;
    pub const WIDE_ARITHMETIC: u32 = 1 << 8;
    /// Some pointer loan is kept, so accesses check a borrow state.
    pub const LENDS: u32 = 1 << 9;
    /// A kept loan can leave the function that takes it.
    pub const RETURNED_LOANS: u32 = 1 << 10;
    /// Each instruction's place in the source, and what counts and locals
    /// are called, for development tools.
    pub const ORIGINS: u32 = 1 << 11;
}

/// The bits of an instance's or a callee's flags word.
pub mod flags {
    /// A function value's adapter: it has no body.
    pub const ADAPTER: u32 = 1;
    pub const SUSPENDS: u32 = 1 << 1;
    /// An entry root, and one a scenario holds.
    pub const ROOT: u32 = 1 << 2;
    pub const HELD: u32 = 1 << 3;
    /// A flag method on a call cycle.
    pub const COINDUCTIVE: u32 = 1 << 4;
    /// A suspending instance that completes at once.
    pub const READY: u32 = 1 << 5;
    /// It takes a context for its open row.
    pub const ROW_PARAMS: u32 = 1 << 6;
    /// It is a function of its own that never waits, so its worker may
    /// take values by address.
    pub const WORKER: u32 = 1 << 7;
    /// A module initializer.
    pub const INIT: u32 = 1 << 8;
    pub const COLD: u32 = 1 << 9;
    /// A held poll flags its frame active.
    pub const HELD_ACTIVE: u32 = 1 << 10;
    /// A worker's function that may give its result by address too: a
    /// facts, handle or init body keeps its result in a cell, and a flag
    /// method on a cycle returns early.
    pub const GIVES: u32 = 1 << 11;
}

/// A callee instance, once per link.
struct Callee {
    key: Hash128,
    item: DefId,
    flags: u32,
    /// The parameters its promoted copy takes by value.
    promoted: u64,
    args: Vec<Ty>,
    params: Vec<Ty>,
    /// The keys whose providers it takes, in order.
    row: Vec<Ty>,
    /// Its row parameters' keys at `args`, whose context it takes last.
    param_row: Keys,
    /// Its result.
    ret: Ty,
    /// What its body does with the parameters it may take by address
    /// ([`Body::taken`]).
    taken: Vec<u32>,
    /// For a suspending one, whether its cold call takes each declared
    /// parameter with its count (`ProgramEnv::cold_transfers`).
    transfers: Vec<bool>,
}

/// The keys of a row in key order, but its open row, and whether it lists
/// the open row.
type Keys = (Vec<Ty>, bool);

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
    key: Hash128,
    /// Its function's name.
    name: String,
    /// Its body among [`Link::bodies`] and its sub-body.
    body: Option<u32>,
    sub: u32,
    flags: u32,
    /// The parameters it receives lent.
    lends: u64,
    ret: Ty,
    args: Vec<Ty>,
    /// With origins: each argument's printed name.
    shown_args: Vec<String>,
    row: Vec<Ty>,
    /// For a suspending function, whether its cold frame takes each
    /// declared parameter with its count, as [`Callee::transfers`].
    transfers: Vec<bool>,
    /// Its calls by instruction, in order.
    calls: Vec<(u32, Target)>,
    /// What each of them that no instance answers reaches: a vtable slot,
    /// or `None` for a function value's code.
    dyns: Vec<Option<DynCall>>,
    /// The vtable walks its calls make beside those ([`Paths`]).
    paths: Paths,
    /// The loans it keeps ([`hd_mono::Loans::kept`]).
    kept: Vec<(u32, u32)>,
    /// The constant bindings in memory that an initializer starts
    /// ([`crate::module::Facts::slot_consts`]), and those of several values
    /// ([`crate::module::Facts::init_values`]).
    consts: Vec<(Hash128, Ty, u64)>,
    aggregates: Vec<InitValue>,
    /// The host leaves its `task_step_frame` calls make, each stored with the
    /// types it names; `None` for one that no unit may name.
    leaves: Vec<(u32, Option<Stored>)>,
    /// What an adapter gives (`selfhost/src/emit/adapter.hd`).
    adapts: Option<Box<Adapts>>,
}

/// What a function value's adapter forwards to: the instance of its one
/// call, or a function of its own that makes that call.
struct Adapts {
    /// The parameters of the target, as the function value takes them.
    params: Vec<Ty>,
    /// Whether the result borrows a parameter, so the adapter counts it.
    borrowed_result: bool,
    /// The function that makes the call, when the call has code of its own:
    /// one of `SUSPENDS` gives the call's cold frame.
    call: Option<Inst>,
}

/// What a call of a trait method through a trait value reaches: words of
/// the method's trait's vtable, which the program's calls lay out
/// (`crate::drive::index`).
struct DynCall {
    slot: u32,
    /// The slot an await steps through, and `block_on`'s.
    drive: Option<u32>,
    blocking: Option<u32>,
    /// Whether every implementation completes at once.
    ready: bool,
    suspends: bool,
    /// Whether the method gives a counted trait value.
    owned: bool,
    /// Whether the slot takes each declared parameter with its count.
    transfers: Vec<bool>,
    /// The keys of the context the slot takes, if it does.
    row: Option<Keys>,
    /// The parent pointers from the receiver's vtable to the trait's.
    steps: Vec<u32>,
}

/// By instruction, the parent pointers it follows from one vtable to
/// another; for a row adaptation, one walk for each key it supplies.
type Paths = Vec<(u32, Vec<Vec<u32>>)>;

/// A type whose objects a pointer loan may hold.
struct Lent {
    ty: Ty,
    exclusive: bool,
    /// A trait value a call lends, not an object's own type.
    dynamic: bool,
    /// What a `borrow-conflict` message calls it.
    name: String,
}

/// What an instance's part of a request was made from, beside the
/// instance itself: what its unit is stored with.
pub(crate) struct Reads {
    /// Each instance the part holds a fact of, by key.
    pub(crate) insts: Vec<Hash128>,
    /// What making it read of other bodies ([`crate::UnitStore::record`]).
    pub(crate) summaries: crate::SummaryReads,
}

/// What one link asks of a ported emitter.
pub struct Link<'a> {
    options: u32,
    /// The instances floating power and remainder call.
    float_ops: crate::FloatOps,
    /// The runtime's retain of any address.
    retain: Hash128,
    /// The types whose existing objects the program writes, where it is known
    /// ([`hd_mono::Whole`]).
    written: Option<Arc<HashSet<Ty>>>,
    bodies: Vec<&'a Body>,
    /// The vtable walks of each body's coercions: a function of its types
    /// and the slots the program keeps.
    body_paths: Vec<Paths>,
    /// What each body's calls do with counts and memory, with what answering
    /// it read, which every instance of the body reads.
    body_calls: Vec<(crate::BodyCalls, crate::SummaryReads)>,
    /// Each with what making its row read, which every caller's part reads.
    callees: Vec<(Callee, crate::SummaryReads)>,
    callee_at: HashMap<(Hash128, TyList), u32>,
    /// The operands each builtin declaration takes by reference, by bit.
    reads: HashMap<DefId, u64>,
    /// The top-level bindings a reference refers to, by path hash, and
    /// where each lies, and whether it is an object.
    addressed: Vec<(Hash128, Address, bool)>,
    /// The instances of `std.rt.loan`.
    loan: crate::Loan,
    lent: Vec<Lent>,
    /// The row of each function type an asked body makes, adapts or calls a
    /// value of, and of each context type it makes or opens; and the id a
    /// context gives each key named here.
    fn_rows: Vec<(Ty, Keys)>,
    key_ids: Vec<(Ty, u64)>,
    /// The name of each type a type test or `TypeId` names, and the name
    /// it shows.
    type_ids: Vec<(Ty, String, String)>,
    /// The runtime's test for a collection that traces a frame.
    marking: Hash128,
    insts: Vec<Inst>,
    /// What each instance's part read, in order.
    reads_of: Vec<Reads>,
    /// The count shims it asks for, the names of the functions that retain
    /// and release a value, and the `Drop` hook of each type under them.
    shims: AskShims,
    shim_items: [DefId; 2],
    hooks: Vec<Hook>,
    /// Each hook's callee row, by the type.
    hook_at: HashMap<Ty, u32>,
}

/// The `Drop` implementation's instance of a type, which its release calls:
/// its row among the callees and the parameters it takes lent.
struct Hook {
    ty: Ty,
    callee: u32,
    lends: u64,
}

/// What a request is made from, and the numbers it gave so far.
struct Making<'i, 'a> {
    input: &'i Input<'a>,
    m: &'i Module,
    groups: &'i crate::emit::BodyGroups<'a>,
    /// Each body's number, by its group.
    bodies: HashMap<usize, u32>,
    /// The vtable walks from each trait value type.
    walks: HashMap<Ty, DynPaths>,
}

impl Making<'_, '_> {
    /// The walk from the vtable of trait value type `from` that `find`
    /// names.
    fn walk(
        &mut self,
        from: Ty,
        find: impl FnOnce(&DynPaths) -> Option<Vec<u32>>,
    ) -> Option<Vec<u32>> {
        let (pool, env, program) = (self.input.pool, self.input.env, self.input.collected);
        find((self.walks.entry(from)).or_insert_with(|| DynPaths::new(pool, env, program, from)))
    }

    /// The walk to `Inspectable`'s vtable from the one that a value of type
    /// `t` holds; `None` when it holds none.
    fn inspectable(&mut self, t: Ty) -> Option<Vec<u32>> {
        let input = self.input;
        dyn_value::is_dyn(input.pool, t).then_some(())?;
        let to = (input.env.decls().sealed().inspectable, TyList::EMPTY);
        self.walk(t, |w| w.path(to))
    }

    /// What `inst`'s calls, instructions of `b`, reach through vtables, and
    /// the host leaves they make.
    fn reaches(&mut self, b: &Body, inst: &mut Inst) {
        let pool = self.input.pool;
        for (i, target) in &inst.calls {
            let receiver = || b.value_ty(*b.call_args(*i as usize).first()?);
            if matches!(target, Target::Dyn) {
                inst.dyns.push(self.dyn_call(b, *i));
            }
            // The other targets name all they reach themselves.
            let Target::Call(ct) = target else { continue };
            let of = match &ct.kind {
                TargetKind::Builtin {
                    self_ty,
                    op: Some(hd_base::BuiltinOp::RuntimeType),
                } => Some(*self_ty),
                TargetKind::Intrinsic(key) if downcasts(key) => {
                    receiver().map(|t| match pool.get(t) {
                        TyData::Ref { inner, .. } => inner,
                        _ => t,
                    })
                }
                TargetKind::Intrinsic(key) if key == "task_step_frame" => {
                    let leaf = self.step_leaf(b, *i);
                    inst.leaves.push((*i, leaf));
                    None
                }
                _ => None,
            };
            if let Some(walk) = of.and_then(|t| self.inspectable(t)) {
                inst.paths.push((*i, vec![walk]));
            }
        }
    }

    /// What dynamic call or await `i` of `b` reaches.
    fn dyn_call(&mut self, b: &Body, i: u32) -> Option<DynCall> {
        let (input, m) = (self.input, self.m);
        let (pool, env) = (input.pool, input.env);
        let at = i as usize;
        let Some(IrCallee::TraitMethod {
            trait_,
            method,
            targs,
            ..
        }) = IrCallee::from_words(b.record(b.data[at][0]))
        else {
            return None;
        };
        let receiver = b.value_ty(*b.call_args(at).first()?)?;
        let value = dyn_value::referent(pool, receiver);
        let suspends = env.suspends(method);
        let drivable = crate::drive::drivable(env, trait_, method);
        let index = |blocking| crate::drive::index(input, m, trait_, method, blocking);
        let slot = (input.collected.slots(env, trait_).iter()).position(|m| *m == method)?;
        let mut slot_args = vec![value];
        slot_args.extend_from_slice(pool.list_items(targs));
        let slot_args = pool.list(&slot_args);
        let declared = |t| hd_mono::subst(pool, env, method, slot_args, t);
        let transfers = (env.params(method).unwrap_or_default().into_iter())
            .map(|t| suspends && env.cold_transfers(method, declared(t)))
            .collect();
        let owned = env.ret(method).is_some_and(|t| {
            matches!(
                hd_layout::kind(pool, env, t),
                hd_layout::Kind::Ref {
                    fat: true,
                    whole: true,
                    ..
                }
            )
        });
        let to = dyn_value::called_trait(input, trait_, targs);
        Some(DynCall {
            slot: hd_tir::ir::u32_of(slot),
            drive: (drivable && input.collected.whole.driven.contains(&method))
                .then(|| index(false)),
            blocking: (drivable && input.collected.whole.blocking_driven.contains(&method))
                .then(|| index(true)),
            ready: input.collected.whole.ready_slots.contains(&method),
            suspends,
            owned,
            transfers,
            row: ctx::slot_ctx(pool, env, method).then(|| ctx::dyn_row(input, method, targs)),
            steps: self.walk(value, |w| w.path(to))?,
        })
    }

    /// The host leaf `task_step_frame` call `i` of `b` makes, which holds
    /// boundary codecs (`pkg.tables.host.step_leaf`).
    fn step_leaf(&self, b: &Body, i: u32) -> Option<Stored> {
        let input = self.input;
        let bytes = b.value_ty(*b.call_args(i as usize).first()?)?;
        let TyData::Adt(_, args) = input.pool.get(b.ty[i as usize]) else {
            return None;
        };
        let answer = *input.pool.list_items(args).first()?;
        let asks = TableAsks {
            step: Some((bytes, answer)),
            ..TableAsks::new(input, self.m)
        };
        // It names no type: the stage refuses one that does.
        Some((input.ported.tables(&asks).ok()?.bytes, Vec::new()))
    }

    /// The vtable walks of `b`'s coercions between trait values. Cost: one
    /// pass over its tags, and each walk's length.
    fn coercions(&mut self, b: &Body) -> Paths {
        let pool = self.input.pool;
        let mut out = Vec::new();
        for (i, tag) in (0..=u32::MAX).zip(&b.tags) {
            if *tag != Tag::Coerce {
                continue;
            }
            let at = i as usize;
            let kind = b.record(b.data[at][1]).first().copied();
            if let Some(evidence) = b.row_adaptation(at) {
                let mut seen = HashSet::default();
                let mut walks = Vec::new();
                for &[required, supplier] in pool.list_items(evidence).as_chunks::<2>().0 {
                    if !seen.insert(required) {
                        continue;
                    }
                    walks.push(if supplier == required {
                        Vec::new()
                    } else {
                        // ruled out: checking gives each key a supplier
                        // whose trait extends it.
                        let walk = self.walk(supplier, |w| w.key_path(pool, required));
                        crate::emit::required(walk, "a whole key's supplier")
                    });
                }
                out.push((i, walks));
            } else if [Coercion::Supertrait, Coercion::RefToTraitValue]
                .iter()
                .any(|c| kind == Some(*c as u32))
                && let Some(from) = b.value_ty(b.data[at][0])
                && let Some(to) = dyn_value::table_trait(self.input, b.ty[at])
                && let from = dyn_value::referent(pool, from)
                && dyn_value::is_dyn(pool, from)
                && let Some(walk) = self.walk(from, |w| w.path(to))
            {
                out.push((i, vec![walk]));
            }
        }
        out
    }
}

/// One unit's stored bytes and the types they name.
pub type Unit = (Vec<u8>, Vec<Ty>);

/// What a link asks of the program's tables (`pkg.tables.program`).
pub struct TableAsks<'a> {
    /// Each distinct coercion to a trait value that a unit names: collection's
    /// table for it, and its payload's type.
    pub coercions: Vec<(VTableId, Ty)>,
    /// The functions the entry runs, as it lists them.
    pub roots: Vec<DefId>,
    /// The type of a step's frame bytes and of its answer's, which ask for
    /// that call's host leaf alone.
    pub step: Option<(Ty, Ty)>,
    /// [`Input::host_refs`].
    pub refs: &'a [(Ty, Hash128)],
    /// `std.core.Result`.
    pub result: DefId,
    pub open: bool,
    /// Whether the program runs steps.
    pub steps: bool,
    /// What collection found of them ([`hd_mono::Collected::for_tables`]).
    pub collected: &'a [u8],
    /// As [`Link::written`].
    pub written: Option<&'a HashSet<Ty>>,
}

impl<'a> TableAsks<'a> {
    /// What every ask of `input`'s link says.
    pub(crate) fn new(input: &'a Input<'_>, m: &'a Facts) -> Self {
        TableAsks {
            coercions: Vec::new(),
            roots: Vec::new(),
            step: None,
            refs: input.host_refs,
            result: input.result,
            open: m.open_world,
            steps: input.entry.steps(),
            collected: &input.collected.for_tables,
            written: input.collected.whole.written.as_deref(),
        }
    }
}

/// A program's tables in the stored form of `pkg.emit.tables`, which the
/// linker alone reads, or a host leaf's symbol; and the count shims they ask
/// for, each with its shape.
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

/// What development tools call a type: its printed name, what a count of a
/// value of it counts, and the path of each of its values.
#[must_use]
pub fn shown(
    pool: &InternPool,
    env: &dyn hd_mono::ProgramEnv,
    t: Ty,
) -> (String, String, Vec<String>) {
    let counted = crate::layout::tracked(pool, env, t) || crate::layout::holds_drop(pool, env, t);
    let subject = if counted {
        crate::views::count_subject(pool, env, t)
    } else {
        String::new()
    };
    (
        hd_mono::printed_type_name(pool, env, t),
        subject,
        crate::layout::value_paths(pool, env, t),
    )
}

/// The emitter, outside this crate: the driver's, which has the program's
/// tables to write a [`Link`] with and runs the stage.
pub trait Emitter: Sync {
    /// The units of `link`'s instances and count shims, in order, each or
    /// why the stage refused it.
    fn emit(&self, link: &Link<'_>) -> StageResult<Vec<Result<Unit, Refused>>>;
    /// The program's tables that `asks` asks for, or the host leaf of a
    /// step's call.
    fn tables(&self, asks: &TableAsks<'_>) -> StageResult<Program>;
    /// The module of the link that `request` asks for
    /// (`crate::module::request`).
    fn link(&self, request: Vec<u8>) -> StageResult<Vec<u8>>;
}

impl<'a> Link<'a> {
    /// What the link of `input`, prepared in `m`, asks of instances `ids`.
    /// `groups` numbers its distinct bodies.
    ///
    /// # Errors
    /// What the program answers of a body's calls ([`Input::body_calls`]).
    pub(crate) fn new(
        input: &Input<'a>,
        m: &Module,
        groups: &crate::emit::BodyGroups<'a>,
        ids: &[InstId],
    ) -> StageResult<Self> {
        let mut link = Self::empty(input, m);
        let mut making = Making {
            input,
            m,
            groups,
            bodies: HashMap::default(),
            walks: HashMap::default(),
        };
        link.ask_calls(&mut making, ids)?;
        for &id in ids {
            let mut insts = Vec::new();
            let (inst, summaries) = crate::recorded(input, || {
                insts.clear();
                link.inst(&mut making, id, &mut insts)
            });
            link.insts.push(inst);
            link.reads_of.push(Reads { insts, summaries });
        }
        link.lent = lent(input, ids, &distinct(&link.bodies));
        link.fn_rows = fn_rows(input, &link.bodies);
        link.key_ids = link.key_ids(input);
        link.type_ids = link.type_ids(input);
        Ok(link)
    }

    /// What the link of `input`, merged in `m`, asks of count shims `shims`.
    pub(crate) fn of_shims(input: &Input<'a>, m: &Module, shims: AskShims) -> Self {
        let mut link = Self::empty(input, m);
        link.ask_shims(input, m, shims);
        link
    }

    /// Asks for `shims` too, whose units the answer holds after the
    /// instances'. Cost: one row for each type that the program has a `Drop`
    /// hook of.
    pub(crate) fn ask_shims(&mut self, input: &Input<'_>, m: &Module, shims: AskShims) {
        self.shims = shims;
        let mut hooks: Vec<_> = input.collected.drop_glue.iter().collect();
        hooks.sort_stable_by_key(|&(_, key)| *key);
        for (&ty, &key) in hooks {
            if let Some(hook) = self.hook(input, m, ty, key) {
                self.hook_at.insert(hook.ty, hook.callee);
                self.hooks.push(hook);
            }
        }
    }

    /// The types whose existing objects the program writes; `None` when any
    /// may be.
    #[must_use]
    pub fn written(&self) -> Option<&HashSet<Ty>> {
        self.written.as_deref()
    }

    /// Whether an answer of `n` units holds what this link asks for.
    #[must_use]
    pub fn answers(&self, n: usize) -> bool {
        let least = self.insts.len() + self.shims.asked.len();
        n == least || self.shims.had.is_some() && n > least
    }

    /// The `Drop` hook `key` of type `t`, its instance's row added to the
    /// callees.
    fn hook(&mut self, input: &Input<'_>, m: &Module, t: Ty, key: Hash128) -> Option<Hook> {
        let id = m.inst(key)?;
        let table = &input.collected.table;
        let call = hd_mono::CallTarget {
            key,
            item: table.item[id.idx()],
            args: table.args[id.idx()],
            ret: Ty::VOID,
            kind: TargetKind::Instance,
            lends: table.lent(id),
        };
        self.callee(input, m, &call);
        Some(Hook {
            ty: t,
            callee: self.callee_at[&(key, call.args)],
            lends: call.lends,
        })
    }

    /// What the unit of count shim `ask` of this link was made from: the
    /// hook of each newtype layer of its type and of the base. A part with
    /// a hook has a shim of its own.
    pub(crate) fn shim_reads(&self, input: &Input<'_>, ask: &ShimRequest) -> Reads {
        let mut layers = Vec::new();
        hd_layout::newtype_layers(input.pool, input.env, ask.0, &mut |t| layers.push(t));
        layers.push(hd_layout::strip_newtype(input.pool, input.env, ask.0));
        let of = |t: &Ty| self.hook_at.get(t).map(|&at| &self.callees[at as usize]);
        let (insts, summaries) = crate::recorded(input, || {
            (layers.iter().filter_map(of))
                .map(|(callee, reads)| {
                    crate::absorb(input, reads);
                    callee.key
                })
                .collect()
        });
        Reads { insts, summaries }
    }

    /// A link that asks for nothing.
    fn empty(input: &Input<'a>, m: &Module) -> Self {
        let loans = &input.collected.loans;
        let bit = |on: bool, b: u32| if on { b } else { 0 };
        let options = bit(m.target.memory64(), options::WASM64)
            | bit(input.release(), options::RELEASE)
            | bit(input.optimized(), options::OPTIMIZED)
            | bit(input.runtime.checked.is_some(), options::CHECKED)
            | bit(m.threads, options::THREADS)
            | bit(input.promote_args(), options::PROMOTE_ARGS)
            | bit(input.mul_divide(), options::MUL_DIVIDE)
            | bit(m.open_world, options::OPEN_WORLD)
            | bit(input.features.wide_arithmetic, options::WIDE_ARITHMETIC)
            | bit(!loans.types.is_empty(), options::LENDS)
            | bit(loans.returned, options::RETURNED_LOANS)
            | bit(m.track_origins, options::ORIGINS);
        let mut addressed: Vec<(Hash128, Address, bool)> = (m.addressed.iter())
            .map(|(&h, &at)| (h, at, m.objects.contains(&h)))
            .collect();
        addressed.sort_stable_by_key(|a| a.0);
        Link {
            options,
            float_ops: input.float_ops,
            retain: input.runtime.retain,
            written: input.collected.whole.written.clone(),
            bodies: Vec::new(),
            body_paths: Vec::new(),
            body_calls: Vec::new(),
            callees: Vec::new(),
            callee_at: HashMap::default(),
            reads: HashMap::default(),
            addressed,
            loan: input.runtime.loan,
            lent: Vec::new(),
            fn_rows: Vec::new(),
            key_ids: Vec::new(),
            type_ids: Vec::new(),
            marking: input.runtime.cycle.marking,
            insts: Vec::new(),
            reads_of: Vec::new(),
            shims: AskShims::default(),
            shim_items: [input.shim_items.0, input.shim_items.1],
            hooks: Vec::new(),
            hook_at: HashMap::default(),
        }
    }

    /// Instance `id`'s part, which names its body, boundary and callees by
    /// their numbers in the link. Each instance it reads a fact of goes in
    /// `reads`.
    fn inst(&mut self, making: &mut Making<'_, 'a>, id: InstId, reads: &mut Vec<Hash128>) -> Inst {
        let (input, m, groups) = (making.input, making.m, making.groups);
        let t = &input.collected.table;
        let (item, args) = (t.item[id.idx()], t.args[id.idx()]);
        let key = t.key[id.idx()];
        let sub = match t.sub[id.idx()] {
            Sub::Body(sub) => Some(sub),
            Sub::Adapter => None,
        };
        let at = groups.index(id);
        let mut inst = Inst {
            key,
            name: format!("{}#{}", (input.path)(item), sub.unwrap_or(0)),
            body: None,
            sub: sub.map_or(0, u32::from),
            flags: item_flags(input, m, id, key, item),
            lends: t.lent(id) | hd_mono::marks::promoted_mask(&t.defaults[id.idx()]),
            ret: result(input, item, args),
            args: input.pool.list_items(args).to_vec(),
            shown_args: self.shown_args(input, args),
            row: hd_mono::declared_row_keys(input.pool, input.env, item, args),
            transfers: match sub {
                Some(0) => cold_transfers(input, item, args),
                _ => Vec::new(),
            },
            calls: Vec::new(),
            dyns: Vec::new(),
            paths: Vec::new(),
            kept: input
                .collected
                .loans
                .kept
                .get(&id)
                .cloned()
                .unwrap_or_default(),
            consts: m.slot_consts.get(&key).cloned().unwrap_or_default(),
            aggregates: m.init_values.get(&key).cloned().unwrap_or_default(),
            leaves: Vec::new(),
            adapts: None,
        };
        let calls = &input.collected.calls[id.idx()];
        if sub.is_none() {
            inst.flags |= flags::ADAPTER;
            inst.name = format!("{}#adapter", (input.path)(item));
            // Collection records an adapter's one call at 0.
            let target = &calls[&0];
            inst.calls = vec![(0, target.clone())];
            self.callees(input, m, &inst.calls, reads);
            let (of, of_args, borrowed_result, call) =
                if let Some(ct) = crate::emit::forwards(input, target) {
                    let borrows = input.env.return_loan_parameter(ct.item, ct.args).is_some();
                    (ct.item, ct.args, borrows, None)
                } else {
                    let call = self.call_body(making, id, &inst, target);
                    (item, args, false, Some(call))
                };
            let params = (input.env.params(of).unwrap_or_default().into_iter())
                .map(|p| hd_mono::subst(input.pool, input.env, of, of_args, p))
                .collect();
            inst.adapts = Some(Box::new(Adapts {
                params,
                borrowed_result,
                call,
            }));
            return inst;
        }
        let Some(at) = at else { return inst };
        inst.body = Some(self.body(making, at));
        inst.calls = calls.iter().map(|(&i, c)| (i, c.clone())).collect();
        inst.calls.sort_stable_by_key(|c| c.0);
        self.callees(input, m, &inst.calls, reads);
        making.reaches(groups.distinct[at], &mut inst);
        inst
    }

    /// The function that makes the one call of adapter `of`, instance `id`
    /// (`selfhost/src/emit/dyn_value.hd`): a plain function whatever its item, so it takes
    /// nothing of the adapter's own.
    fn call_body(
        &mut self,
        making: &mut Making<'_, 'a>,
        id: InstId,
        of: &Inst,
        target: &Target,
    ) -> Inst {
        let (input, groups) = (making.input, making.groups);
        // ruled out: collection built the adapter's call body.
        let at = crate::emit::required(groups.index(id), "an adapter's call body");
        let b = groups.distinct[at];
        let call = crate::emit::CallBody::of(input, id, b);
        let item = input.collected.table.item[id.idx()];
        let mut inst = Inst {
            key: call.key,
            name: format!("{}#0", (input.path)(item)),
            body: Some(self.body(making, at)),
            sub: 0,
            flags: of.flags & (flags::SUSPENDS | flags::ROW_PARAMS),
            lends: 0,
            ret: call.cold.unwrap_or(call.ret),
            args: of.args.clone(),
            shown_args: of.shown_args.clone(),
            row: of.row.clone(),
            transfers: Vec::new(),
            calls: vec![(call.at, target.clone())],
            dyns: Vec::new(),
            paths: Vec::new(),
            kept: Vec::new(),
            consts: Vec::new(),
            aggregates: Vec::new(),
            leaves: Vec::new(),
            adapts: None,
        };
        making.reaches(b, &mut inst);
        inst
    }

    /// Numbers the bodies of instances `ids`, each once, and asks what their
    /// calls do, all together: they name mostly the same callees.
    ///
    /// Cost: one look at each instance.
    fn ask_calls(&mut self, making: &mut Making<'_, 'a>, ids: &[InstId]) -> StageResult<()> {
        let input = making.input;
        for &id in ids {
            let Some(at) = making.groups.index(id) else {
                continue;
            };
            // An adapter that forwards to its target runs no body.
            let calls = &input.collected.calls[id.idx()];
            let adapter = matches!(input.collected.table.sub[id.idx()], Sub::Adapter);
            if adapter && crate::emit::forwards(input, &calls[&0]).is_some() {
                continue;
            }
            if let Entry::Vacant(new) = making.bodies.entry(at) {
                new.insert(hd_tir::ir::u32_of(self.bodies.len()));
                let b = making.groups.distinct[at];
                self.bodies.push(b);
                self.body_paths.push(making.coercions(b));
            }
        }
        let named = self.options & (options::ORIGINS | options::CHECKED) != 0;
        let out = &mut self.body_calls;
        (input.body_calls)(&self.bodies, named, &mut |make| {
            crate::work::body_calls();
            out.push(crate::recorded(input, &mut *make));
        })
    }

    /// The number of the link's distinct body `at`. The part being made
    /// reads what the program answered of the body's calls.
    fn body(&self, making: &Making<'_, 'a>, at: usize) -> u32 {
        let number = making.bodies[&at];
        crate::absorb(making.input, &self.body_calls[number as usize].1);
        number
    }

    /// Adds what `calls` reach to the link's tables.
    fn callees(
        &mut self,
        input: &Input<'_>,
        m: &Module,
        calls: &[(u32, Target)],
        reads: &mut Vec<Hash128>,
    ) {
        for (_, target) in calls {
            if let Target::Call(ct)
            | Target::CrossingNumber { call: ct, .. }
            | Target::Default { call: ct, .. } = target
            {
                match ct.kind {
                    TargetKind::Instance => {
                        reads.push(ct.key);
                        self.callee(input, m, ct);
                    }
                    TargetKind::Builtin { .. } => {
                        let by_ref = || input.env.builtin_reads(ct.item).unwrap_or(0);
                        self.reads.entry(ct.item).or_insert_with(by_ref);
                    }
                    TargetKind::Intrinsic(_) => {}
                }
            }
        }
    }

    /// The instances it asks for and the call bodies of the adapters among
    /// them.
    fn asks(&self) -> impl Iterator<Item = &Inst> {
        (self.insts.iter())
            .flat_map(|i| std::iter::once(i).chain(i.adapts.iter().flat_map(|a| &a.call)))
    }

    /// Adds `ct`'s callee to the link's table, once for each of its type
    /// arguments: a row-polymorphic function is one instance for every row
    /// (`req.poly.one-body`), and what a call passes it depends on the row.
    /// The part being made reads what the entry was made from.
    fn callee(&mut self, input: &Input<'_>, m: &Module, ct: &hd_mono::CallTarget) {
        let next = hd_tir::ir::u32_of(self.callees.len());
        let at = *self.callee_at.entry((ct.key, ct.args)).or_insert(next);
        if at == next {
            let t = &input.collected.table;
            self.callees.push(crate::recorded(input, || {
                let id = m.inst(ct.key);
                Callee {
                    key: ct.key,
                    item: ct.item,
                    flags: id.map_or(0, |id| item_flags(input, m, id, ct.key, ct.item)),
                    promoted: id
                        .map_or(0, |id| hd_mono::marks::promoted_mask(&t.defaults[id.idx()])),
                    args: input.pool.list_items(ct.args).to_vec(),
                    params: crate::emit::params_of(input, id, ct.item, ct.args),
                    row: hd_mono::declared_row_keys(input.pool, input.env, ct.item, ct.args),
                    param_row: (
                        hd_mono::row_param_keys(input.pool, input.env, ct.item, ct.args),
                        hd_mono::row_args_open(input.pool, input.env, ct.item, ct.args),
                    ),
                    ret: result(input, ct.item, ct.args),
                    taken: id
                        .filter(|&id| works(input, id))
                        .and_then(|id| (input.body)(id))
                        .map_or_default(|b| b.taken.clone()),
                    transfers: cold_transfers(input, ct.item, ct.args),
                }
            }));
        }
        crate::absorb(input, &self.callees[at as usize].1);
    }

    /// The id of each key that a row of the link names, once each.
    fn key_ids(&self, input: &Input<'_>) -> Vec<(Ty, u64)> {
        let rows = (self.fn_rows.iter().map(|r| &r.1.0))
            .chain(
                self.callees
                    .iter()
                    .flat_map(|(c, _)| [&c.row, &c.param_row.0]),
            )
            .chain(self.insts.iter().map(|i| &i.row))
            .chain(self.asks().flat_map(|i| {
                i.dyns
                    .iter()
                    .flatten()
                    .flat_map(|d| d.row.iter().map(|r| &r.0))
            }));
        let mut seen = HashSet::default();
        (rows.flatten().copied())
            .chain(self.bodies.iter().flat_map(|b| named_keys(input.pool, b)))
            .filter(|k| seen.insert(*k))
            .map(|k| (k, ctx::key_id(input, k).cast_unsigned()))
            .collect()
    }

    /// The names of each type that a type test or a `TypeId` of the link
    /// names, once each.
    fn type_ids(&self, input: &Input<'_>) -> Vec<(Ty, String, String)> {
        let (pool, env) = (input.pool, input.env);
        let mut seen = HashSet::default();
        let mut out = Vec::new();
        for inst in self.asks() {
            for (i, target) in &inst.calls {
                let Target::Call(ct) = target else { continue };
                let b = inst.body.map(|b| self.bodies[b as usize]);
                let named: Vec<Ty> = match &ct.kind {
                    TargetKind::Builtin {
                        self_ty,
                        op: Some(hd_base::BuiltinOp::RuntimeType),
                    } => vec![*self_ty],
                    TargetKind::Intrinsic(key) if key == "type_id_of" => {
                        pool.list_items(ct.args).to_vec()
                    }
                    // The type it asks for, the receiver's, and the
                    // reference it gives.
                    TargetKind::Intrinsic(key) if downcasts(key) => {
                        let b = crate::emit::required(b, "a call's body");
                        let at = *i as usize;
                        let receiver = b.call_args(at).first().and_then(|&r| b.value_ty(r));
                        (pool.list_items(ct.args).iter().copied())
                            .chain(receiver)
                            .chain(pool.sole_arg(b.ty[at], env.option()))
                            .collect()
                    }
                    _ => continue,
                };
                for t in named {
                    if seen.insert(t) {
                        let name = hd_mono::type_name(pool, env, t);
                        out.push((t, name, hd_mono::printed_type_name(pool, env, t)));
                    }
                }
            }
        }
        out
    }

    /// The printed names of `args`, which only origins hold.
    fn shown_args(&self, input: &Input<'_>, args: TyList) -> Vec<String> {
        if self.options & options::ORIGINS == 0 {
            return Vec::new();
        }
        (input.pool.list_items(args).iter())
            .map(|t| hd_mono::printed_type_name(input.pool, input.env, *t))
            .collect()
    }

    /// What instance `k`'s part was made from.
    pub(crate) fn reads_of(&self, k: usize) -> &Reads {
        &self.reads_of[k]
    }

    /// How many instances it asks for.
    #[must_use]
    pub fn len(&self) -> usize {
        self.insts.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.insts.is_empty()
    }

    /// The request's bytes: the version, the build's `settings`, the type
    /// tables, the types and declarations it names by row, then the options,
    /// bodies, boundaries, callees, addressed bindings and instances, each
    /// type and declaration by its position in those lists. A body with no
    /// wire form costs only the instances made from it ([`Request`]).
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
        let mut o = Out::default();
        // The tables of the whole request, its bodies' included.
        let mut tw = TableWriter::new(pool, paths, syms);
        let mut defs = Vec::<DefId>::new();
        let mut def_at = HashMap::<DefId, u32>::default();
        let mut def = |o: &mut Out, d: DefId| {
            let at = *def_at.entry(d).or_insert_with(|| {
                defs.push(d);
                hd_tir::ir::u32_of(defs.len() - 1)
            });
            o.w.u32(at);
        };
        o.w.u32(self.options);
        for key in [
            self.float_ops.pow,
            self.float_ops.rem,
            self.float_ops.pow_f32,
        ] {
            key.put(&mut o);
        }
        self.retain.put(&mut o);
        o.w.len_of(&self.bodies);
        // The top-level bindings a body can refer to: every path its form
        // names.
        let refused = put_bodies(&self.bodies, &mut o.w, &mut tw);
        let named: HashSet<Hash128> = tw.paths().map(|p| paths.hash(p)).collect();
        for paths in &self.body_paths {
            paths.put(&mut o);
        }
        for (calls, _) in &self.body_calls {
            calls.owned.put(&mut o);
            calls.kept.put(&mut o);
            calls.quiet.put(&mut o);
        }
        o.w.len_of(&self.callees);
        for (c, _) in &self.callees {
            c.key.put(&mut o);
            def(&mut o, c.item);
            c.flags.put(&mut o);
            c.promoted.put(&mut o);
            c.args.put(&mut o);
            c.params.put(&mut o);
            c.ret.put(&mut o);
            c.row.put(&mut o);
            put_row(&c.param_row, &mut o);
            c.taken.put(&mut o);
            c.transfers.put(&mut o);
        }
        let started: HashSet<Hash128> = (self.insts.iter())
            .flat_map(|i| {
                (i.consts.iter().map(|c| c.0)).chain(i.aggregates.iter().map(|v| v.binding))
            })
            .collect();
        let addressed: Vec<_> = (self.addressed.iter())
            .filter(|(h, ..)| named.contains(h) || started.contains(h))
            .collect();
        o.w.len_of(&addressed);
        for (h, at, object) in addressed {
            h.put(&mut o);
            at.put(&mut o);
            object.put(&mut o);
        }
        for key in [self.loan.share, self.loan.unshare, self.loan.shared] {
            key.put(&mut o);
        }
        o.w.len_of(&self.lent);
        for t in &self.lent {
            t.ty.put(&mut o);
            t.exclusive.put(&mut o);
            t.dynamic.put(&mut o);
            o.w.str(&t.name);
        }
        o.w.len_of(&self.fn_rows);
        for (t, row) in &self.fn_rows {
            t.put(&mut o);
            put_row(row, &mut o);
        }
        o.w.len_of(&self.key_ids);
        for (key, id) in &self.key_ids {
            key.put(&mut o);
            o.w.u64(*id);
        }
        o.w.len_of(&self.type_ids);
        for (t, name, shown) in &self.type_ids {
            t.put(&mut o);
            o.w.str(name);
            o.w.str(shown);
        }
        self.marking.put(&mut o);
        o.w.len_of(&self.insts);
        for i in &self.insts {
            self.put_inst(i, &mut o, pool, &mut def);
            i.adapts.is_some().put(&mut o);
            if let Some(a) = &i.adapts {
                a.params.put(&mut o);
                a.borrowed_result.put(&mut o);
                a.call.is_some().put(&mut o);
                if let Some(call) = &a.call {
                    self.put_inst(call, &mut o, pool, &mut def);
                }
            }
        }
        o.w.len_of(&self.shims.asked);
        for ask in &self.shims.asked {
            // Only a unit's own request says the shape.
            Hash128::default().put(&mut o);
            ask.put(&mut o);
        }
        self.shims.had.put(&mut o);
        for item in self.shim_items {
            def(&mut o, item);
        }
        o.w.len_of(&self.hooks);
        for hook in &self.hooks {
            hook.ty.put(&mut o);
            o.w.u32(hook.callee);
            o.w.u64(hook.lends);
        }
        let mut w = Writer::default();
        w.u32(VERSION);
        w.blob(settings);
        let tys = (o.tys.iter().map(|&t| tw.ty(t))).collect::<StageResult<Vec<u32>>>()?;
        let defs: Vec<u32> = defs.iter().map(|&d| tw.def(d)).collect();
        tw.write(&mut w);
        for list in [&tys, &defs] {
            w.len_of(list);
            for &row in list {
                w.u32(row);
            }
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

    /// One instance, but what an adapter gives.
    fn put_inst(
        &self,
        i: &Inst,
        o: &mut Out,
        pool: &InternPool,
        def: &mut dyn FnMut(&mut Out, DefId),
    ) {
        i.key.put(o);
        i.name.put(o);
        i.body.put(o);
        i.sub.put(o);
        i.flags.put(o);
        i.lends.put(o);
        i.ret.put(o);
        i.args.put(o);
        i.shown_args.put(o);
        i.row.put(o);
        i.transfers.put(o);
        o.w.len_of(&i.calls);
        let mut dyns = i.dyns.iter();
        for (at, target) in &i.calls {
            o.w.u32(*at);
            self.put_target(target, o, pool, def);
            if matches!(target, Target::Dyn) {
                // An adapter's own call is its call body's to make.
                let reached = dyns.next().and_then(Option::as_ref);
                reached.is_some().put(o);
                if let Some(d) = reached {
                    put_dyn(d, o);
                }
            }
        }
        i.paths.put(o);
        i.kept.put(o);
        o.w.len_of(&i.consts);
        for (binding, t, bits) in &i.consts {
            binding.put(o);
            t.put(o);
            o.w.u64(*bits);
        }
        o.w.len_of(&i.aggregates);
        for v in &i.aggregates {
            v.binding.put(o);
            v.ty.put(o);
            v.words.put(o);
            v.written.put(o);
            v.reruns.put(o);
        }
        o.w.len_of(&i.leaves);
        for (at, leaf) in &i.leaves {
            o.w.u32(*at);
            leaf.is_some().put(o);
            if let Some((bytes, tys)) = leaf {
                tys.put(o);
                o.w.blob(bytes);
            }
        }
    }

    fn put_target(
        &self,
        target: &Target,
        o: &mut Out,
        pool: &InternPool,
        def: &mut dyn FnMut(&mut Out, DefId),
    ) {
        match target {
            Target::Call(ct) => {
                o.w.u8(0);
                self.put_call(ct, o, pool, def);
            }
            Target::CrossingNumber { call, number } => {
                o.w.u8(1);
                self.put_call(call, o, pool, def);
                number.put(o);
            }
            Target::Default {
                call,
                bracket,
                owned,
            } => {
                o.w.u8(2);
                self.put_call(call, o, pool, def);
                bracket.put(o);
                owned.put(o);
            }
            Target::ConstDefault(bits) => {
                o.w.u8(3);
                bits.put(o);
            }
            Target::VTable(id) => {
                o.w.u8(4);
                id.0.put(o);
            }
            Target::Dyn => o.w.u8(5),
            Target::Closure(key) => {
                o.w.u8(6);
                key.put(o);
            }
            Target::KnownClosure(key) => {
                o.w.u8(7);
                key.put(o);
            }
            Target::Dead => o.w.u8(8),
        }
    }

    /// A call's target: an instance by its row in the callee table, an
    /// intrinsic by its key, or a builtin operation at a type.
    fn put_call(
        &self,
        ct: &hd_mono::CallTarget,
        o: &mut Out,
        pool: &InternPool,
        def: &mut dyn FnMut(&mut Out, DefId),
    ) {
        ct.ret.put(o);
        ct.lends.put(o);
        match &ct.kind {
            TargetKind::Instance => {
                o.w.u8(0);
                o.w.u32(self.callee_at[&(ct.key, ct.args)]);
            }
            TargetKind::Intrinsic(key) => {
                o.w.u8(1);
                key.put(o);
                pool.list_items(ct.args).to_vec().put(o);
            }
            TargetKind::Builtin { self_ty, op } => {
                o.w.u8(2);
                self_ty.put(o);
                op.map(|op| op as u8).put(o);
                self.reads.get(&ct.item).copied().unwrap_or(0).put(o);
                def(o, ct.item);
            }
        }
    }
}

/// The types among those the asked instances' accesses and the values of
/// their bodies reach whose objects a loan may hold. They are the program's
/// ([`hd_mono::Loans`]), which every unit's key holds. Cost: one look at each of
/// their `types`, and each type named once.
fn lent(input: &Input<'_>, ids: &[InstId], types: &[Ty]) -> Vec<Lent> {
    let loans = &input.collected.loans;
    if loans.types.is_empty() {
        return Vec::new();
    }
    let (pool, env) = (input.pool, input.env);
    let mut seen = HashSet::default();
    let mut out = Vec::new();
    let mut add = |ty: Ty, dynamic: bool, exclusive: bool| {
        if seen.insert((ty, dynamic)) {
            out.push(Lent {
                ty,
                exclusive,
                dynamic,
                name: hd_mono::printed_type_name(pool, env, ty),
            });
        }
    };
    for &t in types {
        if let hd_layout::Kind::Ref { target, .. } = hd_layout::kind(pool, env, t)
            && let Some(&exclusive) = loans.types.get(&target)
        {
            add(target, false, exclusive);
        }
    }
    for t in ids
        .iter()
        .filter_map(|id| loans.reached.get(id.idx()))
        .flatten()
    {
        add(t.ty, t.dynamic, t.exclusive);
    }
    out
}

/// The row of each function type whose values `bodies` make, adapt or call,
/// and of each context type they make or open, once each. Cost: one pass
/// over the bodies' tags.
fn fn_rows(input: &Input<'_>, bodies: &[&Body]) -> Vec<(Ty, Keys)> {
    let mut seen = HashSet::default();
    let mut out = Vec::new();
    for b in bodies {
        for (i, tag) in b.tags.iter().enumerate() {
            let t = match tag {
                Tag::Closure => Some(b.ty[i]),
                Tag::CallValue => b.value_ty(b.data[i][0]),
                Tag::Coerce if b.row_adaptation(i).is_some() => b.value_ty(b.data[i][0]),
                _ => None,
            };
            if let Some(t) = t
                && seen.insert(t)
            {
                out.push((t, ctx::fn_row(input, t)));
            }
            let made = (*tag == Tag::ContextNew).then_some(b.ty[i]);
            for t in made.into_iter().chain(provided(b, i)) {
                if let Some(keys) = ctx::context_keys(input, t)
                    && seen.insert(t)
                {
                    out.push((t, (keys, false)));
                }
            }
        }
    }
    out
}

/// The keys whose providers `With` or `ContextNew` `i` of `b` names, each a
/// trait value or a context to spread; none for another instruction.
fn provided(b: &Body, i: usize) -> impl Iterator<Item = Ty> {
    let pairs = if matches!(b.tags[i], Tag::With | Tag::ContextNew) {
        b.record(b.data[i][0])
    } else {
        &[]
    };
    pairs.as_chunks::<2>().0.iter().map(|pair| Ty(pair[0]))
}

/// The keys `b` names itself: those it gives providers, reads the provider
/// of, and adapts a function's row from and to.
fn named_keys(pool: &InternPool, b: &Body) -> Vec<Ty> {
    let mut keys = Vec::new();
    for (i, tag) in b.tags.iter().enumerate() {
        keys.extend(provided(b, i).filter(|k| !matches!(pool.get(*k), TyData::Context(_))));
        if *tag == Tag::ProviderGet {
            keys.extend(b.record(b.data[i][0]).first().map(|&k| Ty(k)));
        } else if let Some(evidence) = b.row_adaptation(i) {
            keys.extend(pool.list_items(evidence));
        }
    }
    keys
}

/// Whether intrinsic `key` tests a trait value's payload type.
fn downcasts(key: &str) -> bool {
    matches!(key, "downcast_ref" | "downcast_mut" | "downcast_ref_proven")
}

/// Whether the cold call of `item` at `args` takes each declared parameter
/// with its count; empty for one that does not suspend.
fn cold_transfers(input: &Input<'_>, item: DefId, args: TyList) -> Vec<bool> {
    let (pool, env) = (input.pool, input.env);
    if !env.suspends(item) {
        return Vec::new();
    }
    (env.params(item).unwrap_or_default().into_iter())
        .map(|t| env.cold_transfers(item, hd_mono::subst(pool, env, item, args, t)))
        .collect()
}

/// The types of the instructions and locals of `bodies`, once each, in the
/// order they come. Cost: one pass over them.
fn distinct(bodies: &[&Body]) -> Vec<Ty> {
    let mut seen = hd_base::HashSet::default();
    let mut out = Vec::new();
    for b in bodies {
        let mut last = None;
        for &t in b.ty.iter().chain(&b.local_ty) {
            if last.replace(t) != Some(t) && seen.insert(t) {
                out.push(t);
            }
        }
    }
    out
}

fn put_dyn(d: &DynCall, o: &mut Out) {
    d.slot.put(o);
    d.drive.put(o);
    d.blocking.put(o);
    for bit in [d.ready, d.suspends, d.owned] {
        bit.put(o);
    }
    d.transfers.put(o);
    d.row.is_some().put(o);
    if let Some(row) = &d.row {
        put_row(row, o);
    }
    d.steps.put(o);
}

fn put_row((keys, open): &Keys, o: &mut Out) {
    keys.put(o);
    open.put(o);
}

/// Whether instance `id` is a function of its own that never waits.
fn works(input: &Input<'_>, id: InstId) -> bool {
    let t = &input.collected.table;
    t.sub[id.idx()] == Sub::Body(0) && !input.env.suspends(t.item[id.idx()])
}

/// The result of `item` at `args`.
fn result(input: &Input<'_>, item: DefId, args: TyList) -> Ty {
    let ret = input.env.ret(item).unwrap_or(Ty::VOID);
    hd_mono::subst(input.pool, input.env, item, args, ret)
}

/// The flags of instance `id` of `item`.
fn item_flags(input: &Input<'_>, m: &Module, id: InstId, key: Hash128, item: DefId) -> u32 {
    let worker = works(input, id);
    let kind = (input.body)(id).map(|b| b.kind);
    let cyclic = input.collected.whole.cyclic.contains(&key);
    [
        (input.env.suspends(item), flags::SUSPENDS),
        (input.entry.root(item), flags::ROOT),
        (input.entry.held(item).is_some(), flags::HELD),
        (input.entry.held(item) == Some(true), flags::HELD_ACTIVE),
        (cyclic, flags::COINDUCTIVE),
        (input.collected.whole.ready.contains(&key), flags::READY),
        (hd_mono::has_row_params(input.env, item), flags::ROW_PARAMS),
        (worker, flags::WORKER),
        (
            worker && kind == Some(BodyKind::Fn) && !cyclic,
            flags::GIVES,
        ),
        (m.init_insts.contains(&key), flags::INIT),
        (m.cold_insts.contains(&key), flags::COLD),
    ]
    .into_iter()
    .filter(|f| f.0)
    .fold(0, |all, f| all | f.1)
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
    pub fn settle(&self, units: &mut [Result<Unit, Refused>]) {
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
    link: &Link<'_>,
    pool: &InternPool,
    paths: &PathTable,
    syms: &ShardedInterner,
) -> StageResult<Vec<Result<Unit, Refused>>> {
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
                out.push(Ok((r.blob().to_vec(), tys)));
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
    use hd_tir::ir::{Body, BodyKind, Coercion, NONE, TirBuilder};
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
            let made = b.coerce(Coercion::WrapSome, evidence, value, Ty::I32, node);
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
