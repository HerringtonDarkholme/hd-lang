//! The emitter's side of a ported emit stage (#3384, `hd_driver::selfhost`):
//! what a link gives an emitter written in hd, and the stored units
//! ([`crate::module::wire`]) that come back.
//!
//! A link asks once, for each instance whose unit the store does not
//! hold ([`Link`]): their settled TIR
//! bodies (`hd_tir::wire`), what the program answers about their types
//! (`hd_layout::rows`), each call's target, and the link's facts. The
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
//! exist. The rows of a type are the one part made for the link and not
//! recorded: they are a function of the type's declarations and closure
//! representations and the link's mutation targets, which the unit's key
//! or a read instance's content holds.
//!
//! cost: O(the asked instances' distinct bodies, the types they name, and
//! one row per call), and one pass over the link's loan facts; decoding
//! the answer is O(the units' bytes).

use hd_base::SliceSort as _;
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, HashMap, HashSet, InstId, NotImplemented, Stage, StageResult};
use hd_intern::{PathTable, ShardedInterner};
use hd_layout::rows::Row;
use hd_mono::dyn_graph::DynPaths;
use hd_mono::{Sub, Target, TargetKind, VTableId};
use hd_tir::ir::{Body, Callee as IrCallee, Coercion, PlaceRoot, Proj, Tag};
use hd_tir::own::pointer::Crossed;
use hd_types::wire::{TableWriter, Tables};
use hd_types::{AdtId, InternPool, Ty, TyData, TyList};

use crate::emit::{ctx, dyn_value};
use crate::module::wire::{Out, Stored, Wire};
use crate::module::{Address, Facts, InitValue, Module, ShimRequest};
use crate::{Input, Reads as _};

/// The version of [`Link::encode`]'s form, which the port checks.
pub const VERSION: u32 = 11;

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
    /// It takes or gives a value by address.
    pub const INDIRECT: u32 = 1 << 7;
    /// A module initializer.
    pub const INIT: u32 = 1 << 8;
    pub const COLD: u32 = 1 << 9;
    /// A held poll flags its frame active.
    pub const HELD_ACTIVE: u32 = 1 << 10;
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
    by_address: ByAddress,
    /// For a suspending one, whether its cold call takes each declared
    /// parameter with its count (`ProgramEnv::cold_transfers`).
    transfers: Vec<bool>,
}

/// The keys of a row in key order, but its open row, and whether it lists
/// the open row.
type Keys = (Vec<Ty>, bool);

/// What an instance's worker takes and gives by address
/// (`emit/indirect.rs`): each parameter, then the result. Empty when it
/// has the leaf ABI alone.
#[derive(Default)]
struct ByAddress(Vec<bool>);

impl ByAddress {
    fn of(m: &Module, id: Option<InstId>) -> Self {
        let abi = id.and_then(|id| m.indirect_params[id.idx()].as_ref());
        Self(abi.map_or_default(|abi| {
            (abi.params.iter().map(Option::is_some))
                .chain([abi.ret.is_some()])
                .collect()
        }))
    }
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
    by_address: ByAddress,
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
    loans: Loans,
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

/// What the link pass decided of one instance's pointer loans
/// (`hd_tir::own::pointer::Decisions`), in instruction order.
#[derive(Clone, Default)]
struct Loans {
    /// Each kept loan: the instruction that takes it, and the step it lies
    /// at.
    kept: Vec<(u32, u32)>,
    /// The objects each access crosses.
    crossed: Vec<(u32, Crossed)>,
}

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

/// What development tools call a type and its counts, and the path of each
/// of its values (`hd_layout::value_paths`).
struct Shown {
    ty: Ty,
    name: String,
    subject: String,
    paths: Vec<String>,
}

/// What one link asks of a ported emitter.
pub struct Link<'a> {
    options: u32,
    /// The instances floating power and remainder call.
    float_ops: crate::FloatOps,
    /// The runtime's retain of any address.
    retain: Hash128,
    rows: Vec<Row>,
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
    /// where each lies.
    addressed: Vec<(Hash128, Address)>,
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
    /// With origins, what development tools read of each type.
    shown: Vec<Shown>,
    /// The runtime's test for a collection that traces a frame.
    marking: Hash128,
    insts: Vec<Inst>,
    /// What each instance's part read, in order.
    reads_of: Vec<Reads>,
    /// The count shims it asks for, the names of the functions that retain
    /// and release a value, and the `Drop` hook of each type under them.
    shims: Vec<ShimRequest>,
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
    /// The loans of each instance that keeps one or checks an access.
    loans: HashMap<InstId, Loans>,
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
    /// which of them make a host leaf ([`Link::leaves`]).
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
                    inst.leaves.push((*i, None));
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
            drive: (drivable && m.driven.contains(&method)).then(|| index(false)),
            blocking: (drivable && m.blocking_driven.contains(&method)).then(|| index(true)),
            ready: input.ready_slots.contains(&method),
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
                let mut seen = hd_base::HashSet::default();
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
    /// The methods whose tables carry a drive slot, one for `block_on`, and
    /// no other slot.
    pub driven: [&'a HashSet<DefId>; 3],
    /// The instances that complete at once.
    pub ready: &'a HashSet<Hash128>,
    /// `std.core.Result`.
    pub result: DefId,
    pub open: bool,
    /// Whether the program runs steps.
    pub steps: bool,
    /// What collection found of them ([`hd_mono::Collected::for_tables`]).
    pub collected: &'a [u8],
}

impl<'a> TableAsks<'a> {
    /// What every ask of `input`'s link says.
    pub(crate) fn new(input: &'a Input<'_>, m: &'a Facts) -> Self {
        TableAsks {
            coercions: Vec::new(),
            roots: Vec::new(),
            step: None,
            refs: input.host_refs,
            driven: [&m.driven, &m.blocking_driven, &m.drive_only],
            ready: &m.ready,
            result: input.result,
            open: m.open_world,
            steps: input.entry.steps(),
            collected: &input.collected.for_tables,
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

/// Whether an object that holds a value of type `t` can be on a cycle, and
/// whether releasing one may reach the same glue again ([`crate::cycle`]).
#[must_use]
pub fn cycles(pool: &InternPool, env: &dyn hd_mono::ProgramEnv, t: Ty) -> (bool, bool) {
    (
        crate::cycle::holding(pool, env, &[t]),
        crate::cycle::recursive_object(pool, env, t),
    )
}

/// The emitter, outside this crate: the driver's, which has the program's
/// tables to write a [`Link`] with and runs the stage.
pub trait Emitter: Sync {
    /// The units of `link`'s instances and count shims, in order, each or
    /// why the stage refused it.
    fn emit(&self, link: &Link<'_>) -> StageResult<Vec<Result<Unit, String>>>;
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
            loans: loans(m),
            bodies: HashMap::default(),
            walks: HashMap::default(),
        };
        for &id in ids {
            let mut insts = Vec::new();
            let (inst, summaries) = crate::recorded(input, || {
                insts.clear();
                link.inst(&mut making, id, &mut insts)
            });
            let mut inst = inst?;
            let leaves = link.leaves(&making, &mut inst);
            link.insts.push(inst);
            link.reads_of.push(Reads {
                insts,
                summaries: summaries.filter(|_| !leaves),
            });
        }
        link.lent = lent(input, m, &link.bodies, &link.insts);
        link.fn_rows = fn_rows(input, &link.bodies);
        link.key_ids = link.key_ids(input);
        link.type_ids = link.type_ids(input);
        link.rows = link.layouts(input);
        link.shown = link.shown(input);
        Ok(link)
    }

    /// Makes the host leaves of `inst`; whether it has one. Its codecs read
    /// what the whole program decided to lend, which no record of a unit
    /// holds, so that unit is emitted in every build.
    fn leaves(&self, making: &Making<'_, 'a>, inst: &mut Inst) -> bool {
        let call = inst.adapts.as_mut().and_then(|a| a.call.as_mut());
        let made = call.is_some_and(|call| self.leaves(making, call));
        if let Some(b) = inst.body {
            for (at, leaf) in &mut inst.leaves {
                *leaf = making.step_leaf(self.bodies[b as usize], *at);
            }
        }
        made || !inst.leaves.is_empty()
    }

    /// What the link of `input`, merged in `m`, asks of count shims `shims`.
    pub(crate) fn of_shims(input: &Input<'a>, m: &Module, shims: Vec<ShimRequest>) -> Self {
        let mut link = Self::empty(input, m);
        link.ask_shims(input, m, shims);
        link
    }

    /// Asks for `shims` too: the answer holds their units after the
    /// instances', then those of the shims they reach. Cost: the types
    /// under them, twice, and one row for each `Drop` hook among those.
    pub(crate) fn ask_shims(&mut self, input: &Input<'_>, m: &Module, shims: Vec<ShimRequest>) {
        self.shims = shims;
        for row in self.layouts(input) {
            if let Some(hook) = self.hook(input, m, row.ty) {
                self.hook_at.insert(hook.ty, hook.callee);
                self.hooks.push(hook);
            }
        }
        self.rows = self.layouts(input);
        self.shown = self.shown(input);
    }

    /// Whether an answer of `n` units holds what this link asks for.
    #[must_use]
    pub fn answers(&self, n: usize) -> bool {
        let least = self.insts.len() + self.shims.len();
        n == least || !self.shims.is_empty() && n > least
    }

    /// The `Drop` hook of type `t`, its instance's row added to the callees.
    fn hook(&mut self, input: &Input<'_>, m: &Module, t: Ty) -> Option<Hook> {
        let key = *input.collected.drop_glue.get(&t)?;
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
            | bit(!m.lent.is_empty(), options::LENDS)
            | bit(m.returned_loans, options::RETURNED_LOANS)
            | bit(m.track_origins, options::ORIGINS);
        let mut addressed: Vec<(Hash128, Address)> =
            m.addressed.iter().map(|(&h, &at)| (h, at)).collect();
        addressed.sort_stable_by_key(|a| a.0);
        Link {
            options,
            float_ops: input.float_ops,
            retain: input.runtime.retain,
            rows: Vec::new(),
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
            shown: Vec::new(),
            marking: input.runtime.cycle.marking,
            insts: Vec::new(),
            reads_of: Vec::new(),
            shims: Vec::new(),
            shim_items: [input.shim_items.0, input.shim_items.1],
            hooks: Vec::new(),
            hook_at: HashMap::default(),
        }
    }

    /// The rows of each type the link names. Cost: each type's cycle facts
    /// are memoized for the link.
    fn layouts(&self, input: &Input<'_>) -> Vec<Row> {
        let bit = |on: bool, b: u32| if on { b } else { 0 };
        let link = self;
        let named: Vec<Ty> = (link.bodies.iter())
            .flat_map(|b| {
                (b.ty.iter().chain(&b.local_ty).copied()).chain(b.consts.iter().map(|c| c.0))
            })
            .chain(
                link.callees
                    .iter()
                    .flat_map(|(c, _)| c.params.iter().copied()),
            )
            .chain(link.asks().map(|i| i.ret))
            .chain(link.insts.iter().flat_map(|i| i.consts.iter().map(|c| c.1)))
            .chain(
                (link.insts.iter())
                    .flat_map(|i| i.aggregates.iter())
                    .flat_map(|v| parts(input, v)),
            )
            .chain((link.insts.iter()).flat_map(|i| i.adapts.iter().flat_map(|a| a.params.clone())))
            .chain((link.fn_rows.iter()).flat_map(|(t, _)| signature(input, *t)))
            .chain(link.asks().flat_map(|i| called(input.pool, i)))
            .chain(link.bodies.iter().flat_map(|b| referents(input, b)))
            .chain(link.bodies.iter().flat_map(|b| opened(input, b)))
            .chain(link.shims.iter().map(|s| s.0))
            .filter(|t| !matches!(input.pool.get(*t), hd_types::TyData::Poison))
            .collect();
        let mut rows = hd_layout::rows::rows(input.pool, input.env, named.into_iter());
        for row in &mut rows {
            use hd_layout::rows::flags as shape;
            if row.flags & shape::SHALLOW != 0 {
                continue;
            }
            let (pool, env, t) = (input.pool, input.env, row.ty);
            row.flags |= bit(crate::cycle::object(pool, env, t), shape::CYCLE_OBJECT)
                | bit(crate::cycle::holding(pool, env, &[t]), shape::CYCLE_VALUE)
                | bit(
                    crate::cycle::recursive_object(pool, env, t),
                    shape::RECURSIVE,
                );
        }
        rows
    }

    /// Instance `id`'s part, which names its body, boundary and callees by
    /// their numbers in the link. Each instance it reads a fact of goes in
    /// `reads`.
    fn inst(
        &mut self,
        making: &mut Making<'_, 'a>,
        id: InstId,
        reads: &mut Vec<Hash128>,
    ) -> StageResult<Inst> {
        let (input, m, groups) = (making.input, making.m, making.groups);
        let t = &input.collected.table;
        let (item, args) = (t.item[id.idx()], t.args[id.idx()]);
        let key = t.key[id.idx()];
        let sub = match t.sub[id.idx()] {
            Sub::Body(sub) => Some(sub),
            Sub::Adapter => None,
        };
        let at = groups.index(id);
        let ret = hd_mono::subst(
            input.pool,
            input.env,
            item,
            args,
            input.env.ret(item).unwrap_or(Ty::VOID),
        );
        let mut inst = Inst {
            key,
            name: format!("{}#{}", (input.path)(item), sub.unwrap_or(0)),
            body: None,
            sub: sub.map_or(0, u32::from),
            flags: item_flags(input, m, id, key, item),
            lends: t.lent(id) | hd_mono::marks::promoted_mask(&t.defaults[id.idx()]),
            ret,
            args: input.pool.list_items(args).to_vec(),
            shown_args: self.shown_args(input, args),
            row: hd_mono::declared_row_keys(input.pool, input.env, item, args),
            by_address: ByAddress::of(m, Some(id)),
            transfers: match sub {
                Some(0) => cold_transfers(input, item, args),
                _ => Vec::new(),
            },
            calls: Vec::new(),
            dyns: Vec::new(),
            paths: Vec::new(),
            loans: making.loans.remove(&id).unwrap_or_default(),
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
                    let call = self.call_body(making, id, &inst, target)?;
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
            return Ok(inst);
        }
        let Some(at) = at else {
            return Ok(inst);
        };
        inst.body = Some(self.body(making, at)?);
        inst.calls = calls.iter().map(|(&i, c)| (i, c.clone())).collect();
        inst.calls.sort_stable_by_key(|c| c.0);
        self.callees(input, m, &inst.calls, reads);
        making.reaches(groups.distinct[at], &mut inst);
        Ok(inst)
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
    ) -> StageResult<Inst> {
        let (input, groups) = (making.input, making.groups);
        // ruled out: collection built the adapter's call body.
        let at = crate::emit::required(groups.index(id), "an adapter's call body");
        let b = groups.distinct[at];
        let call = crate::emit::CallBody::of(input, id, b);
        let item = input.collected.table.item[id.idx()];
        let mut inst = Inst {
            key: call.key,
            name: format!("{}#0", (input.path)(item)),
            body: Some(self.body(making, at)?),
            sub: 0,
            flags: of.flags & (flags::SUSPENDS | flags::ROW_PARAMS),
            lends: 0,
            ret: call.cold.unwrap_or(call.ret),
            args: of.args.clone(),
            shown_args: of.shown_args.clone(),
            row: of.row.clone(),
            by_address: ByAddress::default(),
            transfers: Vec::new(),
            calls: vec![(call.at, target.clone())],
            dyns: Vec::new(),
            paths: Vec::new(),
            loans: Loans::default(),
            consts: Vec::new(),
            aggregates: Vec::new(),
            leaves: Vec::new(),
            adapts: None,
        };
        making.reaches(b, &mut inst);
        Ok(inst)
    }

    /// The number of the link's distinct body `at`. The part being made
    /// reads what the program answered of the body's calls.
    fn body(&mut self, making: &mut Making<'_, 'a>, at: usize) -> StageResult<u32> {
        let number = if let Some(&known) = making.bodies.get(&at) {
            known
        } else {
            let b = making.groups.distinct[at];
            let named = self.options & (options::ORIGINS | options::CHECKED) != 0;
            self.bodies.push(b);
            self.body_paths.push(making.coercions(b));
            let (calls, reads) = crate::recorded(making.input, || {
                crate::work::body_calls();
                (making.input.body_calls)(b, named)
            });
            self.body_calls.push((calls?, reads));
            let number = hd_tir::ir::u32_of(self.bodies.len() - 1);
            making.bodies.insert(at, number);
            number
        };
        crate::absorb(making.input, &self.body_calls[number as usize].1);
        Ok(number)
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

    /// The types that the calls of asked instance `n` name beyond its body's.
    pub(crate) fn call_types(&self, pool: &InternPool, n: usize) -> Vec<Ty> {
        self.insts.get(n).map_or_else(Vec::new, |i| called(pool, i))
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
                    by_address: ByAddress::of(m, id),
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
        let mut seen = hd_base::HashSet::default();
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
        let mut seen = hd_base::HashSet::default();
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

    /// What development tools call the counts and the values of each type
    /// the link names: with origins, those of each type that counts or has
    /// several values. A const argument and a requirement row are arguments
    /// of a named type, not types of values.
    fn shown(&self, input: &Input<'_>) -> Vec<Shown> {
        if self.options & options::ORIGINS == 0 {
            return Vec::new();
        }
        let (pool, env) = (input.pool, input.env);
        (self.rows.iter())
            .filter(|row| !matches!(pool.get(row.ty), TyData::Const(_) | TyData::Row(_)))
            .filter_map(|row| {
                let paths = crate::layout::value_paths(pool, env, row.ty);
                let counted = crate::layout::tracked(pool, env, row.ty)
                    || crate::layout::holds_drop(pool, env, row.ty);
                let subject = if counted {
                    crate::views::count_subject(pool, env, row.ty)
                } else {
                    String::new()
                };
                (counted || paths.len() > 1).then(|| Shown {
                    ty: row.ty,
                    name: hd_mono::printed_type_name(pool, env, row.ty),
                    subject,
                    paths,
                })
            })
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

    /// The request's bytes: the version, the type tables, the types and
    /// declarations it names by row, then the options, layout rows,
    /// bodies, boundaries, callees, addressed bindings and instances, each
    /// type and declaration by its position in those lists. A body with no
    /// wire form costs only the instances made from it ([`Request`]).
    ///
    /// # Errors
    /// A type that no cache entry can hold.
    pub fn encode(
        &self,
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
        let mut rows = Writer::default();
        hd_layout::rows::write(&self.rows, &mut rows, &mut |t| Some(o.ty(t)));
        o.w.bytes.extend_from_slice(&rows.bytes);
        o.w.len_of(&self.bodies);
        // The top-level bindings a body can refer to: every path its form
        // names.
        let refused = put_bodies(&self.bodies, &mut o.w, &mut tw);
        let named: hd_base::HashSet<Hash128> = tw.paths().map(|p| paths.hash(p)).collect();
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
            c.row.put(&mut o);
            put_row(&c.param_row, &mut o);
            c.by_address.0.put(&mut o);
            c.transfers.put(&mut o);
        }
        let started: hd_base::HashSet<Hash128> = (self.insts.iter())
            .flat_map(|i| {
                (i.consts.iter().map(|c| c.0)).chain(i.aggregates.iter().map(|v| v.binding))
            })
            .collect();
        let addressed: Vec<_> = (self.addressed.iter())
            .filter(|(h, _)| named.contains(h) || started.contains(h))
            .collect();
        o.w.len_of(&addressed);
        for (h, at) in addressed {
            h.put(&mut o);
            at.put(&mut o);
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
        o.w.len_of(&self.shown);
        for shown in &self.shown {
            shown.ty.put(&mut o);
            o.w.str(&shown.name);
            o.w.str(&shown.subject);
            shown.paths.put(&mut o);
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
        o.w.len_of(&self.shims);
        for ask in &self.shims {
            // Only a unit's own request says the shape.
            Hash128::default().put(&mut o);
            ask.put(&mut o);
        }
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
        i.by_address.0.put(o);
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
        i.loans.kept.put(o);
        o.w.len_of(&i.loans.crossed);
        for (at, crossed) in &i.loans.crossed {
            o.w.u32(*at);
            put_crossed(crossed, o, def);
        }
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

/// The link pass's loan tables by instance. Cost: O(their rows), sorted
/// within an instance.
fn loans(m: &Module) -> HashMap<InstId, Loans> {
    let mut all: HashMap<InstId, Loans> = HashMap::default();
    for &(id, site, step) in &m.kept {
        all.entry(id).or_default().kept.push((site, step));
    }
    for (&(id, at), crossed) in &m.crossed {
        (all.entry(id).or_default().crossed).push((at, crossed.clone()));
    }
    for of in all.values_mut() {
        of.kept.sort_stable();
        of.crossed.sort_stable_by_key(|c| c.0);
    }
    all
}

/// The types among those the asked bodies' accesses reach whose objects a
/// loan may hold. They are the link's (`Facts::lent`, `Facts::dyn_types`),
/// which every unit's key holds. Cost: one pass over the bodies, and each
/// type named once.
fn lent(input: &Input<'_>, m: &Module, bodies: &[&Body], insts: &[Inst]) -> Vec<Lent> {
    if m.lent.is_empty() {
        return Vec::new();
    }
    let (pool, env) = (input.pool, input.env);
    let mut seen = hd_base::HashSet::default();
    let mut out = Vec::new();
    let mut add = |ty: Ty, dynamic: bool, exclusive: Option<bool>| {
        if let Some(exclusive) = exclusive
            && seen.insert((ty, dynamic))
        {
            out.push(Lent {
                ty,
                exclusive,
                dynamic,
                name: hd_mono::printed_type_name(pool, env, ty),
            });
        }
    };
    for b in bodies {
        for &t in b.ty.iter().chain(&b.local_ty) {
            if let hd_layout::Kind::Ref { target, .. } = hd_layout::kind(pool, env, t) {
                add(target, false, m.lent.get(&target).copied());
            }
        }
        for v in 0..b.len() {
            if let Some(tr) = crate::emit::borrow::dyn_receiver(pool, env, b, v) {
                let of = crate::emit::borrow::lent_dyn(m, tr);
                add(hd_layout::strip_newtype(pool, env, b.ty[v]), true, of);
            }
        }
    }
    let steps = (insts.iter()).flat_map(|i| i.loans.crossed.iter().flat_map(|c| &c.1.steps));
    for &(_, object) in steps {
        add(object, false, m.lent.get(&object).copied());
    }
    out
}

/// The row of each function type whose values `bodies` make, adapt or call,
/// and of each context type they make or open, once each. Cost: one pass
/// over the bodies' tags.
fn fn_rows(input: &Input<'_>, bodies: &[&Body]) -> Vec<(Ty, Keys)> {
    let mut seen = hd_base::HashSet::default();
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

/// The types that code reads out of a value of a type of `b` and a layout
/// of that type does not show: what a suspension or a pointer to one gives,
/// and a trait value under two references. Cost: one pass over its types.
fn opened(input: &Input<'_>, b: &Body) -> Vec<Ty> {
    let (pool, suspend) = (input.pool, input.env.suspend_def());
    let mut seen = hd_base::HashSet::default();
    let mut out = Vec::new();
    let given = |t: Ty| match pool.get(t) {
        TyData::Adt(AdtId::Declared(def), args) if def == suspend => {
            pool.list_items(args).first().copied()
        }
        _ => None,
    };
    for &t in b.ty.iter().chain(&b.local_ty) {
        if !seen.insert(t) {
            continue;
        }
        out.extend(given(t));
        if let TyData::Adt(_, args) = pool.get(t) {
            out.extend(pool.list_items(args).iter().filter_map(|&t| given(t)));
        }
        let mut at = t;
        while let TyData::Ref { inner, .. } = pool.get(at) {
            if matches!(
                pool.get(inner),
                TyData::Ref { .. } | TyData::TraitValue { .. }
            ) {
                out.push(inner);
            }
            at = inner;
        }
    }
    out
}

/// The types of the values constant `v` holds behind an address, and its
/// own (`emit::const_value`).
fn parts(input: &Input<'_>, v: &InitValue) -> Vec<Ty> {
    use hd_tir::ir::const_value::{BOX, FIELDS, LIST, SCALAR};
    let (pool, env) = (input.pool, input.env);
    let mut out = vec![v.ty];
    let mut words = v.words.as_slice();
    let next = |words: &mut &[u32]| {
        let (head, rest) = words.split_first()?;
        *words = rest;
        Some(*head)
    };
    let mut stack = vec![v.ty];
    // cost: each word and each part once.
    while let Some(t) = stack.pop() {
        match (next(&mut words), pool.get(t)) {
            (Some(SCALAR), _) => words = words.get(2..).unwrap_or_default(),
            (Some(LIST), TyData::Adt(_, args)) => {
                out.extend(pool.list_items(args));
                let n = next(&mut words).unwrap_or(0) as usize;
                words = words.get(2 * n..).unwrap_or_default();
            }
            (Some(BOX), TyData::Ref { inner, .. }) => {
                out.push(inner);
                stack.push(inner);
            }
            (Some(FIELDS), _) => {
                let n = next(&mut words).unwrap_or(0);
                stack.extend(
                    (0..n)
                        .rev()
                        .filter_map(|f| hd_layout::field_ty(pool, env, t, f)),
                );
            }
            // The emitter says why such words are no constant.
            _ => return out,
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

/// The parameter and result types of function value type `t`.
fn signature(input: &Input<'_>, t: Ty) -> Vec<Ty> {
    let (pool, env) = (input.pool, input.env);
    let hd_types::TyData::Fn { params, result, .. } =
        pool.get(hd_layout::strip_newtype(pool, env, pool.fn_view(t)))
    else {
        return Vec::new();
    };
    let mut all = pool.list_items(params).to_vec();
    all.push(result);
    all
}

fn put_row((keys, open): &Keys, o: &mut Out) {
    keys.put(o);
    open.put(o);
}

/// An access's crossed objects.
fn put_crossed(c: &Crossed, o: &mut Out, def: &mut dyn FnMut(&mut Out, DefId)) {
    match c.root {
        Some(PlaceRoot::Local(l)) => {
            o.w.u8(1);
            o.w.u32(l.raw());
        }
        Some(PlaceRoot::Global(d, t)) => {
            o.w.u8(2);
            def(o, d);
            t.put(o);
        }
        // A root object is a binding's (`hd_tir::own::pointer::Crossed`).
        _ => o.w.u8(0),
    }
    o.w.len_of(&c.steps);
    for &(step, object) in &c.steps {
        o.w.u32(hd_tir::ir::u32_of(step));
        object.put(o);
    }
}

/// The types of the bindings that the places of `b` start at, and those
/// that they reach through a reference. A body that reads a field of a
/// binding need hold no value of the binding's type. A layout only strips a
/// reference's target, so its row says no more; a walk through the reference
/// reads the target's own parts. Cost: O(steps) a distinct place.
pub(crate) fn referents(input: &Input<'_>, b: &Body) -> Vec<Ty> {
    let (pool, env) = (input.pool, input.env);
    let mut seen = hd_base::HashSet::default();
    let mut found = Vec::new();
    for (i, &tag) in b.tags.iter().enumerate() {
        if !matches!(tag, Tag::Read | Tag::Store | Tag::Ref | Tag::Drop) {
            continue;
        }
        let word = b.data[i][0];
        if word & hd_tir::ir::place::BARE_LOCAL != 0 || !seen.insert(word) {
            continue;
        }
        let Some(p) = b.decode_place(word) else {
            continue;
        };
        let root = match p.root {
            PlaceRoot::Local(l) => Some(b.local_ty[l.idx()]),
            PlaceRoot::Value(r) => b.value_ty(r.0),
            PlaceRoot::Global(_, t) => {
                found.push(t);
                Some(t)
            }
            PlaceRoot::Ptr(_) => None,
        };
        if !p.proj.contains(&Proj::Deref) {
            continue;
        }
        let mut at = root;
        let mut steps = p.proj.iter();
        while let (Some(t), Some(step)) = (at, steps.next()) {
            at = match *step {
                Proj::Deref => match pool.get(hd_layout::strip_newtype(pool, env, t)) {
                    TyData::Ref { inner, .. } => {
                        found.push(inner);
                        Some(inner)
                    }
                    _ => None,
                },
                Proj::Variant(v) => match steps.next() {
                    Some(Proj::Field(f)) => hd_layout::variants(pool, env, t)
                        .and_then(|vs| vs.get(v as usize)?.get(*f as usize).copied()),
                    _ => None,
                },
                Proj::Field(f) => match pool.get(t) {
                    TyData::Adt(AdtId::Declared(def), args) if env.newtype_base(def).is_some() => {
                        (env.newtype_base(def))
                            .map(|base| hd_mono::subst(pool, env, def, args, base))
                    }
                    _ => hd_layout::members(pool, env, t)
                        .ok()
                        .and_then(|m| m.tys.get(f as usize).copied()),
                },
            };
        }
    }
    found
}

/// What [`asked`] gives of each call of `inst`.
fn called(pool: &InternPool, inst: &Inst) -> Vec<Ty> {
    (inst.calls.iter())
        .flat_map(|(_, target)| match target {
            Target::Call(ct)
            | Target::CrossingNumber { call: ct, .. }
            | Target::Default { call: ct, .. } => asked(pool, ct),
            _ => Vec::new(),
        })
        .collect()
}

/// The types a call's lowering asks about beyond its operands': its
/// result under its own arguments, which the caller casts back
/// ([`hd_mono::CallTarget`]) and whose type no body may hold, and what an
/// intrinsic or a builtin operation names.
fn asked(pool: &InternPool, ct: &hd_mono::CallTarget) -> Vec<Ty> {
    let mut found = vec![ct.ret];
    match &ct.kind {
        TargetKind::Instance => {}
        TargetKind::Intrinsic(_) => found.extend(pool.list_items(ct.args)),
        TargetKind::Builtin { self_ty, .. } => found.push(*self_ty),
    }
    found
}

/// The flags of instance `id` of `item`.
fn item_flags(input: &Input<'_>, m: &Module, id: InstId, key: Hash128, item: DefId) -> u32 {
    [
        (input.env.suspends(item), flags::SUSPENDS),
        (input.entry.root(item), flags::ROOT),
        (input.entry.held(item).is_some(), flags::HELD),
        (input.entry.held(item) == Some(true), flags::HELD_ACTIVE),
        (input.coinductive_flags.contains(&key), flags::COINDUCTIVE),
        (input.ready.contains(&key), flags::READY),
        (hd_mono::has_row_params(input.env, item), flags::ROW_PARAMS),
        (m.indirect_params[id.idx()].is_some(), flags::INDIRECT),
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
    pub fn settle(&self, units: &mut [Result<Unit, String>]) {
        for (k, why) in &self.refused {
            units[*k] = Err(why.clone());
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
        match hd_tir::wire::write_body_in(b, t) {
            Ok(bytes) => w.blob(&bytes),
            Err(why) => {
                w.blob(&[]);
                refused.insert(hd_tir::ir::u32_of(at), why.what);
            }
        }
    }
    refused
}

/// Reads the stage's answer: the steps it took, then the units `link` asks
/// for, with each refusal's reason.
///
/// # Errors
/// Bytes that are not those units: a bug of the stage that wrote them.
pub fn read_units(
    bytes: &[u8],
    link: &Link<'_>,
    pool: &InternPool,
    paths: &PathTable,
    syms: &ShardedInterner,
) -> StageResult<Vec<Result<Unit, String>>> {
    let read = || {
        let r = &mut Reader::new(bytes);
        crate::work::emission(r.u64());
        let tables = Tables::read(r, pool, paths, syms)?;
        let n = r.count();
        if !link.answers(n) {
            return None;
        }
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            if r.u8() == 0 {
                out.push(Err(r.str().to_owned()));
                continue;
            }
            let tys = (0..r.count())
                .map(|_| tables.ty(r.u32()))
                .collect::<Option<Vec<_>>>()?;
            out.push(Ok((r.blob().to_vec(), tys)));
        }
        (r.ok() && r.at_end()).then_some(out)
    };
    read().ok_or_else(|| {
        NotImplemented::bug(
            Stage::Emit,
            "the ported `emit` stage's answer does not hold the link's units",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::{Request, Unit, put_bodies};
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
        let made = |n: u8| -> Result<Unit, String> { Ok((vec![n], Vec::new())) };
        let mut units = vec![made(0), Err("a malformed body".to_owned()), made(2)];
        let request = Request {
            bytes: w.bytes,
            refused: vec![(1, refused[&1].clone())],
        };
        request.settle(&mut units);
        assert_eq!(units, [made(0), Err(why.to_owned()), made(2)]);
    }
}
